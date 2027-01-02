//! The support plan of a round's end (not upstream; solidcore-native): where a rail of a
//! constant round crosses a smooth edge of the face it rolls on before the round's End, every
//! crossing and both rail ends are found before the trace, as roots of scalar equations on the
//! edges' curves, and the points where the end face cuts each crossing's ball section as roots
//! of a circle against a plane.
//!
//! The ball's centre lies on the offset of each face it touches. With the foot on an edge of
//! the face F a rail rolls on, the centre is `c(t) = e(t) + o_F n_F(e(t))`; the foot is on a
//! rail where that centre also lies on the other support's offset. On the classes read here
//! `c` is a line or `c0 + a cos t + b sin t` (an edge between a plane and a circular cylinder,
//! by the cylinder's angle), and the other offset a plane or a circular cylinder: the roots are
//! those of a linear, a quadratic or a trigonometric equation, the last of degree two isolated
//! with a certificate ([`trig_roots`]). Any other class is not planned.
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`EndPlan`], [`Transfer`], [`EndEvent`], [`Section`], [`RunOut`] | none |
//! | `FilletSession::plan_end_supports` | none |
//!
//! Deviations: none of upstream's; there is no recursion (the walk makes at most one step for
//! each edge of the faces it visits, [`trig_roots`] keeps its intervals on a stack bounded by
//! `TRIG_INTERVALS`).

use super::tangent_rollover::Inputs;
use super::{session_corner_of_vertex, FilletSession};
use crate::blend::fillet_corner::p3::FilletCornerKind;
use crate::blend::fillet_exact::{BlendQuadric, QuadricKind};
use crate::blend::fillet_geom::p1::FilletSolverId;
use crate::blend::fillet_solver::p1::test_manifold_tangent_rollover_at;
use crate::curve::curve::{Curve, CurveKind};
use crate::error::Result;
use crate::intersect::point_class::{PointClassType, PointClassification};
use crate::kernel::Kernel;
use crate::math::det;
use crate::math::{Point3, Vec3};
use crate::query::brep::LazyBrep;
use crate::query::face::p1::{point_3d_classify, Point3dClassifyOptions};
use crate::topology::face::p2 as face2;
use crate::topology::face::p4 as face_p4;
use crate::topology::{edge, Brep, EdgeId, FaceId, VertexId};

/// The tolerance within which an edge's curve is proved to lie on a line.
const CURVE_TOL: f64 = 1.0e-8;

/// The sine of the angle below which two directions count as parallel.
pub(crate) const DIR_TOL: f64 = 1.0e-9;

/// The most intervals [`trig_roots`] holds at once.
const TRIG_INTERVALS: usize = 256;

/// The half width, in radians, below which [`trig_roots`] gives an interval up as undecided.
const TRIG_WIDTH: f64 = 1.0e-10;

/// The operation a cancellation found while the roots are isolated is reported in.
const OP_ROOTS: &str = "blend::fillet_executive::session::support_plan::trig_roots";

/// Whether the face beyond a smooth edge lies on the surface of the face rolled off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TransferKind {
    /// The same surface, held as two faces.
    SameSurface,
    /// Another surface, tangent along the edge.
    NewSurface,
}

/// A ball position: its centre, its feet on the solver's two sides, the direction of the
/// spine there (toward the planned end) and how far along the spine it lies from the middle
/// of the solver's edge.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Section {
    pub centre: Point3,
    pub feet: [Point3; 2],
    pub normal: Vec3,
    pub station: f64,
}

/// A rail's crossing of a smooth edge of its face onto the face beyond.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Transfer {
    pub side: usize,
    pub edge: EdgeId,
    pub edge_param: f64,
    pub from: FaceId,
    pub onto: FaceId,
    pub kind: TransferKind,
    /// Whether the reached face's normal opposes the normal of the face rolled off.
    pub opposite: bool,
    pub section: Section,
}

/// A rail's end: its crossing of a sharp edge of its face.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct EndEvent {
    pub side: usize,
    pub edge: EdgeId,
    pub edge_param: f64,
    pub section: Section,
}

/// How the cutting face's plane meets the ball sections of the transfers.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum RunOut {
    /// Each of the last `ks.len()` sections is crossed once, at these points in order toward
    /// the end; no earlier one is met.
    Chain { ks: Vec<Point3> },
    /// The last section is crossed twice, no other is met.
    Twice { k_plane: Point3, k_side: Point3 },
}

/// The plan of one end of a solver; it exists only where it is kept.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct EndPlan {
    /// The body vertex of the end.
    pub at: VertexId,
    pub transfers: Vec<Transfer>,
    /// By side: the end of the rail on the fixed face and of the rail that transfers.
    pub end_events: [EndEvent; 2],
    pub cutting_face: FaceId,
    pub run_out: RunOut,
    pub bound: Section,
    pub event_radius: f64,
}

/// Why an end has no plan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NoPlan {
    /// Not a constant round of circular section (G1).
    NotARound,
    /// Not an End of one blended edge at its vertex (G2).
    NotAnEnd,
    /// A support that is neither a plane nor a circular cylinder, or an edge of a face
    /// visited whose curve is of no class read here.
    Class,
    /// No fixed plane: both first supports are curved, or the fixed plane is parallel to the
    /// side's cylinder (G3).
    FixedSupport,
    /// An event could not be certified or validated (G5), with the check that failed.
    Uncertified(&'static str),
    /// The rail on the fixed face transfers (G4).
    FixedTransfers,
    /// The rails end on different faces, or the cutting face is not a plane (G3).
    CuttingFace,
    /// Not exactly one transfer onto another surface, or it reaches no plane (G4).
    Transfers,
    /// The run-out is neither a chain nor twice, or the cutting plane reaches the solver's far
    /// end, or the last piece is parallel to the cutting plane (G6).
    RunOut,
    /// The piece on the reached face is below the tolerance's resolution (T2).
    BelowResolution,
}

/// A face as a support of the ball: its plane or cylinder with the surface's normal, and the
/// signed offset of the ball's centre along that normal.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Support {
    pub(crate) face: FaceId,
    pub(crate) quadric: BlendQuadric,
    pub(crate) offset: f64,
}

impl Support {
    /// The centre of the ball that touches the support at `foot`.
    pub(crate) fn centre_at(&self, foot: Point3) -> Point3 {
        foot + self.quadric.normal(foot) * self.offset
    }

    /// The foot of the ball centred at `centre`.
    pub(crate) fn foot_of(&self, centre: Point3) -> Option<Point3> {
        self.quadric.foot(centre)
    }

    /// The support's offset: the plane or cylinder the centres lie on.
    pub(crate) fn offset_quadric(&self, tol: f64) -> Option<BlendQuadric> {
        let moved = self.quadric.offset(self.offset, tol);
        matches!(moved.kind, QuadricKind::Plane | QuadricKind::Cylinder).then_some(moved)
    }
}

/// A curve of centres: `origin + dir t`, or `origin + a cos t + b sin t`.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Locus {
    Line { origin: Point3, dir: Vec3 },
    Trig { origin: Point3, a: Vec3, b: Vec3 },
}

/// The part of `v` square to the unit `axis`.
fn across(v: Vec3, axis: Vec3) -> Vec3 {
    v - axis * v.dot(axis)
}

/// Two unit vectors square to the unit `axis` and to each other, right-handed with it.
fn frame_of(axis: Vec3) -> Option<(Vec3, Vec3)> {
    let seed = if axis.x.abs() <= axis.y.abs() && axis.x.abs() <= axis.z.abs() {
        Vec3::new(1.0, 0.0, 0.0)
    } else if axis.y.abs() <= axis.z.abs() {
        Vec3::new(0.0, 1.0, 0.0)
    } else {
        Vec3::new(0.0, 0.0, 1.0)
    };
    let e1 = across(seed, axis).unitize().ok()?;
    Some((e1, axis.cross(e1)))
}

/// The section of the cylinder `cylinder` by the plane `plane` as
/// `origin + a cos t + b sin t`, `t` the angle about the cylinder's axis, with the cylinder's
/// radius taken as `radius`; `None` where the plane is parallel to the axis.
fn plane_section(plane: &BlendQuadric, cylinder: &BlendQuadric, radius: f64) -> Option<Locus> {
    let (n, axis) = (plane.dir, cylinder.dir);
    let slope = n.dot(axis);
    if slope.abs() <= DIR_TOL {
        return None;
    }
    let (e1, e2) = frame_of(axis)?;
    let origin = cylinder.point + axis * (n.dot(plane.point - cylinder.point) / slope);
    Some(Locus::Trig {
        origin,
        a: (e1 - axis * (n.dot(e1) / slope)) * radius,
        b: (e2 - axis * (n.dot(e2) / slope)) * radius,
    })
}

/// The roots of a locus on a surface: the centres, or `None` where they are not certified.
pub(crate) type Roots = Option<Vec<Point3>>;

/// The points of `locus` on the plane or cylinder `on`, or `None` where they cannot be
/// certified (the locus lies in it, or touches it).
///
/// # Errors
///
/// A cancellation ([`trig_roots`]).
pub(crate) fn locus_roots(k: &Kernel, locus: &Locus, on: &BlendQuadric, tol: f64) -> Result<Roots> {
    Ok(match (locus, on.kind) {
        (Locus::Line { origin, dir }, QuadricKind::Plane) => {
            let slope = on.dir.dot(*dir);
            let gap = on.dir.dot(on.point - *origin);
            if slope.abs() <= DIR_TOL {
                return Ok((gap.abs() > tol).then(Vec::new));
            }
            Some(vec![*origin + *dir * (gap / slope)])
        }
        (Locus::Line { origin, dir }, QuadricKind::Cylinder) => {
            let w0 = across(*origin - on.point, on.dir);
            let wd = across(*dir, on.dir);
            let (qa, qb) = (wd.dot(wd), 2.0 * w0.dot(wd));
            let qc = w0.dot(w0) - on.radius * on.radius;
            if qa <= DIR_TOL * DIR_TOL {
                return Ok(((w0.length() - on.radius).abs() > tol).then(Vec::new));
            }
            let disc = qb * qb - 4.0 * qa * qc;
            if disc < 0.0 {
                return Ok(Some(Vec::new()));
            }
            let root = disc.sqrt();
            // the stable pair: the larger root first, the other from the product
            let q = -0.5 * (qb + root.copysign(qb));
            let mut out = vec![*origin + *dir * (q / qa)];
            if q != 0.0 {
                out.push(*origin + *dir * (qc / q));
            }
            Some(out)
        }
        (Locus::Trig { origin, a, b }, QuadricKind::Plane) => {
            let (ca, cb) = (on.dir.dot(*a), on.dir.dot(*b));
            let d = on.dir.dot(on.point - *origin);
            let r2 = ca * ca + cb * cb;
            if r2.sqrt() <= tol * DIR_TOL {
                return Ok((d.abs() > tol).then(Vec::new));
            }
            let q = r2 - d * d;
            if q < 0.0 {
                return Ok(Some(Vec::new()));
            }
            let s = q.sqrt();
            let at = |cos: f64, sin: f64| *origin + *a * cos + *b * sin;
            Some(vec![
                at((ca * d - cb * s) / r2, (cb * d + ca * s) / r2),
                at((ca * d + cb * s) / r2, (cb * d - ca * s) / r2),
            ])
        }
        (Locus::Trig { origin, a, b }, QuadricKind::Cylinder) => {
            // |p0 + pa cos t + pb sin t|^2 - R^2 as a trigonometric polynomial of degree two
            let p0 = across(*origin - on.point, on.dir);
            let pa = across(*a, on.dir);
            let pb = across(*b, on.dir);
            let h = [
                p0.dot(p0) + 0.5 * (pa.dot(pa) + pb.dot(pb)) - on.radius * on.radius,
                2.0 * p0.dot(pa),
                2.0 * p0.dot(pb),
                0.5 * (pa.dot(pa) - pb.dot(pb)),
                pa.dot(pb),
            ];
            trig_roots(k, h)?.map(|angles| {
                angles
                    .into_iter()
                    .map(|t| *origin + *a * det::cos(t) + *b * det::sin(t))
                    .collect()
            })
        }
        _ => None,
    })
}

/// `h0 + h1 cos t + h2 sin t + h3 cos 2t + h4 sin 2t` and its derivative at `t`.
fn trig_eval(h: [f64; 5], t: f64) -> (f64, f64) {
    let [h0, h1, h2, h3, h4] = h;
    let (c, s) = (det::cos(t), det::sin(t));
    let (c2, s2) = (det::cos(2.0 * t), det::sin(2.0 * t));
    (
        h0 + h1 * c + h2 * s + h3 * c2 + h4 * s2,
        -h1 * s + h2 * c - 2.0 * h3 * s2 + 2.0 * h4 * c2,
    )
}

/// The roots in `(-pi, pi]` of the trigonometric polynomial `h` of degree two
/// ([`trig_eval`]), each isolated with a certificate, or `None` where one cannot be: an
/// interval holds no root where the value at its middle exceeds the bound of the derivative
/// times its half width, and exactly one where the derivative keeps its sign (its value at
/// the middle exceeds the bound of the second derivative times the half width) and the values
/// at its ends differ in sign. A root that is not simple is not certified. Each interval
/// taken up and each step of a bisection polls the kernel's cancellation: the bound on the
/// intervals held at once does not bound how many are looked at.
///
/// # Errors
///
/// A cancellation.
fn trig_roots(k: &Kernel, h: [f64; 5]) -> Result<Option<Vec<f64>>> {
    let [_, h1, h2, h3, h4] = h;
    let first = h1.abs() + h2.abs() + 2.0 * (h3.abs() + h4.abs());
    let second = h1.abs() + h2.abs() + 4.0 * (h3.abs() + h4.abs());
    let mut roots = Vec::new();
    let mut stack = vec![(-std::f64::consts::PI, std::f64::consts::PI)];
    while let Some((lo, hi)) = stack.pop() {
        k.check_cancelled(OP_ROOTS)?;
        let (mid, half) = (0.5 * (lo + hi), 0.5 * (hi - lo));
        let (value, slope) = trig_eval(h, mid);
        if value.abs() > first * half {
            continue;
        }
        if slope.abs() > second * half {
            let (at_lo, at_hi) = (trig_eval(h, lo).0, trig_eval(h, hi).0);
            if at_lo == 0.0 || at_hi == 0.0 {
                return Ok(None);
            }
            if (at_lo < 0.0) == (at_hi < 0.0) {
                continue;
            }
            // monotone with a sign change: bisection to the last bit that moves
            let (mut a, mut b) = (lo, hi);
            for _ in 0..200 {
                k.check_cancelled(OP_ROOTS)?;
                let m = 0.5 * (a + b);
                if m <= a || m >= b {
                    break;
                }
                if (trig_eval(h, m).0 < 0.0) == (at_lo < 0.0) {
                    a = m;
                } else {
                    b = m;
                }
            }
            roots.push(0.5 * (a + b));
            continue;
        }
        if half < TRIG_WIDTH || stack.len() + 2 > TRIG_INTERVALS {
            return Ok(None);
        }
        stack.push((lo, mid));
        stack.push((mid, hi));
    }
    Ok(Some(roots))
}

/// The face's plane or cylinder with its surface's normal.
pub(crate) fn face_quadric(
    k: &Kernel,
    b: &Brep,
    face: FaceId,
    tol: f64,
) -> Result<Option<BlendQuadric>> {
    let Some(surface) = face2::surface(b, face)? else {
        return Ok(None);
    };
    let q = BlendQuadric::from_surface(k, surface, face2::uv_domain(b, face)?.mid(), tol)?;
    Ok(matches!(q.kind, QuadricKind::Plane | QuadricKind::Cylinder).then_some(q))
}

/// Whether two supports' quadrics are one surface within `tol`.
fn same_surface(a: &BlendQuadric, b: &BlendQuadric, tol: f64) -> bool {
    if a.kind != b.kind || a.dir.cross(b.dir).length() > DIR_TOL {
        return false;
    }
    match a.kind {
        QuadricKind::Plane => a.dir.dot(b.point - a.point).abs() <= tol,
        QuadricKind::Cylinder => {
            across(b.point - a.point, a.dir).length() <= tol && (a.radius - b.radius).abs() <= tol
        }
        _ => false,
    }
}

/// The line `curve` lies on, as a point of it and a vector along it, where that is proved: an
/// analytic line, or a B-spline of positive weights whose control points all lie within
/// [`CURVE_TOL`] of the line through its first and last ones (the curve is in their hull).
/// `None` for any other curve: samples of a curve do not show it straight between them.
///
/// # Errors
///
/// Those of the spline's control polygon.
fn proven_line(curve: &Curve) -> Result<Option<(Point3, Vec3)>> {
    match curve.kind() {
        CurveKind::Line(line) => Ok(Some(line.is_line())),
        CurveKind::BSpline(spline) => {
            let (points, weights) = spline.control_polygon()?;
            let (Some(&first), Some(&last)) = (points.first(), points.last()) else {
                return Ok(None);
            };
            let chord = last - first;
            if chord.length() <= CURVE_TOL || weights.iter().any(|w| w.is_nan() || *w <= 0.0) {
                return Ok(None);
            }
            let Ok(dir) = chord.unitize() else {
                return Ok(None);
            };
            let straight = points
                .iter()
                .all(|p| across(*p - first, dir).length() <= CURVE_TOL);
            Ok(straight.then_some((first, chord)))
        }
        _ => Ok(None),
    }
}

/// The line the edge `e` lies on where that is proved ([`proven_line`]), as a point of it on
/// the edge, at the middle of the edge's interval, and a vector along it. The point
/// [`proven_line`] gives is the start of the curve, and an unbounded line (a straight edge
/// of a body read from its record is one) starts at the kernel's stand-in for infinity, 3e7
/// away for a line of scale 26: a root worked out from there loses the digits that distance
/// takes, and the root of a line with a cylinder, which takes the difference of two squares
/// of it, loses them twice over (9e-3 on a body 30 across). `None` for an edge without a
/// curve or one not proved straight.
///
/// # Errors
///
/// Those of [`proven_line`] and of the curve's evaluation.
pub(crate) fn edge_line(k: &Kernel, b: &Brep, e: EdgeId) -> Result<Option<(Point3, Vec3)>> {
    let Some(curve) = edge::curve(b, e)? else {
        return Ok(None);
    };
    let Some((_, vector)) = proven_line(curve)? else {
        return Ok(None);
    };
    let ivl = edge::interval(b, e)?;
    let middle = curve.evaluate_point(k, 0.5 * (ivl.min() + ivl.max()))?;
    Ok(Some((middle, vector)))
}

/// The centres of the balls that touch `rolling` at a point of the curve of `edge`, one of its
/// face's edges: a line for an edge proved straight ([`edge_line`]), the section of a
/// cylinder by a plane for an edge between one of each. `None` for any other edge.
fn edge_locus(
    k: &Kernel,
    b: &Brep,
    e: EdgeId,
    rolling: &Support,
    tol: f64,
) -> Result<Option<Locus>> {
    if edge::curve(b, e)?.is_none() {
        return Ok(None);
    }
    if let Some((point, vector)) = edge_line(k, b, e)? {
        let Ok(dir) = vector.unitize() else {
            return Ok(None);
        };
        // on a cylinder a straight edge is a ruling: the normal is the same all along it
        if rolling.quadric.kind == QuadricKind::Cylinder
            && dir.cross(rolling.quadric.dir).length() > DIR_TOL
        {
            return Ok(None);
        }
        let foot = match rolling.foot_of(point) {
            Some(foot) if foot.distance(point) <= tol => foot,
            _ => return Ok(None),
        };
        return Ok(Some(Locus::Line {
            origin: rolling.centre_at(foot),
            dir,
        }));
    }
    let faces = edge::faces(b, e, None)?;
    let [f0, f1] = faces.as_slice() else {
        return Ok(None);
    };
    let other = if *f0 == rolling.face { *f1 } else { *f0 };
    let Some(beside) = face_quadric(k, b, other, tol)? else {
        return Ok(None);
    };
    Ok(match (rolling.quadric.kind, beside.kind) {
        (QuadricKind::Plane, QuadricKind::Cylinder) => {
            plane_section(&rolling.quadric, &beside, beside.radius).map(|locus| match locus {
                Locus::Trig { origin, a, b } => Locus::Trig {
                    origin: origin + rolling.quadric.dir * rolling.offset,
                    a,
                    b,
                },
                line @ Locus::Line { .. } => line,
            })
        }
        (QuadricKind::Cylinder, QuadricKind::Plane) => {
            // the foot's radial line carries the centre: the same section, of the cylinder
            // moved by the offset, in the plane tilted with it
            let cylinder = &rolling.quadric;
            let radius = cylinder.radius + cylinder.side * rolling.offset;
            let (Some((e1, e2)), slope) = (frame_of(cylinder.dir), beside.dir.dot(cylinder.dir))
            else {
                return Ok(None);
            };
            if slope.abs() <= DIR_TOL {
                return Ok(None);
            }
            let rise = |e: Vec3| cylinder.dir * (beside.dir.dot(e) / slope) * cylinder.radius;
            let origin = cylinder.point
                + cylinder.dir * (beside.dir.dot(beside.point - cylinder.point) / slope);
            Some(Locus::Trig {
                origin,
                a: e1 * radius - rise(e1),
                b: e2 * radius - rise(e2),
            })
        }
        _ => None,
    })
}

/// The centre curve of the balls on the fixed plane's offset and the side's: a line between
/// two planes, the section of the side's offset cylinder by the fixed offset plane otherwise.
fn spine_locus(fixed: &BlendQuadric, side: &BlendQuadric, near: Point3) -> Option<Locus> {
    match side.kind {
        QuadricKind::Plane => {
            let dir = fixed.dir.cross(side.dir).unitize().ok()?;
            if fixed.dir.cross(side.dir).length() <= DIR_TOL {
                return None;
            }
            // the point of the line nearest `near`: `near` moved in the plane of the normals
            let (a, b) = (fixed.dir, side.dir);
            let (ga, gb) = (a.dot(fixed.point - near), b.dot(side.point - near));
            let ab = a.dot(b);
            let det = 1.0 - ab * ab;
            let origin = near + a * ((ga - ab * gb) / det) + b * ((gb - ab * ga) / det);
            Some(Locus::Line { origin, dir })
        }
        QuadricKind::Cylinder => plane_section(fixed, side, side.radius),
        _ => None,
    }
}

/// A position on a spine: the centre, and for a section of a cylinder the unit radial
/// direction of the centre about the cylinder's axis.
#[derive(Debug, Clone, Copy)]
struct Spine {
    locus: Locus,
    /// The cylinder's axis (a point and the unit direction) for a `Trig` locus.
    axis: Option<(Point3, Vec3)>,
    /// `+1` where the locus's parameter grows toward the end, `-1` where it falls.
    sense: f64,
}

impl Spine {
    /// The locus's parameter change from `from` to `to`, both on the spine, toward the end
    /// (negative behind `from`): a length on a line, an angle in `(-pi, pi]` on a section.
    fn advance(&self, from: Point3, to: Point3) -> Option<f64> {
        match (self.locus, self.axis) {
            (Locus::Line { dir, .. }, _) => Some((to - from).dot(dir) * self.sense),
            (Locus::Trig { .. }, Some((point, axis))) => {
                let u = across(from - point, axis).unitize().ok()?;
                let v = across(to - point, axis).unitize().ok()?;
                Some(det::atan2(u.cross(v).dot(axis), u.dot(v)) * self.sense)
            }
            (Locus::Trig { .. }, None) => None,
        }
    }

    /// The point `advance` ahead of `from` (behind it where negative), in [`Self::advance`]'s
    /// measure.
    fn point(&self, from: Point3, advance: f64) -> Option<Point3> {
        match (self.locus, self.axis) {
            (Locus::Line { dir, .. }, _) => Some(from + dir * (advance * self.sense)),
            (Locus::Trig { origin, a, b }, Some((point, axis))) => {
                let (e1, e2) = frame_of(axis)?;
                let u = across(from - point, axis).unitize().ok()?;
                let angle = det::atan2(u.dot(e2), u.dot(e1)) + advance * self.sense;
                Some(origin + a * det::cos(angle) + b * det::sin(angle))
            }
            (Locus::Trig { .. }, None) => None,
        }
    }

    /// The unit tangent at `at`, toward the end.
    fn tangent(&self, at: Point3) -> Option<Vec3> {
        match (self.locus, self.axis) {
            (Locus::Line { dir, .. }, _) => Some(dir * self.sense),
            (Locus::Trig { origin, a, b }, Some((point, axis))) => {
                // the angle of `at` about the axis, in the frame the locus was built in
                let (e1, e2) = frame_of(axis)?;
                let u = across(at - point, axis).unitize().ok()?;
                let (cos, sin) = (u.dot(e1), u.dot(e2));
                let _ = origin;
                ((b * cos - a * sin) * self.sense).unitize().ok()
            }
            (Locus::Trig { .. }, None) => None,
        }
    }
}

/// The spine of the pair `fixed`, `side` through `at`, its sense that of `toward`.
fn spine_through(
    fixed: &BlendQuadric,
    side: &BlendQuadric,
    at: Point3,
    toward: Vec3,
) -> Option<Spine> {
    let locus = spine_locus(fixed, side, at)?;
    let axis = (side.kind == QuadricKind::Cylinder).then_some((side.point, side.dir));
    let mut spine = Spine {
        locus,
        axis,
        sense: 1.0,
    };
    let along = spine.tangent(at)?.dot(toward);
    if along.abs() <= DIR_TOL * toward.length() {
        return None;
    }
    if along < 0.0 {
        spine.sense = -1.0;
    }
    Some(spine)
}

/// A root on an edge of a face a rail rolls on.
#[derive(Debug, Clone, Copy)]
struct Candidate {
    /// 0: the fixed side's rail, 1: the rail that transfers (walk order, not the solver's).
    walker: usize,
    edge: EdgeId,
    edge_param: f64,
    centre: Point3,
    advance: f64,
    /// Strictly inside its edge: not within the tolerance of an end of it.
    clean: bool,
}

/// What the walk reads the body with: the copy the tests that build trims run on.
struct Reader<'a, 'b> {
    k: &'a Kernel,
    lazy: &'a mut LazyBrep<'b>,
    tol: f64,
    tangency: f64,
}

impl Reader<'_, '_> {
    /// Whether `point`, on `face`'s surface, lies in the face (on its edges too).
    fn in_face(&mut self, face: FaceId, point: Point3) -> Result<bool> {
        let b = self.lazy.get_mut()?;
        let zone = face2::tolerance(b, face)?;
        let mut class = PointClassification::new(zone);
        point_3d_classify(
            self.k,
            b,
            face,
            point,
            zone,
            true,
            &mut class,
            Point3dClassifyOptions::default(),
        )?;
        Ok(class.point_class() != PointClassType::Unknown)
    }

    /// Whether the faces at `e` are tangent at `param`, and whether their normals oppose.
    fn smooth(&mut self, e: EdgeId, param: f64) -> Result<(bool, bool)> {
        test_manifold_tangent_rollover_at(self.k, self.lazy.get_mut()?, e, param, self.tangency)
    }

    /// The roots on the edges of `rolling`'s face against the other support's offset `on`,
    /// each with its advance along `spine` from `entry`; `None` where an edge's class is not
    /// read or a root is not certified. The edges between the two supports' faces carry no
    /// section and are not read.
    fn candidates(
        &mut self,
        walker: usize,
        rolling: &Support,
        other_face: FaceId,
        on: &BlendQuadric,
        spine: &Spine,
        entry: Point3,
    ) -> Result<Option<Vec<Candidate>>> {
        let b = self.lazy.get();
        let mut out = Vec::new();
        for e in face_p4::edges(b, rolling.face, None, false, None)? {
            let faces = edge::faces(b, e, None)?;
            if faces.contains(&other_face) {
                continue;
            }
            let Some(locus) = edge_locus(self.k, b, e, rolling, self.tol)? else {
                return Ok(None);
            };
            let Some(centres) = locus_roots(self.k, &locus, on, self.tol)? else {
                return Ok(None);
            };
            let edge_tol = edge::tolerance(b, e)?.max(CURVE_TOL);
            for centre in centres {
                let Some(foot) = rolling.foot_of(centre) else {
                    return Ok(None);
                };
                // an edge with no closest point carries no crossing; a query that stops or
                // fails says nothing of the edge and is passed on
                let Some(drop) = crate::query::edge::closest_point(self.k, b, e, foot)? else {
                    continue;
                };
                let off = drop.distance;
                if off > self.tol.max(edge_tol) {
                    continue;
                }
                let Some(curve) = edge::curve(b, e)? else {
                    return Ok(None);
                };
                let ivl = edge::interval(b, e)?;
                let ends = [
                    curve.evaluate_point(self.k, ivl.min())?,
                    curve.evaluate_point(self.k, ivl.max())?,
                ];
                let clean = off <= edge_tol && ends.iter().all(|p| p.distance(foot) > self.tol);
                let Some(advance) = spine.advance(entry, centre) else {
                    return Ok(None);
                };
                out.push(Candidate {
                    walker,
                    edge: e,
                    edge_param: drop.parameter,
                    centre,
                    advance,
                    clean,
                });
            }
        }
        Ok(Some(out))
    }
}

/// The events of one end, as the walk found them.
struct Walk {
    /// The solver's side that transfers.
    side: usize,
    start: Point3,
    transfers: Vec<Transfer>,
    /// `[fixed, side]`, each with the face across its edge and its place among the transfers
    /// (how many came before it).
    ends: [(EndEvent, FaceId, usize); 2],
    fixed: Support,
    last_side: Support,
    /// The section nearest the start, behind it, where this solver's own piece ends.
    far: Section,
}

impl Walk {
    /// Whether both rails end at one ball: the walk takes such a pair of ends as one event.
    fn ends_at_one_ball(&self) -> bool {
        let [(fixed, _, _), (side, _, _)] = &self.ends;
        fixed.section == side.section
    }

    /// Whether a rail crosses a smooth edge that ends at `at` itself.
    fn crosses_an_edge_of(&self, b: &Brep, at: VertexId) -> Result<bool> {
        for transfer in &self.transfers {
            let ends = [
                edge::start_vertex(b, transfer.edge)?,
                edge::end_vertex(b, transfer.edge)?,
            ];
            if ends.contains(&Some(at)) {
                return Ok(true);
            }
        }
        Ok(false)
    }
}

/// The cutting plane against the ball section `section`: the signed distances of the side
/// foot and of the fixed foot (negative on the start's side), the largest signed distance of
/// the arc between them, and the crossings strictly between them by `tol`.
#[derive(Debug)]
struct SeamCut {
    side_foot: f64,
    fixed_foot: f64,
    /// The largest signed distance over the arc from the side foot to the fixed foot: the
    /// circle's extremum along the plane's normal where its angle lies in the arc, else the
    /// larger of the feet's.
    highest: f64,
    crossings: Vec<(f64, Point3)>,
    reach: f64,
}

impl SeamCut {
    /// Whether the whole arc, its feet and every point between them, is before the plane by
    /// more than `tol`.
    fn clear(&self, tol: f64) -> bool {
        self.crossings.is_empty() && self.highest < -tol
    }
}

/// `section`'s arc from the side foot to the fixed foot against the plane through `point`
/// with the unit normal `normal`.
fn seam_cut(
    section: &Section,
    side: usize,
    point: Point3,
    normal: Vec3,
    tol: f64,
) -> Option<SeamCut> {
    let fixed = 1_usize.checked_sub(side)?;
    let (side_foot, fixed_foot) = (*section.feet.get(side)?, *section.feet.get(fixed)?);
    let (ru, rv) = (side_foot - section.centre, fixed_foot - section.centre);
    let radius = ru.length();
    let u = ru.unitize().ok()?;
    let w = across(rv, u).unitize().ok()?;
    let reach = det::atan2(rv.dot(w), rv.dot(u));
    let (a, b) = (radius * normal.dot(u), radius * normal.dot(w));
    let d = normal.dot(point - section.centre);
    let margin = tol / radius;
    let mut crossings = Vec::new();
    let r2 = a * a + b * b;
    let q = r2 - d * d;
    if r2 > 0.0 && q >= 0.0 {
        let s = q.sqrt();
        for (cos, sin) in [
            ((a * d - b * s) / r2, (b * d + a * s) / r2),
            ((a * d + b * s) / r2, (b * d - a * s) / r2),
        ] {
            let angle = det::atan2(sin, cos);
            if angle > margin && angle < reach - margin {
                crossings.push((angle, section.centre + (u * cos + w * sin) * radius));
            }
        }
        crossings.sort_by(|x, y| x.0.total_cmp(&y.0));
    }
    let (side_foot, fixed_foot) = (
        normal.dot(side_foot - point),
        normal.dot(fixed_foot - point),
    );
    // the distance along the arc is `a cos t + b sin t - d`: largest at `atan2(b, a)`, where
    // it is `sqrt(a^2 + b^2) - d`, or at a foot where that angle is not in the arc
    let turn = det::atan2(b, a);
    let highest = if r2 > 0.0 && turn > 0.0 && turn < reach {
        r2.sqrt() - d
    } else {
        side_foot.max(fixed_foot)
    };
    Some(SeamCut {
        side_foot,
        fixed_foot,
        highest,
        crossings,
        reach,
    })
}

/// The pattern in which the cutting plane meets the transfers' ball sections, from their
/// cuts in walk order (`cuts`), where the rail on the fixed face ends after `fixed_place` of
/// them: a chain where each section from the first one met on is crossed once, with the fixed
/// rail ending before them (or after them all where none is met); twice where only the last
/// is met, crossed twice with both its feet before the plane. A section is not met where its
/// whole arc is before the plane by more than `tol` ([`SeamCut::clear`]): one whose feet are
/// but whose arc comes nearer between them is met, and crossed by neither count. `None` for
/// any other.
fn run_out_of(cuts: &[SeamCut], fixed_place: usize, tol: f64) -> Option<RunOut> {
    let met = cuts
        .iter()
        .position(|c| !c.clear(tol))
        .unwrap_or(cuts.len());
    let tail = cuts.get(met..).unwrap_or_default();
    let once = |c: &SeamCut| c.crossings.len() == 1 && c.side_foot < -tol && c.fixed_foot > tol;
    let twice = |c: &SeamCut| c.crossings.len() == 2 && c.side_foot < -tol && c.fixed_foot < -tol;
    if tail.iter().all(once) {
        // the fixed rail ends before the first of the sections crossed, or after them all
        let expected = if tail.is_empty() { cuts.len() } else { met };
        let ks = tail
            .iter()
            .filter_map(|c| c.crossings.first().map(|x| x.1))
            .collect();
        (fixed_place == expected).then_some(RunOut::Chain { ks })
    } else if let ([last], true) = (tail, tail.iter().all(twice)) {
        let (side_k, plane_k) = (last.crossings.first()?, last.crossings.get(1)?);
        (fixed_place == cuts.len()).then_some(RunOut::Twice {
            k_plane: plane_k.1,
            k_side: side_k.1,
        })
    } else {
        None
    }
}

impl FilletSession<'_> {
    /// Plans each end of each solver ([`plan_end`]) and keeps the plans that are kept. A
    /// query that fails while an end is planned leaves that end without a plan; only a
    /// cancellation and an unported step are passed on.
    ///
    /// # Errors
    /// A cancellation or an unported step.
    pub(super) fn plan_end_supports(&mut self, k: &Kernel) -> Result<()> {
        let ids: Vec<FilletSolverId> = self
            .executive
            .solvers
            .iter()
            .filter_map(|object| match object {
                super::FilletObject::Solver(id) => Some(*id),
                _ => None,
            })
            .collect();
        let mut plans: Vec<(FilletSolverId, usize, EndPlan)> = Vec::new();
        {
            let mut lazy = LazyBrep::from(&*self.objects.target);
            for &id in &ids {
                for end in 0..2 {
                    let planned = match self.plan_end(k, &mut lazy, id, end) {
                        Ok(planned) => planned,
                        Err(e) if e.is_unported_or_cancelled() => return Err(e),
                        Err(_) => Err(NoPlan::Uncertified("query failed")),
                    };
                    // kept: a chain run-out (the end face crosses each of the last ball
                    // sections once, or meets none); one that crosses a section twice is not
                    // built yet
                    if let Ok(plan) = planned {
                        if matches!(plan.run_out, RunOut::Chain { .. }) {
                            plans.push((id, end, plan));
                        }
                    }
                }
            }
        }
        // a solver planned at both of its ends is not planned: the pieces of one end are made
        // from the geometry the other end's are
        let twice: Vec<FilletSolverId> = plans
            .iter()
            .map(|(id, ..)| *id)
            .filter(|id| plans.iter().filter(|(other, ..)| other == id).count() > 1)
            .collect();
        plans.retain(|(id, ..)| !twice.contains(id));
        for (id, end, plan) in plans {
            if let Some(slot) = self
                .objects
                .solver_mut(id)?
                .base_mut()
                .end_plans
                .get_mut(end)
            {
                *slot = Some(plan);
            }
        }
        Ok(())
    }

    /// The plan of solver `id`'s end `end` (0: its edge's start, 1: its end), or why it has
    /// none.
    fn plan_end(
        &self,
        k: &Kernel,
        lazy: &mut LazyBrep<'_>,
        id: FilletSolverId,
        end: usize,
    ) -> Result<std::result::Result<EndPlan, NoPlan>> {
        // G1
        let Some(inputs) = self.rollover_inputs(id)? else {
            return Ok(Err(NoPlan::NotARound));
        };
        if inputs.not_circular {
            return Ok(Err(NoPlan::NotARound));
        }
        let target = &*self.objects.target;
        // G2
        let vertices = [
            edge::start_vertex(target, inputs.edge)?,
            edge::end_vertex(target, inputs.edge)?,
        ];
        let (Some(Some(at)), Some(Some(far_vertex))) = (
            vertices.get(end).copied(),
            vertices.get(1_usize.saturating_sub(end)).copied(),
        ) else {
            return Ok(Err(NoPlan::NotAnEnd));
        };
        if at == far_vertex || !self.is_lone_end(at) {
            return Ok(Err(NoPlan::NotAnEnd));
        }
        let tol = target
            .tolerance()
            .max(self.objects.solver(id)?.base().approx_tol_3d);
        let mut reader = Reader {
            k,
            lazy,
            tol,
            tangency: inputs.tangency,
        };
        let walk = match walk_sides(&mut reader, &inputs, at, far_vertex)? {
            Ok(walk) => walk,
            Err(why) => return Ok(Err(why)),
        };
        finish_plan(&mut reader, &walk, at)
    }

    /// Whether the corner at `vertex` is an End of one blended edge.
    fn is_lone_end(&self, vertex: VertexId) -> bool {
        session_corner_of_vertex(&self.executive, vertex)
            .and_then(|corner| self.objects.corners.get(corner.0 as usize))
            .is_some_and(|corner| {
                corner.kind == FilletCornerKind::NByOne
                    && corner.solver_eus.as_ref().is_some_and(|eus| eus.len() == 1)
            })
    }
}

/// Walks both rails of the solver from the middle of its edge to its end at `at`.
#[allow(clippy::too_many_lines)]
fn walk_sides(
    reader: &mut Reader<'_, '_>,
    inputs: &Inputs,
    at: VertexId,
    far_vertex: VertexId,
) -> Result<std::result::Result<Walk, NoPlan>> {
    let (k, tol) = (reader.k, reader.tol);
    let b = reader.lazy.get();
    let mut supports = Vec::new();
    for (&face, &offset) in inputs.faces.iter().zip(&inputs.offsets) {
        let Some(quadric) = face_quadric(k, b, face, tol)? else {
            return Ok(Err(NoPlan::Class));
        };
        supports.push(Support {
            face,
            quadric,
            offset,
        });
    }
    let [s0, s1] = supports.as_slice() else {
        return Ok(Err(NoPlan::Class));
    };
    // the middle of the edge, and the ball there
    let Some(curve) = edge::curve(b, inputs.edge)? else {
        return Ok(Err(NoPlan::Class));
    };
    let interval = edge::interval(b, inputs.edge)?;
    let middle = curve.evaluate_point(k, interval.evaluate(0.5))?;
    // the direction toward the end: the straight line from the middle, then the edge's own at
    // the far vertex and at the middle, since along a curved edge that line can point back at
    // the far vertex. An end only the second walk reaches, or one with both rail ends at one
    // ball, is planned where the edge ends on the smooth edge a rail crosses. Beside it the end
    // is left to the trace, which needs no plan
    let straight = crate::topology::vertex::point(b, at)? - middle;
    let (far_at, sense) = if edge::start_vertex(b, inputs.edge)? == Some(at) {
        (1.0, -1.0)
    } else {
        (0.0, 1.0)
    };
    let mut toward = [Vec3::ZERO; 2];
    for (direction, at) in toward.iter_mut().zip([far_at, 0.5]) {
        let values = curve.evaluate(k, interval.evaluate(at), 1, true, true)?;
        let Some(&tangent) = values.get(1) else {
            return Ok(Err(NoPlan::Class));
        };
        *direction = tangent * sense;
    }
    let far_point = crate::topology::vertex::point(b, far_vertex)?;
    // the fixed side is a plane; where both are, each is tried as the fixed one and the side
    // that transfers decides
    let mut found: Option<Walk> = None;
    let mut why = NoPlan::FixedSupport;
    for (toward, along_the_edge) in [([straight; 2], false), (toward, true)] {
        for (fixed, side, side_index) in [(s0, s1, 1_usize), (s1, s0, 0)] {
            // the first walk that can give a plan is kept
            if fixed.quadric.kind != QuadricKind::Plane || found.is_some() {
                continue;
            }
            match walk_from(reader, fixed, side, side_index, middle, far_point, toward)? {
                Ok(walk) => {
                    // a walk without a crossing gives no plan, and can have gone the wrong way
                    let anywhere =
                        !along_the_edge && !walk.transfers.is_empty() && !walk.ends_at_one_ball();
                    if anywhere || walk.crosses_an_edge_of(reader.lazy.get(), at)? {
                        found = Some(walk);
                    } else {
                        why = NoPlan::Transfers;
                    }
                }
                Err(reason) => {
                    if why == NoPlan::FixedSupport || reason != NoPlan::Transfers {
                        why = reason;
                    }
                }
            }
        }
    }
    Ok(found.ok_or(why))
}

/// The walk with `fixed` the fixed support and `side` the one that transfers. The last argument
/// is the edge's direction toward the planned end, at the far vertex and at the middle.
#[allow(clippy::too_many_lines)]
fn walk_from(
    reader: &mut Reader<'_, '_>,
    fixed: &Support,
    side: &Support,
    side_index: usize,
    middle: Point3,
    far_point: Point3,
    [far_toward, middle_toward]: [Vec3; 2],
) -> Result<std::result::Result<Walk, NoPlan>> {
    let tol = reader.tol;
    let Some(fixed_offset) = fixed.offset_quadric(tol) else {
        return Ok(Err(NoPlan::Class));
    };
    let Some(mut side_offset) = side.offset_quadric(tol) else {
        return Ok(Err(NoPlan::Class));
    };
    // the start: the ball whose foot on the side lies in the plane through the far vertex of
    // the edge, square to it there (the point of the spine nearest that vertex), where both
    // its feet are in their faces; else the same at the middle of the edge
    let spine_point = |near: Point3| -> Option<Point3> {
        match spine_locus(&fixed_offset, &side_offset, near)? {
            Locus::Line { origin, .. } => Some(origin),
            Locus::Trig { origin, a, b } => {
                let (e1, e2) = frame_of(side_offset.dir)?;
                let u = across(near - side_offset.point, side_offset.dir)
                    .unitize()
                    .ok()?;
                Some(origin + a * u.dot(e1) + b * u.dot(e2))
            }
        }
    };
    let mut chosen = None;
    for (near, from_far) in [(far_point, true), (middle, false)] {
        let Some(centre) = spine_point(near) else {
            return Ok(Err(NoPlan::FixedSupport));
        };
        let (Some(fixed_foot), Some(side_foot)) = (fixed.foot_of(centre), side.foot_of(centre))
        else {
            return Ok(Err(NoPlan::Class));
        };
        if reader.in_face(fixed.face, fixed_foot)? && reader.in_face(side.face, side_foot)? {
            chosen = Some((centre, from_far));
            break;
        }
    }
    let Some((start, from_far)) = chosen else {
        return Ok(Err(NoPlan::Uncertified("start feet")));
    };
    let toward = if from_far { far_toward } else { middle_toward };
    let Some(mut spine) = spine_through(&fixed_offset, &side_offset, start, toward) else {
        return Ok(Err(NoPlan::FixedSupport));
    };
    let section_at = |centre: Point3, spine: &Spine, side: &Support, station: f64| {
        let mut feet = [centre; 2];
        let fixed_slot = 1_usize.saturating_sub(side_index);
        if let (Some(slot), Some(foot)) = (feet.get_mut(fixed_slot), fixed.foot_of(centre)) {
            *slot = foot;
        }
        if let (Some(slot), Some(foot)) = (feet.get_mut(side_index), side.foot_of(centre)) {
            *slot = foot;
        }
        spine.tangent(centre).map(|normal| Section {
            centre,
            feet,
            normal,
            station,
        })
    };
    // the far end of the solver's own piece: the start where it is at the far vertex, else
    // the first event behind the start on either rail, or the section in the plane through
    // the far vertex square to the spine at the start, whichever is nearer
    let mut far_advance = 0.0;
    let mut far_centre = Some(start);
    if !from_far {
        far_advance = f64::INFINITY;
        far_centre = None;
        let mut behind = spine;
        behind.sense = -spine.sense;
        for (walker, rolling, other, on) in [
            (0_usize, fixed, side.face, &side_offset),
            (1, side, fixed.face, &fixed_offset),
        ] {
            let Some(list) = reader.candidates(walker, rolling, other, on, &behind, start)? else {
                return Ok(Err(NoPlan::Class));
            };
            for c in list {
                if c.advance > 0.0 && c.advance < far_advance {
                    far_advance = c.advance;
                    far_centre = Some(c.centre);
                }
            }
        }
        if let Some(tangent) = behind.tangent(start) {
            // the plane through the far vertex square to the edge there, read as the plane
            // square to the spine at the start for a first bound, then at the centre found
            let plane = BlendQuadric {
                kind: QuadricKind::Plane,
                point: far_point,
                dir: tangent,
                ..BlendQuadric::default()
            };
            if let Some(centres) = locus_roots(reader.k, &spine.locus, &plane, tol)? {
                for centre in centres {
                    if let Some(advance) = behind.advance(start, centre) {
                        if advance > 0.0 && advance < far_advance {
                            far_advance = advance;
                            far_centre = Some(centre);
                        }
                    }
                }
            }
        }
    }
    let Some(far) = far_centre.and_then(|c| section_at(c, &spine, side, -far_advance)) else {
        return Ok(Err(NoPlan::Uncertified("u2@1004")));
    };

    let mut side_now = *side;
    let mut entry = start;
    let mut entry_edge: Option<EdgeId> = None;
    let mut station = 0.0;
    let mut transfers: Vec<Transfer> = Vec::new();
    let mut ends: [Option<(EndEvent, FaceId, usize)>; 2] = [None, None];
    // each step ends a rail (twice at most) or carries the side rail across an edge it has
    // not crossed before: the steps are bounded by the body's edges
    let limit = reader.lazy.get().edges().len().saturating_add(2);
    let mut crossed: Vec<EdgeId> = Vec::new();
    let mut steps = 0_usize;
    loop {
        let [fixed_end, side_end] = &ends;
        if fixed_end.is_some() && side_end.is_some() {
            break;
        }
        let mut list = Vec::new();
        if fixed_end.is_none() {
            let Some(more) =
                reader.candidates(0, fixed, side_now.face, &side_offset, &spine, entry)?
            else {
                return Ok(Err(NoPlan::Class));
            };
            list.extend(more);
        }
        if side_end.is_none() {
            let Some(more) =
                reader.candidates(1, &side_now, fixed.face, &fixed_offset, &spine, entry)?
            else {
                return Ok(Err(NoPlan::Class));
            };
            list.extend(more);
        }
        steps = steps.saturating_add(1);
        if steps > limit {
            return Ok(Err(NoPlan::Uncertified(
                "more steps than the body has edges",
            )));
        }
        // ahead of the entry; the entry's own root on the edge just crossed is not an event
        // and at a start at the far vertex the events there are the far end's
        let at_far_start = from_far && entry_edge.is_none();
        list.retain(|c| {
            let near = c.centre.distance(entry) <= tol;
            let same = entry_edge == Some(c.edge) && near;
            c.advance > 0.0 && !same && !(at_far_start && near)
        });
        list.sort_by(|x, y| x.advance.total_cmp(&y.advance));
        let Some(next) = list.first().copied() else {
            return Ok(Err(NoPlan::Uncertified("u4@1050")));
        };
        // certified order: nothing else within the tolerance of the first, the first not
        // within it of the entry, and strictly inside its edge. The one pair allowed is both
        // rails ending on sharp edges at one ball, as where the supports meet the end face at
        // equal angles: neither end depends on the other
        let mut crowd = list
            .iter()
            .skip(1)
            .filter(|c| c.centre.distance(next.centre) <= tol);
        let with = match (crowd.next().copied(), crowd.next()) {
            (None, _) => None,
            (Some(c), None)
                if c.walker != next.walker
                    && !reader.smooth(next.edge, next.edge_param)?.0
                    && !reader.smooth(c.edge, c.edge_param)?.0 =>
            {
                Some(c)
            }
            _ => return Ok(Err(NoPlan::Uncertified("two events within the tolerance"))),
        };
        if !next.clean || with.is_some_and(|c| !c.clean) {
            return Ok(Err(NoPlan::Uncertified("event at an end of its edge")));
        }
        if next.centre.distance(entry) <= tol {
            return Ok(Err(NoPlan::Uncertified(
                "event within the tolerance of the last",
            )));
        }
        // between the two events each rail that has not ended is in its face
        let Some(between) = spine.point(entry, 0.5 * next.advance) else {
            return Ok(Err(NoPlan::Uncertified("between")));
        };
        for (ended, support) in [
            (fixed_end.is_some(), fixed),
            (side_end.is_some(), &side_now),
        ] {
            if ended {
                continue;
            }
            let Some(foot) = support.foot_of(between) else {
                return Ok(Err(NoPlan::Uncertified("between")));
            };
            if !reader.in_face(support.face, foot)? {
                return Ok(Err(NoPlan::Uncertified(
                    "a rail leaves its face between events",
                )));
            }
        }
        let Some(tangent) = spine.tangent(entry) else {
            return Ok(Err(NoPlan::Uncertified("u6@1062")));
        };
        if (next.centre - entry).dot(tangent) <= 0.0 {
            return Ok(Err(NoPlan::Uncertified("u7@1065")));
        }
        station += next.centre.distance(entry);
        let Some(section) = section_at(next.centre, &spine, &side_now, station) else {
            return Ok(Err(NoPlan::Uncertified("u8@1069")));
        };
        let (smooth, opposite) = reader.smooth(next.edge, next.edge_param)?;
        let (rolling_face, other_done, other_face) = if next.walker == 0 {
            (fixed.face, side_end.is_some(), side_now.face)
        } else {
            (side_now.face, fixed_end.is_some(), fixed.face)
        };
        // the other rail's foot is in its face while that rail has not ended
        if !other_done {
            let other_foot = if next.walker == 0 {
                side_now.foot_of(next.centre)
            } else {
                fixed.foot_of(next.centre)
            };
            let Some(other_foot) = other_foot else {
                return Ok(Err(NoPlan::Uncertified("u9@1085")));
            };
            if !reader.in_face(other_face, other_foot)? {
                return Ok(Err(NoPlan::Uncertified("u10@1088")));
            }
        }
        let b = reader.lazy.get();
        let faces = edge::faces(b, next.edge, None)?;
        let Some(&beyond) = faces.iter().find(|&&f| f != rolling_face) else {
            return Ok(Err(NoPlan::Uncertified("u11@1094")));
        };
        if faces.len() != 2 {
            return Ok(Err(NoPlan::Uncertified("u12@1097")));
        }
        if !smooth {
            let event = EndEvent {
                side: if next.walker == 0 {
                    1_usize.saturating_sub(side_index)
                } else {
                    side_index
                },
                edge: next.edge,
                edge_param: next.edge_param,
                section,
            };
            if let Some(slot) = ends.get_mut(next.walker) {
                *slot = Some((event, beyond, transfers.len()));
            }
            if let Some(c) = with {
                let faces = edge::faces(b, c.edge, None)?;
                let (&[f0, f1], true) = (faces.as_slice(), other_face != rolling_face) else {
                    return Ok(Err(NoPlan::Uncertified("the edge of a rail's end")));
                };
                let event = EndEvent {
                    side: 1_usize.saturating_sub(event.side),
                    edge: c.edge,
                    edge_param: c.edge_param,
                    section,
                };
                if let Some(slot) = ends.get_mut(c.walker) {
                    let across = if f0 == other_face { f1 } else { f0 };
                    *slot = Some((event, across, transfers.len()));
                }
            }
            entry = next.centre;
            entry_edge = Some(next.edge);
            continue;
        }
        if next.walker == 0 {
            return Ok(Err(NoPlan::FixedTransfers));
        }
        // a side that closes on itself (a ring of smooth faces) brings the rail back to an
        // edge it crossed: that walk has no end
        if crossed.contains(&next.edge) {
            return Ok(Err(NoPlan::Uncertified(
                "the side rail comes back to an edge it crossed",
            )));
        }
        crossed.push(next.edge);
        let Some(quadric) = face_quadric(reader.k, b, beyond, tol)? else {
            return Ok(Err(NoPlan::Class));
        };
        let onto = Support {
            face: beyond,
            quadric,
            offset: if opposite {
                -side_now.offset
            } else {
                side_now.offset
            },
        };
        let Some(onto_offset) = onto.offset_quadric(tol) else {
            return Ok(Err(NoPlan::Class));
        };
        let kind = if same_surface(&side_now.quadric, &onto.quadric, tol) {
            TransferKind::SameSurface
        } else {
            TransferKind::NewSurface
        };
        // the centre lies on the reached face's offset too: the supports are tangent there
        if onto_offset.distance(next.centre) > tol {
            return Ok(Err(NoPlan::Uncertified("u13@1142")));
        }
        transfers.push(Transfer {
            side: side_index,
            edge: next.edge,
            edge_param: next.edge_param,
            from: side_now.face,
            onto: beyond,
            kind,
            opposite,
            section,
        });
        let Some(next_spine) =
            spine_through(&fixed_offset, &onto_offset, next.centre, section.normal)
        else {
            return Ok(Err(NoPlan::Uncertified("u14@1156")));
        };
        spine = next_spine;
        side_now = onto;
        side_offset = onto_offset;
        entry = next.centre;
        entry_edge = Some(next.edge);
    }
    let [Some(fixed_end), Some(side_end)] = ends else {
        return Ok(Err(NoPlan::Uncertified("u15@1165")));
    };
    Ok(Ok(Walk {
        side: side_index,
        start,
        transfers,
        ends: [fixed_end, side_end],
        fixed: *fixed,
        last_side: side_now,
        far,
    }))
}

/// The gate's remaining conditions on a walk, the run-out's pattern and the bound.
#[allow(clippy::too_many_lines)]
fn finish_plan(
    reader: &mut Reader<'_, '_>,
    walk: &Walk,
    at: VertexId,
) -> Result<std::result::Result<EndPlan, NoPlan>> {
    let tol = reader.tol;
    let b = reader.lazy.get();
    let [(fixed_end, fixed_cut, fixed_place), (side_end, side_cut, _)] = &walk.ends;
    // G3: one cutting face, a plane
    if fixed_cut != side_cut {
        return Ok(Err(NoPlan::CuttingFace));
    }
    let Some(cutting) = face_quadric(reader.k, b, *fixed_cut, tol)? else {
        return Ok(Err(NoPlan::CuttingFace));
    };
    if cutting.kind != QuadricKind::Plane {
        return Ok(Err(NoPlan::CuttingFace));
    }
    // G4: one transfer onto another surface, onto a plane
    let mut new_surfaces = walk
        .transfers
        .iter()
        .filter(|t| t.kind == TransferKind::NewSurface);
    let (Some(reached), None) = (new_surfaces.next(), new_surfaces.next()) else {
        return Ok(Err(NoPlan::Transfers));
    };
    if walk.last_side.quadric.kind != QuadricKind::Plane {
        return Ok(Err(NoPlan::Transfers));
    }
    // the cutting plane's normal away from the start
    let mut normal = cutting.dir;
    if normal.dot(walk.start - cutting.point) > 0.0 {
        normal = -normal;
    }
    // G6: clear of the far end
    let Some(far) = seam_cut(&walk.far, walk.side, cutting.point, normal, tol) else {
        return Ok(Err(NoPlan::RunOut));
    };
    if !far.clear(tol) {
        return Ok(Err(NoPlan::RunOut));
    }
    // the pattern
    let mut cuts = Vec::new();
    for transfer in &walk.transfers {
        let Some(cut) = seam_cut(&transfer.section, walk.side, cutting.point, normal, tol) else {
            return Ok(Err(NoPlan::RunOut));
        };
        cuts.push(cut);
    }
    let Some(run_out) = run_out_of(&cuts, *fixed_place, tol) else {
        return Ok(Err(NoPlan::RunOut));
    };
    // Q, R and the vertex span a plane
    let fixed_slot = 1_usize.saturating_sub(walk.side);
    let (Some(&q), Some(&r)) = (
        fixed_end.section.feet.get(fixed_slot),
        side_end.section.feet.get(walk.side),
    ) else {
        return Ok(Err(NoPlan::RunOut));
    };
    let v = crate::topology::vertex::point(b, at)?;
    let (vq, vr) = (q - v, r - v);
    if vq.cross(vr).length() <= tol * vq.length().max(vr.length()) {
        return Ok(Err(NoPlan::RunOut));
    }
    // the bound: the largest station the cutting plane reaches on the last piece, a cylinder
    // about the last spine
    let Some(last) = walk.transfers.last() else {
        return Ok(Err(NoPlan::Transfers));
    };
    let Some(last_cut) = cuts.last() else {
        return Ok(Err(NoPlan::Transfers));
    };
    let axis = last.section.normal;
    let slope = normal.dot(axis);
    if slope.abs() <= DIR_TOL {
        return Ok(Err(NoPlan::RunOut));
    }
    let (Some(&side_foot), Some(&plane_foot)) = (
        last.section.feet.get(walk.side),
        last.section.feet.get(fixed_slot),
    ) else {
        return Ok(Err(NoPlan::RunOut));
    };
    let centre = last.section.centre;
    let (ru, rv) = (side_foot - centre, plane_foot - centre);
    let radius = ru.length();
    let (Ok(u), Ok(w)) = (ru.unitize(), across(rv, ru * (1.0 / radius)).unitize()) else {
        return Ok(Err(NoPlan::RunOut));
    };
    let gap = normal.dot(cutting.point - centre);
    let along = |angle: f64| {
        (gap - radius * (det::cos(angle) * normal.dot(u) + det::sin(angle) * normal.dot(w))) / slope
    };
    let mut reach = along(0.0).max(along(last_cut.reach));
    let turn = det::atan2(normal.dot(w), normal.dot(u));
    for angle in [
        turn,
        turn + std::f64::consts::PI,
        turn - std::f64::consts::PI,
    ] {
        if angle > 0.0 && angle < last_cut.reach {
            reach = reach.max(along(angle));
        }
    }
    let bound_centre = centre + axis * reach;
    let mut bound_feet = [bound_centre; 2];
    if let Some(slot) = bound_feet.get_mut(walk.side) {
        *slot = bound_centre + ru;
    }
    if let Some(slot) = bound_feet.get_mut(fixed_slot) {
        *slot = bound_centre + rv;
    }
    let bound = Section {
        centre: bound_centre,
        feet: bound_feet,
        normal: axis,
        station: last.section.station + reach,
    };
    // T2: the piece on the reached face has three corners apart
    let corners: Vec<Point3> = match &run_out {
        RunOut::Chain { ks } => match ks.last() {
            Some(&k) => vec![side_foot, k, r],
            None => vec![side_foot, plane_foot, q, r],
        },
        RunOut::Twice { k_plane, k_side } => vec![side_foot, *k_side, r, plane_foot, *k_plane, q],
    };
    let mut apart: Vec<Point3> = Vec::new();
    for p in corners {
        if apart.iter().all(|o| o.distance(p) > tol) {
            apart.push(p);
        }
    }
    if apart.len() < 3 {
        return Ok(Err(NoPlan::BelowResolution));
    }
    // the radius at which the side rail's end on the cutting face reaches the smooth edge
    let event_radius = {
        let end_on_cut = {
            let curve = edge::curve(b, reached.edge)?;
            let ivl = edge::interval(b, reached.edge)?;
            let mut best: Option<(f64, Point3)> = None;
            if let Some(curve) = curve {
                for t in [ivl.min(), ivl.max()] {
                    let p = curve.evaluate_point(reader.k, t)?;
                    let d = normal.dot(p - cutting.point).abs();
                    if best.is_none_or(|(least, _)| d < least) {
                        best = Some((d, p));
                    }
                }
            }
            best
        };
        let Some((off, x0)) = end_on_cut else {
            return Ok(Err(NoPlan::Uncertified("u16@1362")));
        };
        if off > tol {
            return Ok(Err(NoPlan::Uncertified("u17@1365")));
        }
        let n_fixed = walk.fixed.quadric.dir;
        let n_side = walk.last_side.quadric.normal(x0);
        let gap = n_fixed.dot(walk.fixed.quadric.point - x0);
        let (s_fixed, s_side) = (walk.fixed.offset.signum(), walk.last_side.offset.signum());
        let denominator = s_side * n_fixed.dot(n_side) - s_fixed;
        if denominator.abs() <= DIR_TOL {
            return Ok(Err(NoPlan::Uncertified("u18@1376")));
        }
        gap / denominator
    };
    Ok(Ok(EndPlan {
        at,
        transfers: walk.transfers.clone(),
        end_events: if walk.side == 0 {
            [*side_end, *fixed_end]
        } else {
            [*fixed_end, *side_end]
        },
        cutting_face: *fixed_cut,
        run_out,
        bound,
        event_radius,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A stepped block whose side is a wall, a cylindrical strip tangent to it and a slanted
    /// plane tangent to the strip along the line `(x, line[0], line[1])`, with the slant's
    /// outward unit normal `slant`; the step face is `top[0] x + top[1] z = top[2]` and the
    /// end face `end[0] x + end[1] z = end[2]`, the body below both.
    struct Step {
        line: [f64; 2],
        slant: [f64; 2],
        top: [f64; 3],
        end: [f64; 3],
    }

    /// End face square to the strip's axis.
    const SQUARE: Step = Step {
        line: [20.0, 30.0],
        slant: [12.0 / 13.0, -5.0 / 13.0],
        top: [1.0, 1.0, 46.0],
        end: [1.0, 0.0, 15.0],
    };
    /// Drafted end face.
    const DRAFTED: Step = Step {
        line: [20.0, 27.0],
        slant: [0.8, -0.6],
        top: [3.0, 4.0, 164.0],
        end: [12.0, 5.0, 337.0],
    };

    impl Step {
        /// The ball of radius `r` that touches the step face and the side on the tangent line
        /// of the strip with the slant: the section at which the round of the step face's
        /// edges crosses onto the slant. Side 0 is the step face (fixed), side 1 the side.
        fn seam(&self, r: f64) -> Section {
            let [sx, sz, sd] = self.top;
            let len = det::hypot(sx, sz);
            let step = Vec3::new(sx / len, 0.0, sz / len);
            let slant = Vec3::new(0.0, self.slant[0], self.slant[1]);
            // the centre is r under the slant at the line and r under the step face
            let (cy, cz) = (self.line[0] - r * slant.y, self.line[1] - r * slant.z);
            let cx = (sd - sz * cz - r * len) / sx;
            let centre = Point3::new(cx, cy, cz);
            Section {
                centre,
                feet: [centre + step * r, centre + slant * r],
                normal: step.cross(slant).unitize().unwrap(),
                station: 0.0,
            }
        }

        /// The end face against the seam's section at `r`, and the pattern.
        fn run_out(&self, r: f64) -> (SeamCut, Option<RunOut>) {
            let tol = 2.0e-5;
            let [ex, ez, ed] = self.end;
            let len = det::hypot(ex, ez);
            let normal = Vec3::new(ex / len, 0.0, ez / len);
            let point = Point3::new(ed / ex, 0.0, 0.0);
            let section = self.seam(r);
            let cut = seam_cut(&section, 1, point, normal, tol).unwrap();
            // the rail on the step face ends before the seam where the seam's foot on it is
            // past the end face
            let fixed_place = usize::from(cut.fixed_foot < 0.0);
            let cuts = [cut];
            let pattern = run_out_of(&cuts, fixed_place, tol);
            let [cut] = cuts;
            for (_, k) in &cut.crossings {
                assert!(normal.dot(*k - point).abs() < 1e-12, "{r}: {k:?}");
                assert!((k.distance(section.centre) - r).abs() < 1e-12, "{r}: {k:?}");
            }
            (cut, pattern)
        }

        /// The patterns on each side of the three thresholds: `r_e`, where the side rail's
        /// end on the end face reaches the smooth edge; `r1`, where the step face's rail
        /// does; `r_t`, where the end face last touches the seam's section.
        fn assert_thresholds(&self, r_e: f64, r1: f64, r_t: f64) {
            for (threshold, step) in [(r_e, 1e-4), (r1, 1e-4), (r_t, 1e-4)] {
                assert!(threshold - step > 0.0 && step < 0.01);
            }
            // below r_e the seam is past the end face on both rails: the walk meets no
            // transfer, and the section alone is no pattern
            let (cut, pattern) = self.run_out(r_e - 1e-4);
            assert!(cut.side_foot > 0.0 && cut.fixed_foot > 0.0, "{cut:?}");
            assert_eq!(pattern, None);
            // r_e to r1: the end face crosses the seam's section once
            for r in [r_e + 1e-4, 0.5 * (r_e + r1), r1 - 1e-4] {
                let (cut, pattern) = self.run_out(r);
                assert!(cut.side_foot < 0.0 && cut.fixed_foot > 0.0, "{r}: {cut:?}");
                let Some(RunOut::Chain { ks }) = pattern else {
                    panic!("{r}: {pattern:?}");
                };
                assert_eq!(ks.len(), 1, "{r}");
            }
            // r1 to r_t: twice, both feet before the end face
            for r in [r1 + 1e-4, 0.5 * (r1 + r_t), r_t - 1e-4] {
                let (cut, pattern) = self.run_out(r);
                assert!(cut.side_foot < 0.0 && cut.fixed_foot < 0.0, "{r}: {cut:?}");
                let Some(RunOut::Twice { k_plane, k_side }) = pattern else {
                    panic!("{r}: {pattern:?}");
                };
                // the crossing nearer the step face's foot is the plane's
                let section = self.seam(r);
                let fixed = *section.feet.first().unwrap();
                assert!(k_plane.distance(fixed) < k_side.distance(fixed), "{r}");
            }
            // past r_t: clear of the section, a chain of none
            for r in [r_t + 1e-4, 1.5 * r_t] {
                let (cut, pattern) = self.run_out(r);
                assert!(cut.crossings.is_empty(), "{r}: {cut:?}");
                assert_eq!(pattern, Some(RunOut::Chain { ks: Vec::new() }), "{r}");
            }
        }
    }

    /// The cut's own closed form against values worked out apart from the kernel (the same
    /// formula at 50 digits, and a scan of the definition's section arc): just past `r_t` the
    /// end face has both feet of the seam's section behind it by far more than the tolerance
    /// and crosses it nowhere, yet the arc between the feet comes within 1.06e-6 of it (own
    /// part 1; 1.16e-6 on the drafted one), under the tolerance (2e-5 here; the pass has 4e-5
    /// on the bodies of the strip-step tests, with the same outcomes). Such a section is
    /// not clear and the pattern is none, so the end is not planned; 1e-4 past `r_t` the arc
    /// is 1.06e-4 off and the section is clear.
    #[test]
    fn a_section_whose_arc_comes_within_the_tolerance_of_the_end_face_is_not_clear() {
        let tol = 2.0e-5;
        for (step, r, clearance, clear) in [
            (&SQUARE, 0.939_828_097_923_006_6, 1.064_025_502e-6, false),
            (&SQUARE, 0.939_927_097_923_006_5, 1.064_025_502e-4, true),
            (&SQUARE, 1.0, 0.064_025_502_36, true),
            (&DRAFTED, 1.459_160_173_662, 1.159_782_492e-6, false),
            (&DRAFTED, 1.459_259_173_662, 1.159_782_784e-4, true),
            (&DRAFTED, 1.5, 0.047_366_487_37, true),
        ] {
            let (cut, pattern) = step.run_out(r);
            assert!(cut.crossings.is_empty(), "{r}: {cut:?}");
            assert!(
                cut.side_foot < -0.5 && cut.fixed_foot < -0.02,
                "{r}: {cut:?}"
            );
            assert!(
                (-cut.highest - clearance).abs() < 1e-9 * clearance.max(1e-3),
                "{r}: {cut:?}"
            );
            assert_eq!(cut.clear(tol), clear, "{r}: {cut:?}");
            let expected = clear.then(|| RunOut::Chain { ks: Vec::new() });
            assert_eq!(pattern, expected, "{r}");
        }
    }

    /// Where the extremum of the circle along the plane's normal is not in the arc, the
    /// largest distance is a foot's.
    #[test]
    fn the_largest_distance_of_an_arc_whose_extremum_is_outside_it_is_at_a_foot() {
        let centre = Point3::new(0.0, 0.0, 0.0);
        let section = Section {
            centre,
            feet: [Point3::new(0.0, 1.0, 0.0), Point3::new(1.0, 0.0, 0.0)],
            normal: Vec3::new(0.0, 0.0, 1.0),
            station: 0.0,
        };
        // the plane x = 3 with its normal along -x - y: the extremum is opposite the arc
        let normal = Vec3::new(-1.0, -1.0, 0.0).unitize().unwrap();
        let cut = seam_cut(&section, 1, Point3::new(-3.0, 0.0, 0.0), normal, 2.0e-5).unwrap();
        assert!((cut.side_foot - cut.fixed_foot).abs() < 1e-15);
        assert!((cut.highest - cut.side_foot).abs() < 1e-15, "{cut:?}");
        // along +x + y it is at the arc's middle, a radius from the centre
        let cut = seam_cut(&section, 1, Point3::new(3.0, 0.0, 0.0), -normal, 2.0e-5).unwrap();
        let middle = 1.0 - 3.0 * std::f64::consts::FRAC_1_SQRT_2;
        assert!((cut.highest - middle).abs() < 1e-15, "{cut:?}");
        assert!(cut.highest > cut.side_foot + 0.29 && cut.clear(2.0e-5));
    }

    /// A quintic Bezier curve from (0, 0, 0) to (1, 0, 0) with `y = t (t - 1/2)^2 (t - 1)^2`:
    /// it is on its chord at both ends and the middle, with the chord's direction at the
    /// middle and the end, which is all a line test of three samples looks at, and 0.0115 off
    /// the chord at `t = 0.2`. It is not proved a line; the same control points flattened
    /// onto the chord are.
    #[test]
    fn a_spline_that_bows_between_the_samples_of_a_line_test_is_not_proved_a_line() {
        use crate::nurbs::b_spline_curve::BSplineCurve;
        use crate::nurbs::math::{CPoint, NOW};
        let k = Kernel::default();
        let quintic = |bow: f64| {
            let pw: Vec<CPoint> = [0.0, 0.05, -0.05, 0.025, 0.0, 0.0]
                .iter()
                .zip([0.0, 0.2, 0.4, 0.6, 0.8, 1.0])
                .map(|(y, x)| CPoint::new(x, bow * y, 0.0, NOW))
                .collect();
            let u = [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0];
            Curve::from(BSplineCurve::from_data(3, 5, 11, 5, &pw, &u).unwrap())
        };
        let bowed = quintic(1.0);
        let off = bowed.evaluate_point(&k, 0.2).unwrap();
        assert!((off.x - 0.2).abs() < 1e-14 && (off.y - 0.2 * 0.09 * 0.64).abs() < 1e-14);
        // the sampled test takes it for a line
        assert!(bowed.is_line(&k, 3, CURVE_TOL).unwrap().is_some());
        assert_eq!(proven_line(&bowed).unwrap(), None);
        // within the tolerance of the chord, by its control points: a line
        for bow in [0.0, 1.0e-7] {
            let (point, vector) = proven_line(&quintic(bow)).unwrap().unwrap();
            assert_eq!(point, Point3::new(0.0, 0.0, 0.0));
            assert_eq!(vector, Vec3::new(1.0, 0.0, 0.0));
        }
        assert_eq!(proven_line(&quintic(1.0e-6)).unwrap(), None);
    }

    /// The roots on a face of a box: the rail on the top, with the ball against the wall
    /// `x = 10`, ends on the top's two edges square to the wall, a radius from it, each root
    /// dropped onto its edge by the edge's closest-point query. (That query polls no
    /// cancellation on a line; the stops it can return come from a proof-work allowance, which
    /// only the kernel crate can attach, so a stop is not injected here.)
    #[test]
    fn the_rail_on_a_box_s_top_ends_on_the_two_edges_square_to_the_wall() {
        use crate::primitive::api_primitives::create_box;
        let mut k = Kernel::default();
        let target = create_box(&mut k, Point3::ZERO, 10.0, 20.0, 30.0).unwrap();
        let k = k;
        let (tol, r) = (2.0e-5, 1.0);
        let middle = Point3::new(5.0, 10.0, 15.0);
        // the faces z = 30 (rolled on) and x = 10 (the other support), the ball inside
        let support = |k: &Kernel, at: Point3| {
            let face = target
                .faces()
                .ids()
                .find(|&f| {
                    face_quadric(k, &target, f, tol).unwrap().is_some_and(|q| {
                        q.dir.dot(at - q.point).abs() < 1e-9 && q.dir.dot(at - middle).abs() > 1.0
                    })
                })
                .unwrap();
            let quadric = face_quadric(k, &target, face, tol).unwrap().unwrap();
            Support {
                face,
                quadric,
                offset: r * quadric.dir.dot(middle - quadric.point).signum(),
            }
        };
        let top = support(&k, Point3::new(5.0, 10.0, 30.0));
        let wall = support(&k, Point3::new(10.0, 10.0, 15.0));
        let (top_offset, wall_offset) = (
            top.offset_quadric(tol).unwrap(),
            wall.offset_quadric(tol).unwrap(),
        );
        let start = match spine_locus(&top_offset, &wall_offset, middle).unwrap() {
            Locus::Line { origin, .. } => origin,
            Locus::Trig { .. } => panic!("two planes"),
        };
        assert!(start.distance(Point3::new(9.0, 10.0, 29.0)) < 1e-12);
        let spine =
            spine_through(&top_offset, &wall_offset, start, Vec3::new(0.0, 1.0, 0.0)).unwrap();
        let search = |k: &Kernel| {
            let mut lazy = LazyBrep::from(&target);
            Reader {
                k,
                lazy: &mut lazy,
                tol,
                tangency: 0.01,
            }
            .candidates(0, &top, wall.face, &wall_offset, &spine, start)
        };
        // the rail on the top ends on its edges y = 0 and y = 20, a radius from the wall
        let all = search(&k).unwrap().unwrap();
        let mut feet: Vec<f64> = all.iter().map(|c| c.centre.y).collect();
        feet.sort_by(f64::total_cmp);
        assert_eq!(feet, [0.0, 20.0]);
        assert!(all
            .iter()
            .all(|c| c.clean && (c.centre.x - 9.0).abs() < 1e-12));
        for c in &all {
            let on_edge = edge::curve(&target, c.edge)
                .unwrap()
                .unwrap()
                .evaluate_point(&k, c.edge_param)
                .unwrap();
            assert!(on_edge.distance(Point3::new(9.0, c.centre.y, 30.0)) < 1e-12);
            assert!((c.advance - (c.centre.y - 10.0)).abs() < 1e-12, "{c:?}");
        }
    }

    /// The root isolation polls the kernel's cancellation: cancelled from its `n`-th poll on,
    /// it stops with the cancellation for every `n` up to the polls a whole search makes, and
    /// never returns fewer roots.
    #[test]
    fn the_root_isolation_stops_on_a_cancellation() {
        use crate::error::SolidError;
        use crate::kernel::CancelToken;
        let mut k = Kernel::default();
        // 0.1 + cos t + 0.5 sin t + 0.3 cos 2t + 0.2 sin 2t
        let h = [0.1, 1.0, 0.5, 0.3, 0.2];
        let roots = trig_roots(&k, h).unwrap().unwrap();
        assert_eq!(roots.len(), 2, "{roots:?}");
        for &t in &roots {
            assert!(trig_eval(h, t).0.abs() < 1e-14, "{t}");
        }
        let (mut stopped, mut finished) = (0, false);
        for n in 1..100_000_u64 {
            k.cancel = Some(CancelToken::after_polls(n));
            match trig_roots(&k, h) {
                Err(e) => {
                    assert!(matches!(e, SolidError::Cancelled { .. }), "{n}: {e:?}");
                    stopped += 1;
                }
                Ok(found) => {
                    // every poll of the search came before the token's `n`-th
                    assert_eq!(found.as_deref(), Some(roots.as_slice()), "{n}");
                    finished = true;
                    break;
                }
            }
        }
        // a search of this polynomial looks at tens of intervals and bisects twice
        assert!(finished && stopped > 100, "{stopped} searches stopped");
    }

    /// The end face square to the strip: `r_e = 1 / (5/13 + sqrt 2)`, `r1 = 1 / (5/13 + 1 /
    /// sqrt 2)`, and `r_t` from the definition worked out apart from the kernel.
    #[test]
    fn the_run_out_pattern_changes_at_the_three_thresholds_of_a_square_end() {
        let root2 = std::f64::consts::SQRT_2;
        let r_e = 1.0 / (5.0 / 13.0 + root2);
        let r1 = 1.0 / (5.0 / 13.0 + 0.5 * root2);
        assert!((r_e - 0.555_917_226_968_220_7).abs() < 1e-15);
        assert!((r1 - 0.915_983_966_731_538_4).abs() < 1e-15);
        SQUARE.assert_thresholds(r_e, r1, 0.939_827_097_923_006_6);
    }

    /// The drafted end face: 55/74, 10/7 and 1.459159173662.
    #[test]
    fn the_run_out_pattern_changes_at_the_three_thresholds_of_a_drafted_end() {
        DRAFTED.assert_thresholds(55.0 / 74.0, 10.0 / 7.0, 1.459_159_173_662);
    }

    /// The radii the body tests build or leave: 0.7 crosses the seam once and 0.93 twice
    /// (neither is kept yet), 1.0 and 2.0 are clear.
    #[test]
    fn the_run_out_patterns_of_the_radii_tested_on_bodies() {
        assert!(matches!(SQUARE.run_out(0.7).1, Some(RunOut::Chain { ks }) if ks.len() == 1));
        assert!(matches!(SQUARE.run_out(0.93).1, Some(RunOut::Twice { .. })));
        for r in [1.0, 2.0] {
            assert_eq!(SQUARE.run_out(r).1, Some(RunOut::Chain { ks: Vec::new() }));
        }
        assert!(matches!(
            DRAFTED.run_out(1.45).1,
            Some(RunOut::Twice { .. })
        ));
        for r in [1.5, 2.5] {
            assert_eq!(DRAFTED.run_out(r).1, Some(RunOut::Chain { ks: Vec::new() }));
        }
    }
}
