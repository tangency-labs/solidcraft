//! Not upstream: whether two bodies meet (share material or touch within a tolerance),
//! decided only where it is proved: [`meets`] and its distance, [`boundary_distance`].
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`meets`], [`boundary_distance`], [`Prepared`] | none (`SmApiBrepRelationship`, ported as [`crate::query::api_queries::brep_relationship`], is a Newton solve: its gap is a point pair, never a lower bound, and its containment counts samples) |
//!
//! **The bracket.** The distance between the two bodies' boundaries is enclosed in `[lower,
//! upper]`:
//!
//! - `lower`: the least, over pairs of pieces of the two bodies' faces, of the distance
//!   between their hulls' boxes. The pieces are those of
//!   [`crate::query::distance_bound`] (each face's NURBS form over its UV box, its Bézier
//!   patches about one common point, every coefficient's error carried and each box widened
//!   by it), so no point of either boundary is nearer the other than `lower`. Pairs wait on a
//!   heap, nearest first; the nearest is split (its larger piece, in four), so `lower`
//!   rises. A piece whose UV rectangle is proved off its face (no trim curve's box meets it,
//!   and its centre classifies outside the face) is dropped: a face's hole is no material.
//! - `upper` and its witness: a pair of points, one on each body, each on its face's surface
//!   at parameters the face classifies decisively inside (`face_classify_uv`, the face
//!   itself: neither on its boundary nor undecided), their distance rounded up. The
//!   candidates are the centres of the pairs taken from the heap, each moved to the other
//!   surface's closest point and back ([`crate::query::api_queries::surface_closest_point`],
//!   a few times), so two surfaces that cross reach a distance of their rounding.
//!
//! **Meets.** At a tolerance `tol`: `Yes` when `upper <= tol` (with the witness); when
//! `lower > tol`, the boundaries do not touch, and the bodies meet only if one encloses the
//! other: a point of each boundary is classified in the other body, `Yes` when one is
//! inside its material, `No` when both are outside. A classification on the other's boundary
//! or not decided is no answer, and neither is a bracket that still straddles `tol` when
//! the pairs reach [`MAX_CONTACT_PAIRS`]: [`Verdict::Undecided`], with the bracket, which
//! names the size that would decide. A distance within rounding of `tol` never decides, so
//! the limit is what ends the search there.
//!
//! Deviations: none (no upstream counterpart). No recursion: the pairs wait on a heap.

use crate::blend::fillet_section::interval::Ivl;
use crate::math::det;
use std::cmp::Ordering;
use std::collections::{BTreeMap, BinaryHeap};

use crate::curve::curve::CurveKind;
use crate::error::query::QueryFailure;
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::certified::{gamma, Verdict};
use crate::geom::extent1d::Extent1d;
use crate::geom::tol::{brep_zone_tol_3d, SmallTopoType};
use crate::geom::vector2d::Point2;
use crate::intersect::point_class::PointClassType;
use crate::kernel::Kernel;
use crate::mass::integrator::properties::{no_unsure_region, region_material};
use crate::math::{Point3, Vec3};
use crate::query::api_queries::{
    edge_closest_point, face_bounding_box, face_classify_uv, surface_closest_point,
};
use crate::query::brep::{BrepClassifier, BrepQuery};
use crate::query::distance_bound::{pieces_about, surface_solve_distance_lower_bound, Piece};
use crate::query::planar_disjoint::planar_interiors_disjoint;
use crate::surface::implicit::AnalyticSupport;
use crate::surface::procedural_blend::NetScope;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::brep::p2::{is_manifold_solid, ArenaNotifyState};
use crate::topology::brep::p3::brep_copy;
use crate::topology::brep::p5::transform_with_notifications;
use crate::topology::face::p2::faceuses;
use crate::topology::{edge, edgeuse::p1 as eu1, loopuse, Brep, FaceId, ShellId};
use crate::{EntityRef, Result, SolidError};

const OP: &str = "query::contact::meets";

/// The most piece pairs made for a distance-reporting answer.
pub const MAX_PAIRS: usize = 1 << 16;

/// The most piece pairs made for one contact answer: more than a distance gets, as faces
/// close beside each other need finer pieces before the clearance is decided.
pub const MAX_CONTACT_PAIRS: usize = 1 << 18;

/// The times a witness is moved to the other surface's closest point and back.
const PROJECTIONS: usize = 6;

/// How two bodies stand: the verdict at the tolerance asked, and the boundary distance's
/// bracket.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Contact {
    /// `Yes` (they share material or their boundaries come within the tolerance), `No`, or
    /// `Undecided` (the bracket straddles the tolerance at the work's limit, or a
    /// classification was not decided).
    pub verdict: Verdict,
    /// A certified lower bound of the distance between the boundaries.
    pub lower: f64,
    /// An upper bound (the witness's distance, rounded up); infinite without a witness.
    pub upper: f64,
    /// Two points, one on each boundary, `upper` apart.
    pub witness: Option<[Point3; 2]>,
}

/// A face's pieces and what decides whether a piece is on it.
struct FacePieces {
    face: FaceId,
    surface: Surface,
    /// Its form's certified distance from its definition, lost from every bound.
    slack: f64,
    pieces: Vec<Piece>,
    /// The parts of its own UV trim curves; `None` when a trim curve or its box is missing
    /// (then no piece is dropped).
    trims: Option<Vec<TrimPart>>,
    planar_box: Option<([f64; 3], [f64; 3])>,
}

/// A body made ready for contact tests: its faces' pieces about a common point.
pub struct Prepared {
    origin: Point3,
    faces: Vec<FacePieces>,
}

/// A pair of pieces, one of each body, with its lower bound.
struct Pair {
    lower: f64,
    pub a: (usize, Piece),
    b: (usize, Piece),
}

impl PartialEq for Pair {
    fn eq(&self, o: &Self) -> bool {
        self.lower.total_cmp(&o.lower) == Ordering::Equal
    }
}
impl Eq for Pair {}
impl PartialOrd for Pair {
    fn partial_cmp(&self, o: &Self) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}
impl Ord for Pair {
    // the heap pops the smallest bound first
    fn cmp(&self, o: &Self) -> Ordering {
        o.lower.total_cmp(&self.lower)
    }
}

/// The box of body `b`'s faces, `(lo, hi)`.
fn body_box(k: &Kernel, b: &Brep) -> Result<(Point3, Point3)> {
    let mut lo = Point3::new(f64::INFINITY, f64::INFINITY, f64::INFINITY);
    let mut hi = Point3::new(f64::NEG_INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY);
    for &f in b.face_list() {
        let e = face_bounding_box(k, b, f, false)?;
        let (l, h) = (e.min(), e.max());
        lo = Point3::new(lo.x.min(l.x), lo.y.min(l.y), lo.z.min(l.z));
        hi = Point3::new(hi.x.max(h.x), hi.y.max(h.y), hi.z.max(h.z));
    }
    if !(lo.x <= hi.x && lo.y <= hi.y && lo.z <= hi.z) {
        return Err(SolidError::invalid_input(OP, "a body without faces"));
    }
    Ok((lo, hi))
}

/// The common point two bodies' pieces are made about: the centre of their boxes.
fn common_origin(k: &Kernel, a: &Brep, b: &Brep) -> Result<Point3> {
    let ((al, ah), (bl, bh)) = (body_box(k, a)?, body_box(k, b)?);
    let mid = |x: f64, y: f64, z: f64, w: f64| 0.5 * (x.min(z) + y.max(w));
    Ok(Point3::new(
        mid(al.x, ah.x, bl.x, bh.x),
        mid(al.y, ah.y, bl.y, bh.y),
        mid(al.z, ah.z, bl.z, bh.z),
    ))
}

/// The parts each Bézier segment of a trim curve is cut into for its boxes: a rectangle
/// that no part's box meets is proved clear of the curve.
const TRIM_PARTS: usize = 16;

/// A part of a UV trim curve: the box `[u0, u1, v0, v1]` it lies in, the points whose hull,
/// each coordinate widened by `widen`, holds it too.
#[derive(Debug, Clone)]
struct TrimPart {
    bounds: [f64; 4],
    pts: Vec<[f64; 2]>,
    widen: f64,
}

impl TrimPart {
    /// Whether the part may meet the rectangle `[u0, u1, v0, v1]`: its box meets it, and no
    /// line through two consecutive points of its hull (the last back to the first)
    /// separates the hull from it. The box of an arc's part stands off the arc by about the
    /// part's length where the arc runs diagonally; its hull only by the part's sagitta.
    fn may_meet(&self, [u0, u1, v0, v1]: [f64; 4]) -> bool {
        let [a0, a1, b0, b1] = self.bounds;
        if a1 < u0 || a0 > u1 || b1 < v0 || b0 > v1 {
            return false;
        }
        let corners = [[u0, v0], [u1, v0], [u1, v1], [u0, v1]];
        // each control point with the next, the last with the first
        let next = self.pts.iter().skip(1).chain(self.pts.first());
        for (p, q) in self.pts.iter().zip(next) {
            let d = [-(q[1] - p[1]), q[0] - p[0]];
            if !(d[0].is_finite() && d[1].is_finite()) || (d[0] == 0.0 && d[1] == 0.0) {
                continue;
            }
            let along = |x: &[f64; 2]| d[0] * x[0] + d[1] * x[1];
            let size = |x: &[f64; 2]| d[0].abs() * x[0].abs() + d[1].abs() * x[1].abs();
            let range = |xs: &[[f64; 2]]| {
                xs.iter().fold(
                    (f64::INFINITY, f64::NEG_INFINITY, 0.0_f64),
                    |(l, h, s), x| (l.min(along(x)), h.max(along(x)), s.max(size(x))),
                )
            };
            let (hl, hh, hs) = range(&self.pts);
            let (rl, rh, rs) = range(&corners);
            // the hull's widening along d, and the products' rounding
            let slack = self.widen * (d[0].abs() + d[1].abs()) + gamma(3) * (hs + rs);
            if rl > hh + slack || rh < hl - slack {
                return false;
            }
        }
        true
    }
}

/// The boxes, `[u0, u1, v0, v1]`, of a UV trim curve's NURBS form: each Bézier segment cut in
/// [`TRIM_PARTS`] by de Casteljau on its homogeneous points, each part in the box of its
/// Euclidean points (its hull: positive weights), widened by the subdivision's rounding;
/// `None` for a form whose weights are not positive.
fn nurb_parts(c: &crate::nurbs::crv_basic::Curve) -> Result<Option<Vec<TrimPart>>> {
    use crate::nurbs::math::NOW;
    let mut out = Vec::new();
    for seg in c.decompose_bez()? {
        let pts: Vec<[f64; 3]> = seg
            .cpts()
            .iter()
            .map(|q| {
                let w = if q.w == NOW { 1.0 } else { q.w };
                [q.x, q.y, w]
            })
            .collect();
        if pts
            .iter()
            .any(|q| !(q[2] > 0.0 && q.iter().all(|v| v.is_finite())))
        {
            return Ok(None);
        }
        let size = pts.iter().flatten().fold(0.0_f64, |m, v| m.max(v.abs()));
        let wmin = pts.iter().fold(f64::INFINITY, |m, q| m.min(q[2]));
        // the right part from t: de Casteljau at t on the homogeneous points
        let cut = |p: &[[f64; 3]], t: f64| -> (Vec<[f64; 3]>, Vec<[f64; 3]>) {
            let mut level = p.to_vec();
            let (mut left, mut right) = (Vec::new(), Vec::new());
            while let (Some(&f), Some(&l)) = (level.first(), level.last()) {
                left.push(f);
                right.push(l);
                level = level
                    .windows(2)
                    .filter_map(|w| match w {
                        [a, b] => Some([
                            (1.0 - t) * a[0] + t * b[0],
                            (1.0 - t) * a[1] + t * b[1],
                            (1.0 - t) * a[2] + t * b[2],
                        ]),
                        _ => None,
                    })
                    .collect();
            }
            right.reverse();
            (left, right)
        };
        let degree = pts.len().saturating_sub(1);
        // TRIM_PARTS levels of convex combinations at most: their rounding, of the size
        let err = gamma(3 * degree * TRIM_PARTS + 3) * size;
        let mut rest = pts;
        for i in 0..TRIM_PARTS {
            let t = 1.0 / (TRIM_PARTS - i) as f64;
            let (part, next) = if i + 1 == TRIM_PARTS {
                (rest.clone(), Vec::new())
            } else {
                cut(&rest, t)
            };
            rest = next;
            let pts: Vec<[f64; 2]> = part.iter().map(|q| [q[0] / q[2], q[1] / q[2]]).collect();
            let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
            for q in &pts {
                for (k, &v) in q.iter().enumerate() {
                    if let (Some(l), Some(h)) = (lo.get_mut(k), hi.get_mut(k)) {
                        *l = l.min(v);
                        *h = h.max(v);
                    }
                }
            }
            // a quotient of coefficients within err: within err (1 + |x|) / (w - err)
            let widen = err * (1.0 + size / wmin) / (wmin - err).max(f64::MIN_POSITIVE)
                + gamma(2) * size / wmin;
            out.push(TrimPart {
                bounds: [lo[0] - widen, hi[0] + widen, lo[1] - widen, hi[1] + widen],
                pts,
                widen,
            });
        }
    }
    Ok(Some(out))
}

/// The boxes of face `f`'s own UV trim curves (each its NURBS form's parts,
/// [`nurb_parts`], or the curve's whole box where it has none); `None` where a trim curve or
/// its box is missing.
pub(crate) fn trim_boxes(k: &Kernel, b: &Brep, f: FaceId) -> Result<Option<Vec<[f64; 4]>>> {
    Ok(trim_parts(k, b, f)?.map(|parts| parts.into_iter().map(|p| p.bounds).collect()))
}

/// The parts of face `f`'s own UV trim curves, as [`trim_boxes`] boxes them.
fn trim_parts(k: &Kernel, b: &Brep, f: FaceId) -> Result<Option<Vec<TrimPart>>> {
    let Some(fu) = b.face(f)?.faceuse else {
        return Ok(None);
    };
    let mut out = Vec::new();
    for lu in eu1::faceuse_loopuses(b, fu, false, None)? {
        for eu in loopuse::edgeuses(b, lu, None, None)? {
            // its own, or its mate's on the face's other side (the same face's parameters)
            let Some(c) = eu1::uv_trim_curve(b, eu)?.0 else {
                return Ok(None);
            };
            let nurb = match c.kind() {
                CurveKind::BSpline(x) => x.gw_nurb(),
                CurveKind::Ellipse(x) => x.base().gw_nurb(),
                CurveKind::Hyperbola(x) => x.base().gw_nurb(),
                CurveKind::Parabola(x) => x.base().gw_nurb(),
                CurveKind::Line(x) => x.base().gw_nurb(),
                _ => None,
            };
            if let Some(n) = nurb {
                if let Some(parts) = nurb_parts(n)? {
                    out.extend(parts);
                    continue;
                }
            }
            let interval: Extent1d = c.natural_interval();
            let boxes = c.calculate_bounding_box(
                k,
                &interval,
                crate::nurbs::b_spline_curve::BoundingBoxRequest {
                    normal: true,
                    ..Default::default()
                },
                true,
            )?;
            let Some(e) = boxes.normal else {
                return Ok(None);
            };
            let (l, h) = (e.min(), e.max());
            // the box's own rounding, a few ulps of its size
            let r = 16.0 * f64::EPSILON * (l.x.abs() + h.x.abs() + l.y.abs() + h.y.abs());
            let bounds = [l.x - r, h.x + r, l.y - r, h.y + r];
            let [u0, u1, v0, v1] = bounds;
            out.push(TrimPart {
                bounds,
                pts: vec![[u0, v0], [u1, v0], [u1, v1], [u0, v1]],
                widen: 0.0,
            });
        }
    }
    Ok(Some(out))
}

/// A linear coordinate on a bounded planar face attains its extrema on the trim
/// boundary. Map each trim's certified hull points through the affine plane before
/// boxing them: boxing in UV first would lose the correlation along diagonal trims.
fn planar_trim_box(
    b: &Brep,
    f: FaceId,
    surface: &Surface,
    origin: Point3,
) -> Result<Option<([f64; 3], [f64; 3])>> {
    let SurfaceKind::Plane(plane) = surface.kind() else {
        return Ok(None);
    };
    let Some(fu) = b.face(f)?.faceuse else {
        return Ok(None);
    };
    let at = plane.position();
    let scale = plane.uv_scale();
    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    let mut any = false;
    for lu in eu1::faceuse_loopuses(b, fu, false, None)? {
        for eu in loopuse::edgeuses(b, lu, None, None)? {
            let Some(c) = eu1::uv_trim_curve(b, eu)?.0 else {
                return Ok(None);
            };
            // UV NURBS carry the 2D NOZ sentinel, so the 3D hull helper cannot
            // read them. Their positive-weight Euclidean control points still
            // enclose the curve; divide each coordinate outward before mapping.
            let points = if let Some(net) = c.b_spline_base().and_then(|base| base.gw_nurb()) {
                let mut points = Vec::new();
                for q in net.cpts() {
                    let w = if q.w == crate::nurbs::math::NOW {
                        1.0
                    } else {
                        q.w
                    };
                    if !(w.is_finite() && w > 0.0 && q.x.is_finite() && q.y.is_finite()) {
                        return Ok(None);
                    }
                    points.push((
                        Ivl::from(q.x).div_ulp(Ivl::from(w)),
                        Ivl::from(q.y).div_ulp(Ivl::from(w)),
                    ));
                }
                points
            } else if let Some(points) = c.piece_hull_points(&c.natural_interval()) {
                let mut hull = Vec::new();
                for (p, error) in points {
                    if !(error.is_finite() && error >= 0.0) {
                        return Ok(None);
                    }
                    let e = Ivl {
                        lo: -error,
                        hi: error,
                    };
                    hull.push((Ivl::from(p.x).add_ulp(e), Ivl::from(p.y).add_ulp(e)));
                }
                hull
            } else {
                return Ok(None);
            };
            if points.is_empty() {
                return Ok(None);
            }
            for (u, v) in points {
                let u = u.mul_ulp(Ivl::from(scale.x));
                let v = v.mul_ulp(Ivl::from(scale.y));
                for (((((l, h), o), p), x), y) in lo
                    .iter_mut()
                    .zip(&mut hi)
                    .zip(at.origin().to_array())
                    .zip(origin.to_array())
                    .zip(at.x_axis().to_array())
                    .zip(at.y_axis().to_array())
                {
                    let q = Ivl::from(o)
                        .sub_ulp(Ivl::from(p))
                        .add_ulp(u.mul_ulp(Ivl::from(x)))
                        .add_ulp(v.mul_ulp(Ivl::from(y)));
                    if !q.is_finite() {
                        return Ok(None);
                    }
                    *l = l.min(q.lo);
                    *h = h.max(q.hi);
                }
                any = true;
            }
        }
    }
    Ok(any.then_some((lo, hi)))
}

impl Prepared {
    /// Body `b`'s faces' pieces about `origin`.
    ///
    /// # Errors
    ///
    /// `InvalidInput` for a body without faces or a face without a surface; those of the
    /// pieces ([`crate::query::distance_bound`]) and the trim curves' boxes.
    pub fn new(k: &Kernel, b: &Brep, origin: Point3) -> Result<Self> {
        let mut faces = Vec::new();
        for &f in b.face_list() {
            let face = b.face(f)?;
            let surface = face
                .surface
                .as_ref()
                .ok_or_else(|| SolidError::invalid_input(OP, "a face without a surface"))?
                .clone();
            let (pieces, slack) = pieces_about(k, &surface, Some(&face.uv_domain), origin)?;
            let trims = trim_parts(k, b, f)?;
            let planar_box = planar_trim_box(b, f, &surface, origin)?;
            faces.push(FacePieces {
                planar_box,
                face: f,
                surface,
                slack,
                pieces,
                trims,
            });
        }
        if faces.is_empty() {
            return Err(SolidError::invalid_input(OP, "a body without faces"));
        }
        Ok(Self { origin, faces })
    }

    /// Body `b`'s faces' pieces about the centre of its own box: the preparation of one
    /// body for tests against several ([`meets_prepared`]).
    ///
    /// # Errors
    ///
    /// Those of [`Prepared::new`] and of the faces' boxes.
    pub fn about(k: &Kernel, b: &Brep) -> Result<Self> {
        Self::new(k, b, common_origin(k, b, b)?)
    }
}

/// The certified lower bound of the distance between two pieces about the same point: the
/// larger of the distance of their widened boxes and, along a unit direction `axis` (the
/// witness's, when there is one), the gap between their hulls' extents
/// ([`Piece::extent_along`]), each rounded down. The axis steers which bound is tight, never
/// whether either holds: any direction separates the hulls by at most their distance.
fn pair_lower(
    a: &Piece,
    b: &Piece,
    axis: Option<[f64; 3]>,
    fa: &FacePieces,
    fb: &FacePieces,
) -> Result<f64> {
    let by_box = box_lower(a, b)?.max(match (fa.planar_box, fb.planar_box) {
        (Some(a), Some(b)) => boxes_lower(a, b),
        _ => 0.0,
    });
    // Along each piece's normal too: where two curved faces run beside each other (a pin in
    // its bore), the hulls' extents along it close in on the gap quadratically as the pieces
    // shrink, where the boxes, tilted against the surfaces, close in only linearly. Any
    // direction bounds the distance, so the normals need not be exact.
    let by_normals = gap_along(a, b, chord_normal(a))?.max(gap_along(a, b, chord_normal(b))?);
    let by_axis = match axis {
        Some(u) => gap_along(a, b, u)?,
        None => 0.0,
    };
    Ok(by_box.max(by_normals).max(by_axis))
}

/// A direction near a piece's normal at its centre: the cross product of its chords across
/// the middle each way; zero or not finite where the piece degenerates.
fn chord_normal(p: &Piece) -> [f64; 3] {
    let [x, y, z, w] = &p.h;
    let at = |u: f64, v: f64| {
        let wc = w.eval(u, v);
        [x.eval(u, v) / wc, y.eval(u, v) / wc, z.eval(u, v) / wc]
    };
    let (u0, u1, v0, v1) = (at(0.0, 0.5), at(1.0, 0.5), at(0.5, 0.0), at(0.5, 1.0));
    let du = [u1[0] - u0[0], u1[1] - u0[1], u1[2] - u0[2]];
    let dv = [v1[0] - v0[0], v1[1] - v0[1], v1[2] - v0[2]];
    [
        du[1] * dv[2] - du[2] * dv[1],
        du[2] * dv[0] - du[0] * dv[2],
        du[0] * dv[1] - du[1] * dv[0],
    ]
}

/// The gap between two pieces' hulls along the direction `u` (any length), rounded down:
/// a lower bound of their distance; 0 for a direction not finite and nonzero.
fn gap_along(a: &Piece, b: &Piece, u: [f64; 3]) -> Result<f64> {
    let len = (u[0] * u[0] + u[1] * u[1] + u[2] * u[2]).sqrt() * (1.0 + gamma(4));
    if !(len > 0.0 && len.is_finite()) {
        return Ok(0.0);
    }
    let ((a0, a1), (b0, b1)) = (a.extent_along(u)?, b.extent_along(u)?);
    let gap = (b0 - a1).max(a0 - b1).max(0.0);
    // (the difference rounded down by gamma_1 of its terms, then over the length)
    let gap = (gap - gamma(1) * (a0.abs() + a1.abs() + b0.abs() + b1.abs())).max(0.0);
    Ok(gap / len * (1.0 - gamma(2)))
}

/// The distance of two pieces' widened boxes, rounded down.
fn box_lower(a: &Piece, b: &Piece) -> Result<f64> {
    let ((al, ah), (bl, bh)) = (a.widened_box()?, b.widened_box()?);
    Ok(boxes_lower((al, ah), (bl, bh)))
}

fn boxes_lower((al, ah): ([f64; 3], [f64; 3]), (bl, bh): ([f64; 3], [f64; 3])) -> f64 {
    let mut sum = 0.0_f64;
    for (((&x0, &x1), &y0), &y1) in al.iter().zip(&ah).zip(&bl).zip(&bh) {
        let gap = (y0 - x1).max(x0 - y1).max(0.0);
        // (the difference rounded up by at most gamma_1 of its terms)
        let gap = (gap - gamma(1) * (x0.abs() + x1.abs() + y0.abs() + y1.abs())).max(0.0);
        sum += gap * gap;
    }
    sum.sqrt() * (1.0 - gamma(5))
}

/// Where a piece stands against its face: `Some(true)` proved on it and decisively inside
/// at its centre, `Some(false)` proved off it (no trim curve's box meets its rectangle and
/// its centre is outside), `None` not decided.
fn piece_on_face(k: &Kernel, b: &mut Brep, fp: &FacePieces, p: &Piece) -> Result<Option<bool>> {
    let [u0, u1, v0, v1] = p.uv;
    let crosses = match &fp.trims {
        None => true,
        Some(parts) => parts.iter().any(|t| t.may_meet([u0, u1, v0, v1])),
    };
    let centre = Point2::new(0.5 * (u0 + u1), 0.5 * (v0 + v1));
    let class = match face_classify_uv(k, b, fp.face, centre) {
        Ok(c) => c,
        // a classification that fails decides nothing
        Err(e) if e.is_cancelled() => return Err(e),
        Err(_) => return Ok(None),
    };
    Ok(match class {
        PointClassType::Unknown if !crosses => Some(false),
        PointClassType::Face => Some(true),
        _ => None,
    })
}

/// A point of body `b` for face `fp` at `uv`: the surface's point when the face classifies
/// `uv` decisively inside it; when it classifies it on the face's boundary (within its
/// tolerance, either side), the nearest point of the face's edges to the surface's point,
/// which is on the body whichever side `uv` was; `None` outside or not decided.
fn on_face(
    k: &Kernel,
    b: &mut Brep,
    fp: &FacePieces,
    uv: Point2,
    allow_edges: bool,
) -> Result<Option<Point3>> {
    match face_classify_uv(k, b, fp.face, uv) {
        Ok(PointClassType::Face) => Ok(Some(fp.surface.evaluate_point(k, uv)?)),
        Ok(PointClassType::Edge | PointClassType::Vertex) if allow_edges => {
            let x = fp.surface.evaluate_point(k, uv)?;
            nearest_edge_point(k, b, fp.face, x)
        }
        Err(e) if e.is_cancelled() => Err(e),
        _ => Ok(None),
    }
}

/// The nearest point to `x` of face `f`'s edges (each solved on its edge, so on the body);
/// `None` when no edge's solve succeeds.
fn nearest_edge_point(k: &Kernel, b: &Brep, f: FaceId, x: Point3) -> Result<Option<Point3>> {
    let Some(fu) = b.face(f)?.faceuse else {
        return Ok(None);
    };
    let mut best: Option<(f64, Point3)> = None;
    for lu in eu1::faceuse_loopuses(b, fu, false, None)? {
        for eu in loopuse::edgeuses(b, lu, None, None)? {
            let Some(e) = b.edgeuse(eu)?.edge else {
                continue;
            };
            let Ok(c) = edge_closest_point(k, b, e, x) else {
                continue;
            };
            let d = c.closest.point.distance(x);
            if best.is_none_or(|(m, _)| d < m) {
                best = Some((d, c.closest.point));
            }
        }
    }
    Ok(best.map(|(_, p)| p))
}

/// The distance of two points rounded up: `|p - q|` within `gamma_5` of the terms' size.
fn distance_up(p: Point3, q: Point3) -> f64 {
    let size = p.x.abs() + p.y.abs() + p.z.abs() + q.x.abs() + q.y.abs() + q.z.abs();
    p.distance(q) * (1.0 + gamma(5)) + gamma(5) * size
}

/// The closest point of `fp`'s surface to `x`, kept when its face classifies it decisively
/// inside; `None` for a solve that fails or a point off the face.
fn closest_on(
    k: &Kernel,
    b: &mut Brep,
    fp: &FacePieces,
    x: Point3,
    allow_edges: bool,
) -> Result<Option<(Point3, Point2)>> {
    let c = match surface_closest_point(k, &fp.surface, x) {
        Ok(c) => c,
        Err(e) if e.is_cancelled() => return Err(e),
        Err(_) => return Ok(None),
    };
    let Some(&uv) = c.uvs.first() else {
        return Ok(None);
    };
    Ok(on_face(k, b, fp, uv, allow_edges)?.map(|p| (p, uv)))
}

/// The bracket between `a` and `b` (as [`Prepared`]), refined until `stop` says done or the
/// pairs reach `limit`: `stop(lower, upper)`. Cancellation is checked on every iteration.
fn bracket(
    k: &Kernel,
    a: &mut Brep,
    pa: &Prepared,
    b: &mut Brep,
    pb: &Prepared,
    seed: f64,
    limit: usize,
    stop: &dyn Fn(f64, f64) -> bool,
) -> Result<(f64, f64, Option<[Point3; 2]>, bool)> {
    let mut heap = BinaryHeap::new();
    let mut made = 0_usize;
    for (ia, fa) in pa.faces.iter().enumerate() {
        k.check_cancelled(OP)?;
        for (ib, fb) in pb.faces.iter().enumerate() {
            for x in &fa.pieces {
                for y in &fb.pieces {
                    if made >= limit {
                        return Ok((0.0, f64::INFINITY, None, false));
                    }
                    if made.trailing_zeros() >= 8 {
                        k.check_cancelled(OP)?;
                    }
                    let lower = (pair_lower(x, y, None, fa, fb)? - fa.slack - fb.slack).max(0.0);
                    heap.push(Pair {
                        lower,
                        a: (ia, x.clone()),
                        b: (ib, y.clone()),
                    });
                    made += 1;
                }
            }
        }
    }
    let (mut upper, mut witness) = (f64::INFINITY, None);
    // witnesses first from every face pair whose bound is within `seed`, nearest first (the
    // pairs tie closely where two bodies lie along each other; each is visited once here)
    let mut first: Vec<&Pair> = heap.iter().filter(|p| p.lower <= seed).collect();
    first.sort_by(|x, y| x.lower.total_cmp(&y.lower));
    for pair in first {
        k.check_cancelled(OP)?;
        let (Some(fa), Some(fb)) = (pa.faces.get(pair.a.0), pb.faces.get(pair.b.0)) else {
            return Err(SolidError::query(OP, QueryFailure::Defect { why: "a pair's face indices are those of the prepared faces it was made from, enumerated, so each is among them" }));
        };
        if pair.lower < upper {
            witness_from(
                k,
                (&mut *a, fa, &pair.a.1),
                (&mut *b, fb, &pair.b.1),
                &mut upper,
                &mut witness,
            )?;
        }
        if stop(0.0, upper) {
            break;
        }
    }
    loop {
        k.check_cancelled(OP)?;
        let Some(mut pair) = heap.pop() else {
            // every piece proved off its face: no boundary is there to bound
            return Ok((f64::INFINITY, upper, witness, true));
        };
        // A witness found after this pair was queued can separate its hulls without
        // subdividing them. Requeue the tightened bound so the heap still exposes the
        // global minimum; never use one pair's bound as the whole boundary's bound.
        let (Some(fa), Some(fb)) = (pa.faces.get(pair.a.0), pb.faces.get(pair.b.0)) else {
            return Err(SolidError::invalid_input(
                OP,
                "a contact pair without its prepared faces",
            ));
        };
        let axis = witness.map(|[p, q]: [Point3; 2]| [q.x - p.x, q.y - p.y, q.z - p.z]);
        let tightened =
            (pair_lower(&pair.a.1, &pair.b.1, axis, fa, fb)? - fa.slack - fb.slack).max(pair.lower);
        if tightened > pair.lower {
            pair.lower = tightened;
            heap.push(pair);
            continue;
        }
        let lower = pair.lower.min(upper);
        if stop(lower, upper) {
            return Ok((lower, upper, witness, true));
        }
        if made >= limit {
            return Ok((lower, upper, witness, false));
        }
        let (ia, x) = &pair.a;
        let (ib, y) = &pair.b;
        let (Some(fa), Some(fb)) = (pa.faces.get(*ia), pb.faces.get(*ib)) else {
            return Err(SolidError::query(OP, QueryFailure::Defect { why: "a pair's face indices are those of the prepared faces it was made from, enumerated, so each is among them" }));
        };
        // a witness from the pair's centres (none can be nearer than the pair's bound, so a
        // pair past the witness so far is skipped)
        if pair.lower < upper {
            witness_from(
                k,
                (&mut *a, fa, x),
                (&mut *b, fb, y),
                &mut upper,
                &mut witness,
            )?;
        }
        // split the larger piece
        let size = |p: &Piece| -> Result<f64> {
            let (l, h) = p.widened_box()?;
            Ok((0..3)
                .map(|i| h.get(i).copied().unwrap_or(0.0) - l.get(i).copied().unwrap_or(0.0))
                .fold(0.0_f64, f64::max))
        };
        let split_a = size(x)? >= size(y)?;
        let (from, keep) = if split_a { (x, y) } else { (y, x) };
        // the witness's direction, for the hulls' extents along it
        let axis = witness.map(|[p, q]| [q.x - p.x, q.y - p.y, q.z - p.z]);
        for q in from.quarters()? {
            let (fp, brep) = if split_a {
                (fa, &mut *a)
            } else {
                (fb, &mut *b)
            };
            if piece_on_face(k, brep, fp, &q)? == Some(false) {
                continue;
            }
            let (qa, qb) = if split_a { (&q, keep) } else { (keep, &q) };
            let lower = (pair_lower(qa, qb, axis, fa, fb)? - fa.slack - fb.slack).max(pair.lower);
            heap.push(Pair {
                lower,
                a: (*ia, qa.clone()),
                b: (*ib, qb.clone()),
            });
            made += 1;
        }
    }
}

/// A witness from a pair's centres, each moved to the other's surface's closest point and
/// back ([`PROJECTIONS`] times), kept where both points are decisively on their faces and
/// nearer than `upper`.
fn witness_from(
    k: &Kernel,
    (a, fa, x): (&mut Brep, &FacePieces, &Piece),
    (b, fb, y): (&mut Brep, &FacePieces, &Piece),
    upper: &mut f64,
    witness: &mut Option<[Point3; 2]>,
) -> Result<()> {
    let (_, ua) = x.centre();
    let (_, ub) = y.centre();
    let mut pa_pt = on_face(k, a, fa, Point2::new(ua[0], ua[1]), true)?;
    let mut pb_pt = on_face(k, b, fb, Point2::new(ub[0], ub[1]), true)?;
    for _ in 0..PROJECTIONS {
        if let Some(p) = pa_pt {
            if let Some((q, _)) = closest_on(k, b, fb, p, true)? {
                pb_pt = Some(q);
            }
        }
        if let Some(q) = pb_pt {
            if let Some((p, _)) = closest_on(k, a, fa, q, true)? {
                pa_pt = Some(p);
            }
        }
        if let (Some(p), Some(q)) = (pa_pt, pb_pt) {
            let d = distance_up(p, q) + fa.slack + fb.slack;
            if d < *upper {
                *upper = d;
                *witness = Some([p, q]);
            }
        }
    }
    Ok(())
}

/// Canonical shell-pair key for a face, grouping faces that belong to the same connected
/// boundary surface (outer lump boundary or inner cavity wall).
fn face_shell_key(b: &Brep, f: FaceId) -> Result<Option<(Option<u32>, Option<u32>)>> {
    let (fu0, fu1) = faceuses(b, f)?;
    let s0 = match fu0 {
        Some(fu) => b.faceuse(fu)?.shell.map(ShellId::index),
        None => None,
    };
    let s1 = match fu1 {
        Some(fu) => b.faceuse(fu)?.shell.map(ShellId::index),
        None => None,
    };
    if s0.is_none() && s1.is_none() {
        return Ok(None);
    }
    Ok(Some(if s0 <= s1 { (s0, s1) } else { (s1, s0) }))
}

/// Classifies every boundary shell of `inner` against `outer`: `Some(true)` if any shell has
/// a point inside `outer`'s material, `Some(false)` only when every distinct shell of `inner`
/// (every lump boundary and every cavity wall) has a point proved more than twice the
/// classification's tolerance from `outer`'s boundary
/// ([`crate::query::distance_bound::face_distance_lower_bound`] over `outer`'s faces) and
/// classified outside `outer`, or `None` when any shell cannot be sampled or decided.
fn point_in(
    k: &Kernel,
    inner: &mut Brep,
    p_inner: &Prepared,
    outer: &Brep,
) -> Result<Option<bool>> {
    use crate::query::distance_bound::face_distance_lower_bound;
    let tol = brep_zone_tol_3d(k, outer, SmallTopoType::NormalSize);
    let clear = 2.0 * tol;
    let mut shells: BTreeMap<(Option<u32>, Option<u32>), Vec<usize>> = BTreeMap::new();
    for (idx, fp) in p_inner.faces.iter().enumerate() {
        let Some(key) = face_shell_key(inner, fp.face)? else {
            return Ok(None);
        };
        shells.entry(key).or_default().push(idx);
    }
    if shells.is_empty() {
        return Ok(None);
    }
    let mut classifier = BrepClassifier::of_brep(outer);
    for face_indices in shells.into_values() {
        let mut shell_outside = false;
        'shell: for idx in face_indices {
            let Some(fp) = p_inner.faces.get(idx) else {
                return Ok(None);
            };
            for piece in &fp.pieces {
                k.check_cancelled(OP)?;
                let (_, uv) = piece.centre();
                let Some(p) = on_face(k, inner, fp, Point2::new(uv[0], uv[1]), true)? else {
                    continue;
                };
                let mut far = true;
                for &g in outer.face_list() {
                    if face_distance_lower_bound(k, outer, g, p, clear)? <= clear {
                        far = false;
                        break;
                    }
                }
                if !far {
                    continue;
                }
                let pc = match classifier.point_3d_classify(k, p, tol, true) {
                    Ok(pc) => pc,
                    Err(e) if e.is_cancelled() => return Err(e),
                    Err(_) => return Ok(None),
                };
                match (pc.point_class(), pc.object()) {
                    (PointClassType::Region, Some(EntityRef::Region(r))) => {
                        if region_material(classifier.brep(), r)? {
                            return Ok(Some(true));
                        }
                        shell_outside = true;
                        break 'shell;
                    }
                    _ => return Ok(None),
                }
            }
        }
        if !shell_outside {
            return Ok(None);
        }
    }
    Ok(Some(false))
}

/// Whether `a` and `b` meet at `tol` (module docs), `a` prepared once for several `b`s.
///
/// # Errors
///
/// `InvalidInput` for a tolerance not finite and positive, or a body without faces; those
/// of the pieces, the classifications' cancellation and the closest-point solves' setup.
pub fn meets_prepared(
    k: &Kernel,
    a: &mut Brep,
    pa: &Prepared,
    b: &mut Brep,
    tol: f64,
) -> Result<Contact> {
    if !(tol.is_finite() && tol > 0.0) {
        return Err(SolidError::invalid_input(
            OP,
            "the tolerance is finite and positive",
        ));
    }
    let pb = Prepared::new(k, b, pa.origin)?;
    let stop = |lower: f64, upper: f64| upper <= tol || lower > tol;
    let (lower, upper, witness, done) = bracket(k, a, pa, b, &pb, tol, MAX_CONTACT_PAIRS, &stop)?;
    let verdict = if upper <= tol {
        Verdict::Yes
    } else if !done {
        Verdict::Undecided
    } else {
        // the boundaries are more than tol apart: they meet only if one encloses the other
        match (point_in(k, b, &pb, a)?, point_in(k, a, pa, b)?) {
            (Some(true), _) | (_, Some(true)) => Verdict::Yes,
            (Some(false), Some(false)) => Verdict::No,
            _ => Verdict::Undecided,
        }
    };
    Ok(Contact {
        verdict,
        lower,
        upper,
        witness,
    })
}

/// [`meets_prepared`] for one pair: `a` prepared about the centre of both bodies' boxes.
///
/// # Errors
///
/// Those of [`meets_prepared`].
pub fn meets(k: &Kernel, a: &mut Brep, b: &mut Brep, tol: f64) -> Result<Contact> {
    let origin = common_origin(k, a, b)?;
    let pa = Prepared::new(k, a, origin)?;
    meets_prepared(k, a, &pa, b, tol)
}

/// The bracket of the distance between `a`'s and `b`'s boundaries, refined until it is at
/// most `width` wide (relative to the upper end, or absolute below 1) or the pairs reach
/// [`MAX_PAIRS`]; the verdict is `Yes` when it is that narrow, `Undecided` when the work
/// ran out first. The bracket always holds the distance; it can stay wider than `width`
/// where a nearest point lies on a face's trim, since a piece straddling the trim carries
/// surface off the face and is cut finer only along the trim.
///
/// # Errors
///
/// `InvalidInput` for a width not finite and positive; those of [`meets`].
pub fn boundary_distance(k: &Kernel, a: &mut Brep, b: &mut Brep, width: f64) -> Result<Contact> {
    if !(width.is_finite() && width > 0.0) {
        return Err(SolidError::invalid_input(
            OP,
            "the width is finite and positive",
        ));
    }
    let origin = common_origin(k, a, b)?;
    let pa = Prepared::new(k, a, origin)?;
    let pb = Prepared::new(k, b, origin)?;
    // no witness yet is no upper end: an infinite one would pass any width (inf <= inf), and
    // the first pair whose centres miss their faces would end the bracket at [0, inf]
    let stop =
        |lower: f64, upper: f64| upper.is_finite() && upper - lower <= width * upper.max(1.0);
    let (lower, upper, witness, done) =
        bracket(k, a, &pa, b, &pb, f64::INFINITY, MAX_PAIRS, &stop)?;
    Ok(Contact {
        verdict: if done {
            Verdict::Yes
        } else {
            Verdict::Undecided
        },
        lower,
        upper,
        witness,
    })
}

/// Whether the depth bracket decides the answer at the caller's tolerance.
fn penetration_decided(lower: f64, upper: f64, tol: f64) -> bool {
    upper <= tol || (lower > tol && upper <= lower + tol * 0.125)
}

/// Bracket the greatest clearance to the other body's boundary reached by a point of
/// either boundary strictly inside the other body. This depth is zero when their
/// boundaries coincide, even if they share material. A point on a trimmed face
/// proves a lower bound. The upper bound covers its whole surface piece:
/// signed distance is 1-Lipschitz, and the Bézier hull encloses every point of the piece.
///
/// The bracket is refined until it is entirely below the contact tolerance, or above it
/// and at most one eighth of the tolerance wide. Returns the bracket even when the work
/// limit is reached before either of these conclusions.
///
/// # Errors
///
/// Invalid tolerance, unsupported surface definition, an operand that is not a closed manifold
/// solid, cancellation or failure to prepare the faces.
pub fn penetration(k: &mut Kernel, a: &Brep, b: &Brep, tol: f64) -> Result<(f64, f64)> {
    const OP: &str = "query::contact::penetration";
    if !(tol.is_finite() && tol > 0.0) {
        return Err(SolidError::invalid_input(
            OP,
            "the tolerance is finite and positive",
        ));
    }
    k.check_cancelled(OP)?;
    if !is_manifold_solid(a)? || !is_manifold_solid(b)? {
        return Err(SolidError::invalid_input(
            OP,
            "penetration requires closed manifold solids",
        ));
    }
    for body in [a, b] {
        for &face in body.face_list() {
            k.check_cancelled(OP)?;
            if body.face(face)?.surface.as_ref().is_some_and(|s| {
                matches!(s.kind(), SurfaceKind::BSpline(_)) && s.procedural_definition().is_some()
            }) {
                return Err(SolidError::invalid_input(
                    OP,
                    "the surface definition needs an exact depth enclosure",
                ));
            }
        }
    }
    // Move an axis only where both bodies lie within a factor of two of
    // the chosen origin. Subtraction is then exact on that range (Sterbenz).
    let ((al, ah), (bl, bh)) = (body_box(k, a)?, body_box(k, b)?);
    let shift = |lo: f64, hi: f64| {
        if lo > 0.0 && lo >= 0.5 * hi {
            lo
        } else if hi < 0.0 && hi <= 0.5 * lo {
            hi
        } else {
            0.0
        }
    };
    let centre = Point3::new(
        shift(al.x.min(bl.x), ah.x.max(bh.x)),
        shift(al.y.min(bl.y), ah.y.max(bh.y)),
        shift(al.z.min(bl.z), ah.z.max(bh.z)),
    );
    let origin = Point3::new(0.0, 0.0, 0.0);
    let mut placement = Axis2Placement::IDENTITY;
    placement.translate(origin - centre);
    let mut a = brep_copy(k, a)?;
    let mut b = brep_copy(k, b)?;
    // Keep the copies' edit notifications in a context with no caller callbacks.
    let mut context = k.context.metadata_copy();
    for body in [&mut a, &mut b] {
        let mut state = ArenaNotifyState::with_attributes_of(body);
        transform_with_notifications(
            k,
            body,
            &placement,
            None,
            true,
            Some(&mut state.env(Some(&mut context))),
        )?;
        state.restore_attributes(body)?;
    }
    let _exact = NetScope::exact(k);
    let pa = Prepared::new(k, &a, origin)?;
    let pb = Prepared::new(k, &b, origin)?;
    let mut normals = planar_face_normals(Some(k), &a, &b)?;
    // A placed plane can be stored as an ordinary spline. The coordinate
    // directions still supply certified slabs from its Bézier pieces.
    for axis in [Vec3::X, Vec3::Y, Vec3::Z] {
        if !normals.iter().any(|n| n.dot(axis).abs() > 1.0 - 1e-6) {
            normals.push(axis);
        }
    }
    let mut ceiling = f64::INFINITY;
    // Both bodies enclose each penetrating point. Along a common normal,
    // the thinner overlap of their supporting slabs limits either directed depth.
    for &normal in &normals {
        k.check_cancelled(OP)?;
        let (Some((a0, a1)), Some((b0, b1))) = (
            depth_extent_along(k, &mut a, &pa, normal)?,
            depth_extent_along(k, &mut b, &pb, normal)?,
        ) else {
            continue;
        };
        let overlap = cad_geom::interval::round_up((a1 - b0).min(b1 - a0)).max(0.0);
        ceiling = ceiling.min(overlap);
        if ceiling <= tol {
            return Ok((0.0, ceiling));
        }
    }
    let a_depth = directed_penetration(k, &mut a, &pa, &mut b, &pb, &normals, tol, ceiling, 0.0)?;
    let b_depth = directed_penetration(
        k, &mut b, &pb, &mut a, &pa, &normals, tol, ceiling, a_depth.0,
    )?;
    Ok((b_depth.0, a_depth.1.max(b_depth.1)))
}

struct DepthPiece {
    face: usize,
    piece: Piece,
    upper: f64,
}

impl PartialEq for DepthPiece {
    fn eq(&self, other: &Self) -> bool {
        self.upper.total_cmp(&other.upper) == Ordering::Equal
    }
}
impl Eq for DepthPiece {}
impl PartialOrd for DepthPiece {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for DepthPiece {
    fn cmp(&self, other: &Self) -> Ordering {
        self.upper.total_cmp(&other.upper)
    }
}

/// Upper bound from the slab containing the whole target along each normal. A ball
/// inside the target must fit between both planes of every slab. On planar parts these
/// planes can settle a whole face at once, even for a flush or tilted placement.
fn slab_depth(face: &FacePieces, piece: &Piece, slabs: &[(Vec3, f64, f64)]) -> Result<f64> {
    let mut upper = f64::INFINITY;
    for &(n, lo, hi) in slabs {
        let (p0, p1) = piece.extent_along([n.x, n.y, n.z])?;
        // Include normalization of the axis and the differences of the projected bounds.
        let round = gamma(12) * (lo.abs() + hi.abs() + p0.abs() + p1.abs() + face.slack);
        upper = upper.min((hi - p0).min(p1 - lo).min((hi - lo) * 0.5) + face.slack + round);
    }
    Ok(upper.max(0.0))
}

/// The distance of two points rounded up, including error in their coordinates.
fn depth_distance_up(p: Point3, q: Point3) -> f64 {
    let distance = p.distance(q);
    // Scale before squaring when the unscaled norm can underflow or overflow.
    let distance = if distance < f64::MIN_POSITIVE.sqrt() || !distance.is_finite() {
        let d = p - q;
        cad_geom::interval::norm3_upper([d.x, d.y, d.z])
    } else {
        distance
    };
    let rounding = gamma(8);
    let slack = [p.x, p.y, p.z, q.x, q.y, q.z]
        .into_iter()
        .map(|x| rounding * x.abs())
        .sum::<f64>();
    distance * (1.0 + rounding) + slack
}

/// Signed distance bracket at a point. Only certified face-distance lower bounds
/// can prove the size of an interior ball. A closest-point candidate on the target
/// supplies an upper bound even if another point on the boundary is nearer.
#[allow(clippy::too_many_arguments)]
fn signed_depth_at(
    k: &Kernel,
    target: &mut Brep,
    prepared: &Prepared,
    query: &BrepQuery<'_>,
    point: Point3,
    class_tol: f64,
    want: f64,
    width: f64,
    tol: f64,
    tested: &mut usize,
) -> Result<(f64, f64)> {
    let class = query.point_3d_classify(k, target, point, class_tol, true)?;
    let interior = match (class.point_class(), class.object()) {
        (PointClassType::Region, Some(EntityRef::Region(r))) => Some(region_material(target, r)?),
        (PointClassType::Face | PointClassType::Edge | PointClassType::Vertex, _) => None,
        _ => return Ok((f64::NEG_INFINITY, f64::INFINITY)),
    };
    let mut upper = f64::INFINITY;
    for face in &prepared.faces {
        k.check_cancelled("query::contact::penetration")?;
        if *tested >= MAX_PAIRS {
            break;
        }
        *tested += 1;
        if let Some((near, _)) = closest_on(k, target, face, point, false)? {
            upper = upper.min(depth_distance_up(point, near));
        }
    }
    let Some(interior) = interior else {
        // A boundary classification leaves the sign open. The exact face
        // point bounds either sign without using the stored topology gap.
        return Ok((-upper, upper));
    };
    let near_depth = (upper - width).max(0.0);
    let target_depth = if interior {
        if upper > tol {
            near_depth.max(cad_geom::interval::round_up(tol))
        } else {
            return Ok((0.0, upper));
        }
    } else {
        want.min(near_depth)
    };
    let mut lower = f64::INFINITY;
    for face in &prepared.faces {
        k.check_cancelled("query::contact::penetration")?;
        if *tested >= MAX_PAIRS {
            lower = 0.0;
            break;
        }
        *tested += 1;
        let want = lower.min(target_depth).min(f64::MAX);
        let domain = &target.face(face.face)?.uv_domain;
        let distance = surface_solve_distance_lower_bound(k, &face.surface, domain, point, want)?;
        lower = lower.min(distance.unwrap_or(0.0));
    }
    Ok(if interior {
        (lower.min(upper), upper)
    } else {
        (f64::NEG_INFINITY, -lower)
    })
}

#[allow(clippy::too_many_arguments)]
fn directed_penetration(
    k: &Kernel,
    source: &mut Brep,
    from: &Prepared,
    target: &mut Brep,
    to: &Prepared,
    normals: &[Vec3],
    tol: f64,
    ceiling: f64,
    mut best: f64,
) -> Result<(f64, f64)> {
    // A witness beyond the caller's threshold must lie outside the classification band.
    let class_tol = brep_zone_tol_3d(k, target, SmallTopoType::NormalSize).min(tol * 0.25);
    let query = BrepQuery::of_brep(target);
    let width = tol * 0.125;
    let pruned = |best: f64| if best > tol { best + width } else { tol };
    let mut slabs = Vec::new();
    for &normal in normals {
        k.check_cancelled("query::contact::penetration")?;
        if let Some((lo, hi)) = depth_extent_along(k, target, to, normal)? {
            slabs.push((normal, lo, hi));
        }
    }
    let mut heap = BinaryHeap::new();
    for (face, fp) in from.faces.iter().enumerate() {
        for piece in &fp.pieces {
            k.check_cancelled("query::contact::penetration")?;
            let upper = ceiling.min(slab_depth(fp, piece, &slabs)?);
            heap.push(DepthPiece {
                face,
                piece: piece.clone(),
                upper,
            });
        }
    }
    let mut tested = 0;
    while let Some(DepthPiece { face, piece, upper }) = heap.pop() {
        k.check_cancelled("query::contact::penetration")?;
        if penetration_decided(best, upper, tol) || tested >= MAX_PAIRS {
            return Ok((best, upper.max(pruned(best))));
        }
        tested += 1;
        let Some(fp) = from.faces.get(face) else {
            return Err(SolidError::invalid_input(OP, "a missing penetration face"));
        };
        let on_trim = piece_on_face(k, source, fp, &piece)?;
        if on_trim == Some(false) {
            continue;
        }
        let (_, [u, v]) = piece.centre();
        let point = fp.surface.evaluate_point(k, Point2::new(u, v))?;
        let (lo, hi) = piece.widened_box()?;
        let p = point - from.origin;
        let radius = cad_geom::interval::norm3_upper([
            (lo[0] - p.x).abs().max((hi[0] - p.x).abs()),
            (lo[1] - p.y).abs().max((hi[1] - p.y).abs()),
            (lo[2] - p.z).abs().max((hi[2] - p.z).abs()),
        ]);
        // Scale each coordinate before summing the rounding allowance. A
        // finite placement far from the origin can overflow an unscaled norm.
        let coord_slack = [p.x, p.y, p.z, from.origin.x, from.origin.y, from.origin.z]
            .into_iter()
            .map(|x| gamma(12) * x.abs())
            .sum::<f64>();
        let reach = radius * (1.0 + gamma(8)) + fp.slack + coord_slack;
        let (lower, centre_upper) = signed_depth_at(
            k,
            target,
            to,
            &query,
            point,
            class_tol,
            radius + tol,
            width * 0.5,
            tol,
            &mut tested,
        )?;
        if on_trim == Some(true) {
            best = best.max(lower);
        }
        let upper = upper.min(centre_upper + reach);
        if !penetration_decided(best, upper, tol) {
            for child in piece.quarters()? {
                let upper = upper.min(slab_depth(fp, &child, &slabs)?);
                heap.push(DepthPiece {
                    face,
                    piece: child,
                    upper,
                });
            }
        }
    }
    Ok((best, pruned(best)))
}

/// Certified non-boolean test for whether two closed manifold solids share no interior
/// volume (pure contact or disjoint, never penetrating).
///
/// Runs certified stages in order:
/// 0. Certified body-box separation before building Bézier pieces.
/// 1. Strict separation via [`meets`] at `1e-9`: proves disjointness when boundaries stay
///    apart and every boundary shell of each solid lies outside the other.
/// 2. Certified separating plane from planar face normals and each body's Bézier hulls:
///    proves strictly zero hull overlap along a separating normal.
/// 3. Exact analytic half-space separation along candidate planar faces (handles flush
///    contact with holes, fillets, 180-degree rotations, or tangent cylinders).
/// 4. Exact analytic coaxial-cylinder separation (handles a cylindrical pin seated flush
///    inside a matching cylindrical bore).
/// 5. Exact planar-overlap-region proof when every face meeting the overlap box is a plane
///    with straight edges inside the other body's inflated box (covers multi-face flush
///    contacts such as a tenon in a window on a plate with bolt holes elsewhere).
///
/// Returns [`Verdict::Yes`] only when zero interior overlap (`int(a) ∩ int(b) == ∅`) is
/// certified, [`Verdict::No`] when real interior overlap is proved, and
/// [`Verdict::Undecided`] whenever any ambiguity remains or a work budget is exhausted.
///
/// # Errors
///
/// `InvalidInput` for a body without faces; those of the underlying queries and cancellation
/// checks.
pub fn interiors_disjoint(k: &Kernel, a: &mut Brep, b: &mut Brep) -> Result<Verdict> {
    if !is_manifold_solid(a)?
        || !is_manifold_solid(b)?
        || no_unsure_region(a).is_err()
        || no_unsure_region(b).is_err()
    {
        return Ok(Verdict::Undecided);
    }

    let box_a = body_box(k, a)?;
    let box_b = body_box(k, b)?;
    // Stage 0: fast box-separation check before constructing Bézier hulls or piece heaps.
    if boxes_strictly_apart(k, a, b, box_a, box_b) {
        return Ok(Verdict::Yes);
    }

    let mid = |x: f64, y: f64, z: f64, w: f64| 0.5 * (x.min(z) + y.max(w));
    let origin = Point3::new(
        mid(box_a.0.x, box_a.1.x, box_b.0.x, box_b.1.x),
        mid(box_a.0.y, box_a.1.y, box_b.0.y, box_b.1.y),
        mid(box_a.0.z, box_a.1.z, box_b.0.z, box_b.1.z),
    );
    let pa = Prepared::new(k, a, origin)?;

    // Stage 1: certified strict separation (disjoint boundaries and no containment).
    if meets_prepared(k, a, &pa, b, 1e-9)?.verdict == Verdict::No {
        return Ok(Verdict::Yes);
    }

    // Stage 2a: certified separating plane along any planar face normal of `a` or `b`.
    let pb = Prepared::new(k, b, origin)?;
    if separating_plane_certifies_disjoint(k, a, &pa, b, &pb)? {
        return Ok(Verdict::Yes);
    }

    // Stage 2b: exact analytic half-space separation on candidate planar faces (handles flush
    // face-to-face contact with holes, fillets, 180-degree rotations, or tangent cylinders).
    if let Some(scale) = box_union_scale(box_a, box_b) {
        if analytic_separating_plane_certifies_disjoint(k, a, &pa, b, &pb, scale)? {
            return Ok(Verdict::Yes);
        }

        // Stage 2c: exact analytic coaxial-cylinder separation (handles a cylindrical pin seated
        // flush inside a matching cylindrical bore).
        if analytic_separating_cylinder_certifies_disjoint(k, a, &pa, b, &pb, scale)? {
            return Ok(Verdict::Yes);
        }
    }

    // Stage 3: exact planar-overlap-region interior-disjointness proof.
    planar_interiors_disjoint(k, a, b, box_a, box_b)
}

/// Whether `box_a` and `box_b` are separated by more than a conservative tolerance and
/// rounding margin along at least one coordinate axis, ruling out both boundary contact and
/// containment without building Bézier pieces.
fn boxes_strictly_apart(
    k: &Kernel,
    a: &Brep,
    b: &Brep,
    box_a: (Point3, Point3),
    box_b: (Point3, Point3),
) -> bool {
    let union_lo = Point3::new(
        box_a.0.x.min(box_b.0.x),
        box_a.0.y.min(box_b.0.y),
        box_a.0.z.min(box_b.0.z),
    );
    let union_hi = Point3::new(
        box_a.1.x.max(box_b.1.x),
        box_a.1.y.max(box_b.1.y),
        box_a.1.z.max(box_b.1.z),
    );
    let scale = (union_hi - union_lo).length().max(1.0);
    if !scale.is_finite() {
        return false;
    }
    let tol = brep_zone_tol_3d(k, a, SmallTopoType::NormalSize)
        + brep_zone_tol_3d(k, b, SmallTopoType::NormalSize);
    let margin = 2.0 * tol + gamma(8) * scale;
    box_a.1.x + margin < box_b.0.x
        || box_b.1.x + margin < box_a.0.x
        || box_a.1.y + margin < box_b.0.y
        || box_b.1.y + margin < box_a.0.y
        || box_a.1.z + margin < box_b.0.z
        || box_b.1.z + margin < box_a.0.z
}

/// Maximum number of deduplicated candidate separating-plane normals tested in Stage 2.
const MAX_SEPARATING_NORMALS: usize = 64;

/// Collects deduplicated unit normals of planar faces in `a` and `b`.
fn planar_face_normals(k: Option<&Kernel>, a: &Brep, b: &Brep) -> Result<Vec<Vec3>> {
    let mut normals: Vec<Vec3> = Vec::new();
    for brep in [a, b] {
        for &f in brep.face_list() {
            if let Some(k) = k {
                k.check_cancelled("query::contact::penetration")?;
            }
            if normals.len() >= MAX_SEPARATING_NORMALS {
                return Ok(normals);
            }
            let Some(SurfaceKind::Plane(plane)) = brep.face(f)?.surface.as_ref().map(Surface::kind)
            else {
                continue;
            };
            let Ok(n) = plane.position().z_axis().unitize() else {
                continue;
            };
            if !(n.x.is_finite() && n.y.is_finite() && n.z.is_finite()) {
                continue;
            }
            if !normals.iter().any(|m| m.dot(n).abs() > 1.0 - 1e-6) {
                normals.push(n);
            }
        }
    }
    Ok(normals)
}

/// Certified range `[lo, hi]` of `(x - origin) · n` over all pieces of `prepared`.
fn prepared_extent_along(
    k: Option<&Kernel>,
    prepared: &Prepared,
    n: Vec3,
) -> Result<Option<(f64, f64)>> {
    let u = [n.x, n.y, n.z];
    let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
    for fp in &prepared.faces {
        for piece in &fp.pieces {
            if let Some(k) = k {
                k.check_cancelled("query::contact::penetration")?;
            }
            let (p0, p1) = piece.extent_along(u)?;
            lo = lo.min(p0 - fp.slack);
            hi = hi.max(p1 + fp.slack);
        }
    }
    if lo <= hi && lo.is_finite() && hi.is_finite() {
        Ok(Some((lo, hi)))
    } else {
        Ok(None)
    }
}

/// On a plane, a projection has its extrema on the trimming loops. Map the
/// corners of their certified UV box through the affine plane instead of using
/// the face's wider stored parameter box or the toleranced 3D edge records.
fn depth_extent_along(
    k: &Kernel,
    body: &mut Brep,
    prep: &Prepared,
    n: Vec3,
) -> Result<Option<(f64, f64)>> {
    use crate::topology::face::p1::certified_uv_trim_domain;
    use crate::topology::trimming_tools::{create_uv_trim_curves, face_uv_curves_present};

    let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
    for face in &prep.faces {
        k.check_cancelled("query::contact::penetration")?;
        let SurfaceKind::Plane(plane) = face.surface.kind() else {
            return prepared_extent_along(Some(k), prep, n);
        };
        if !face_uv_curves_present(body, face.face)? {
            if let Err(error) = create_uv_trim_curves(k, body, face.face) {
                if error.is_cancelled() {
                    return Err(error);
                }
                return prepared_extent_along(Some(k), prep, n);
            }
        }
        let Some(uv) = certified_uv_trim_domain(k, body, face.face)? else {
            return prepared_extent_along(Some(k), prep, n);
        };
        for (u, v) in [(0.0, 0.0), (0.0, 1.0), (1.0, 0.0), (1.0, 1.0)] {
            let uv = uv.evaluate(u, v);
            let [p, du, dv] = plane.first_partials(uv);
            let d = (p - prep.origin).dot(n);
            let scale = (plane.position().origin() - prep.origin).length()
                + du.length() * uv.x.abs()
                + dv.length() * uv.y.abs();
            let pad = gamma(32) * scale;
            if !d.is_finite() || !pad.is_finite() {
                return prepared_extent_along(Some(k), prep, n);
            }
            lo = lo.min(cad_geom::interval::round_down(d - pad));
            hi = hi.max(cad_geom::interval::round_up(d + pad));
        }
    }
    Ok((lo <= hi && lo.is_finite() && hi.is_finite()).then_some((lo, hi)))
}

/// Whether a planar face normal of `a` or `b` strictly separates the certified Bézier hulls
/// of `a` and `b` with zero overlap (`depth == 0.0`).
fn separating_plane_certifies_disjoint(
    k: &Kernel,
    a: &Brep,
    pa: &Prepared,
    b: &Brep,
    pb: &Prepared,
) -> Result<bool> {
    let normals = planar_face_normals(None, a, b)?;
    for n in normals {
        k.check_cancelled(OP)?;
        let (Some((a0, a1)), Some((b0, b1))) = (
            prepared_extent_along(None, pa, n)?,
            prepared_extent_along(None, pb, n)?,
        ) else {
            continue;
        };
        // Both orientations (+n and -n): depth of overlap between [a0, a1] and [b0, b1]
        // rounded up. Only a proved zero overlap certifies separation here.
        let depth_ab = ((a1 - b0) + gamma(2) * (a1.abs() + b0.abs())).max(0.0);
        let depth_ba = ((b1 - a0) + gamma(2) * (b1.abs() + a0.abs())).max(0.0);
        if depth_ab.min(depth_ba) == 0.0 {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Maximum number of deduplicated candidate separating cylinders tested in Stage 2c.
const MAX_SEPARATING_CYLINDERS: usize = 32;

/// Characteristic size of the union of two body bounding boxes, at least `1.0`.
fn box_union_scale(box_a: (Point3, Point3), box_b: (Point3, Point3)) -> Option<f64> {
    let union_lo = Point3::new(
        box_a.0.x.min(box_b.0.x),
        box_a.0.y.min(box_b.0.y),
        box_a.0.z.min(box_b.0.z),
    );
    let union_hi = Point3::new(
        box_a.1.x.max(box_b.1.x),
        box_a.1.y.max(box_b.1.y),
        box_a.1.z.max(box_b.1.z),
    );
    let scale = (union_hi - union_lo).length().max(1.0);
    scale.is_finite().then_some(scale)
}

/// Collects deduplicated candidate separating planes `(origin, unit_normal)` from planar faces
/// of `a` and `b`, anchored on each face's projected bounding-box centre.
fn candidate_separating_planes(
    k: &Kernel,
    a: &Brep,
    b: &Brep,
    scale: f64,
) -> Result<Vec<(Point3, Vec3)>> {
    let dedup_eps = (1e-11 * scale).min(1e-7);
    let mut planes: Vec<(Point3, Vec3)> = Vec::new();
    for brep in [a, b] {
        for &f in brep.face_list() {
            if planes.len() >= MAX_SEPARATING_NORMALS {
                return Ok(planes);
            }
            let Some(SurfaceKind::Plane(plane)) = brep.face(f)?.surface.as_ref().map(Surface::kind)
            else {
                continue;
            };
            let pos = plane.position();
            let raw_origin = pos.origin();
            let Ok(n) = pos.z_axis().unitize() else {
                continue;
            };
            if !(raw_origin.x.is_finite()
                && raw_origin.y.is_finite()
                && raw_origin.z.is_finite()
                && n.x.is_finite()
                && n.y.is_finite()
                && n.z.is_finite())
            {
                continue;
            }
            let p0 = match face_bounding_box(k, brep, f, false) {
                Ok(fb) => {
                    let cf = fb.min() + (fb.max() - fb.min()) * 0.5;
                    let proj = cf - n * (cf - raw_origin).dot(n);
                    if proj.x.is_finite() && proj.y.is_finite() && proj.z.is_finite() {
                        proj
                    } else {
                        raw_origin
                    }
                }
                Err(e) if e.is_cancelled() => return Err(e),
                Err(_) => raw_origin,
            };
            let seen = planes
                .iter()
                .any(|&(q, m)| m.dot(n).abs() > 1.0 - 1e-12 && (q - p0).dot(n).abs() <= dedup_eps);
            if !seen {
                planes.push((p0, n));
            }
        }
    }
    Ok(planes)
}

/// Certified NURBS upper bound of `(x - p0) · n` over face `fp`.
fn face_nurbs_max_along(
    prepared_origin: Point3,
    fp: &FacePieces,
    p0: Point3,
    n: Vec3,
) -> Result<Option<f64>> {
    let u = [n.x, n.y, n.z];
    let shift = (prepared_origin - p0).dot(n);
    if !shift.is_finite() {
        return Ok(None);
    }
    let mut hi = f64::NEG_INFINITY;
    for piece in &fp.pieces {
        let (_, p1) = piece.extent_along(u)?;
        let bound = p1 + fp.slack + shift + gamma(2) * (p1.abs() + fp.slack.abs() + shift.abs());
        hi = hi.max(bound);
    }
    Ok(hi.is_finite().then_some(hi))
}

/// Checks that every boundary edge of `f` lies in `(x - p0) · n <= limit` using exact line
/// endpoints and closed-form ellipse support bounds.
fn face_edges_max_along(brep: &Brep, f: FaceId, p0: Point3, n: Vec3, limit: f64) -> Result<bool> {
    let Some(fu) = brep.face(f)?.faceuse else {
        return Ok(false);
    };
    let mut edge_count = 0_usize;
    for lu in eu1::faceuse_loopuses(brep, fu, false, None)? {
        for eu in loopuse::edgeuses(brep, lu, None, None)? {
            let Some(e_id) = brep.edgeuse(eu)?.edge else {
                return Ok(false);
            };
            let ed = brep.edge(e_id)?;
            let Some(curve) = ed.curve.as_ref() else {
                return Ok(false);
            };
            edge_count += 1;
            match curve.kind() {
                CurveKind::Line(_) => {
                    let (Some(sv), Some(ev)) = (
                        edge::start_vertex(brep, e_id)?,
                        edge::end_vertex(brep, e_id)?,
                    ) else {
                        return Ok(false);
                    };
                    let pa = brep.vertex(sv)?.point;
                    let pb = brep.vertex(ev)?.point;
                    for pt in [pa, pb] {
                        if !(pt.x.is_finite() && pt.y.is_finite() && pt.z.is_finite()) {
                            return Ok(false);
                        }
                        let d = (pt - p0).dot(n);
                        if !(d.is_finite() && d <= limit) {
                            return Ok(false);
                        }
                    }
                }
                CurveKind::Ellipse(ell) => {
                    let pos = ell.position();
                    let c = pos.origin();
                    let rx = ell.x_radius().abs();
                    let ry = ell.y_radius().abs();
                    let xa = pos.x_axis();
                    let ya = pos.y_axis();
                    if !(c.x.is_finite()
                        && c.y.is_finite()
                        && c.z.is_finite()
                        && rx.is_finite()
                        && ry.is_finite()
                        && xa.x.is_finite()
                        && xa.y.is_finite()
                        && xa.z.is_finite()
                        && ya.x.is_finite()
                        && ya.y.is_finite()
                        && ya.z.is_finite())
                    {
                        return Ok(false);
                    }
                    let amp = det::hypot(rx * xa.dot(n), ry * ya.dot(n));
                    let d_max = (c - p0).dot(n) + amp + gamma(8) * (rx + ry + (c - p0).length());
                    if !(d_max.is_finite() && d_max <= limit) {
                        return Ok(false);
                    }
                }
                _ => return Ok(false),
            }
        }
    }
    Ok(edge_count > 0)
}

/// Whether every point of face `fp` is certified to satisfy `(x - p0) · n <= plane_eps`.
fn face_on_plane_side(
    k: &Kernel,
    brep: &Brep,
    prepared_origin: Point3,
    fp: &FacePieces,
    p0: Point3,
    n: Vec3,
    plane_eps: f64,
) -> Result<bool> {
    if face_nurbs_max_along(prepared_origin, fp, p0, n)?.is_some_and(|hi| hi <= plane_eps) {
        return Ok(true);
    }
    match fp.surface.kind() {
        SurfaceKind::Plane(plane) => {
            let Ok(fnorm) = plane.position().z_axis().unitize() else {
                return Ok(false);
            };
            let forig = plane.position().origin();
            if !(forig.x.is_finite()
                && forig.y.is_finite()
                && forig.z.is_finite()
                && fnorm.x.is_finite()
                && fnorm.y.is_finite()
                && fnorm.z.is_finite())
            {
                return Ok(false);
            }
            let fb = face_bounding_box(k, brep, fp.face, false)?;
            let (l, h) = (fb.min(), fb.max());
            let span = (h - l).length();
            if !span.is_finite() {
                return Ok(false);
            }
            let tilt = fnorm.cross(n).length();
            if tilt * span <= plane_eps {
                let cf = l + (h - l) * 0.5;
                let q = cf - fnorm * (cf - forig).dot(fnorm);
                let d_max =
                    (q - p0).dot(n) + 0.5 * span * tilt + gamma(8) * (span + (q - p0).length());
                return Ok(d_max.is_finite() && d_max <= plane_eps);
            }
            face_edges_max_along(brep, fp.face, p0, n, plane_eps)
        }
        SurfaceKind::Cone(cone) if cone.is_cylinder() => {
            let can = cone.canonical();
            let orig = can.origin.origin();
            let Ok(axis) = can.origin.z_axis().unitize() else {
                return Ok(false);
            };
            let r = can.radius.abs();
            if !(orig.x.is_finite()
                && orig.y.is_finite()
                && orig.z.is_finite()
                && axis.x.is_finite()
                && axis.y.is_finite()
                && axis.z.is_finite()
                && r.is_finite())
            {
                return Ok(false);
            }
            let fb = face_bounding_box(k, brep, fp.face, false)?;
            let (l, h) = (fb.min(), fb.max());
            let span = (h - l).length();
            if !span.is_finite() {
                return Ok(false);
            }
            let sin_err = axis.dot(n).abs();
            if sin_err * span <= plane_eps {
                let cf = l + (h - l) * 0.5;
                let q = orig + axis * (cf - orig).dot(axis);
                let d_max = (q - p0).dot(n)
                    + r
                    + 0.5 * span * sin_err
                    + gamma(8) * (r + span + (q - p0).length());
                return Ok(d_max.is_finite() && d_max <= plane_eps);
            }
            let tilt = axis.cross(n).length();
            if r * tilt <= plane_eps {
                return face_edges_max_along(brep, fp.face, p0, n, plane_eps - r * tilt);
            }
            Ok(false)
        }
        _ => {
            if let Some(AnalyticSupport::Sphere { placement, radius }) =
                AnalyticSupport::of(&fp.surface)
            {
                let c = placement.origin();
                let r = radius.abs();
                if c.x.is_finite() && c.y.is_finite() && c.z.is_finite() && r.is_finite() {
                    let d_max = (c - p0).dot(n) + r + gamma(8) * (r + (c - p0).length());
                    return Ok(d_max.is_finite() && d_max <= plane_eps);
                }
            }
            Ok(false)
        }
    }
}

/// Whether every face of `brep` lies in the closed half-space `(x - p0) · n <= plane_eps`.
fn body_on_plane_side(
    k: &Kernel,
    brep: &Brep,
    prepared: &Prepared,
    p0: Point3,
    n: Vec3,
    plane_eps: f64,
) -> Result<bool> {
    for fp in &prepared.faces {
        k.check_cancelled(OP)?;
        if !face_on_plane_side(k, brep, prepared.origin, fp, p0, n, plane_eps)? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Whether a planar face of `a` or `b` defines an exact analytic separating half-space
/// (`a ⊂ {x : (x - p0)·n <= eps}` and `b ⊂ {x : (x - p0)·n >= -eps}`, or reversed).
/// Uses a rounding-only tolerance (`<= 1e-7 mm` plus origin rounding), never hiding sub-micron
/// slab penetrations.
fn analytic_separating_plane_certifies_disjoint(
    k: &Kernel,
    a: &Brep,
    pa: &Prepared,
    b: &Brep,
    pb: &Prepared,
    scale: f64,
) -> Result<bool> {
    let planes = candidate_separating_planes(k, a, b, scale)?;
    for (p0, n) in planes {
        k.check_cancelled(OP)?;
        let plane_eps = (1e-11 * scale).min(1e-7) + gamma(32) * p0.length();
        if !plane_eps.is_finite() {
            continue;
        }
        if body_on_plane_side(k, a, pa, p0, n, plane_eps)?
            && body_on_plane_side(k, b, pb, p0, -n, plane_eps)?
        {
            return Ok(true);
        }
        if body_on_plane_side(k, a, pa, p0, -n, plane_eps)?
            && body_on_plane_side(k, b, pb, p0, n, plane_eps)?
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Candidate separating cylinder `(origin, unit_axis, radius)` with an orthonormal cross-section
/// basis `(u, v)` and rounding tolerance `eps`.
struct CylSpec {
    origin: Point3,
    axis: Vec3,
    u: Vec3,
    v: Vec3,
    radius: f64,
    eps: f64,
}

impl CylSpec {
    fn radial_uv(&self, p: Point3) -> [f64; 2] {
        let d = p - self.origin;
        [d.dot(self.u), d.dot(self.v)]
    }

    fn radial_vec(&self, v: Vec3) -> [f64; 2] {
        [v.dot(self.u), v.dot(self.v)]
    }

    fn radial_dist(&self, p: Point3) -> f64 {
        let [x, y] = self.radial_uv(p);
        det::hypot(x, y)
    }
}

/// Exact `[min_r, max_r]` of the 2D ellipse `E(t) = cos(t) a + sin(t) b` around the origin.
fn ellipse_2d_radius_bounds(a: [f64; 2], b: [f64; 2]) -> (f64, f64) {
    let a2 = a[0] * a[0] + a[1] * a[1];
    let b2 = b[0] * b[0] + b[1] * b[1];
    let dot_ab = a[0] * b[0] + a[1] * b[1];
    let half_sum = 0.5 * (a2 + b2);
    let half_diff = 0.5 * (a2 - b2);
    let swing = det::hypot(half_diff, dot_ab);
    (
        (half_sum - swing).max(0.0).sqrt(),
        (half_sum + swing).max(0.0).sqrt(),
    )
}

/// Radial bounds `[r_min, r_max]` of a 3D AABB `[lo, hi]` (in world coordinates) around `cyl`.
fn aabb_radial_bounds(lo: Point3, hi: Point3, pad: f64, cyl: &CylSpec) -> Option<(f64, f64)> {
    let xs = [lo.x, hi.x];
    let ys = [lo.y, hi.y];
    let zs = [lo.z, hi.z];
    let (mut u_lo, mut u_hi) = (f64::INFINITY, f64::NEG_INFINITY);
    let (mut v_lo, mut v_hi) = (f64::INFINITY, f64::NEG_INFINITY);
    let mut r_max = 0.0_f64;
    for &x in &xs {
        for &y in &ys {
            for &z in &zs {
                let [pu, pv] = cyl.radial_uv(Point3::new(x, y, z));
                u_lo = u_lo.min(pu);
                u_hi = u_hi.max(pu);
                v_lo = v_lo.min(pv);
                v_hi = v_hi.max(pv);
                r_max = r_max.max(det::hypot(pu, pv));
            }
        }
    }
    let dx = 0.0_f64.max(u_lo).max(-u_hi);
    let dy = 0.0_f64.max(v_lo).max(-v_hi);
    let r_min = (det::hypot(dx, dy) - pad).max(0.0);
    let r_max = r_max + pad;
    (r_min.is_finite() && r_max.is_finite()).then_some((r_min, r_max))
}

/// Certified NURBS radial bounds `(min_r, max_r)` of face `fp` around `cyl`.
fn face_nurbs_radial_bounds(
    prepared_origin: Point3,
    fp: &FacePieces,
    cyl: &CylSpec,
) -> Result<Option<(f64, f64)>> {
    let mut r_min = f64::INFINITY;
    let mut r_max = 0.0_f64;
    let mut any = false;
    for piece in &fp.pieces {
        let (lo, hi) = piece.widened_box()?;
        let lo_w = Point3::new(
            lo[0] + prepared_origin.x,
            lo[1] + prepared_origin.y,
            lo[2] + prepared_origin.z,
        );
        let hi_w = Point3::new(
            hi[0] + prepared_origin.x,
            hi[1] + prepared_origin.y,
            hi[2] + prepared_origin.z,
        );
        let box_size = (hi_w - lo_w).length();
        let pad = fp.slack + gamma(8) * (box_size + (prepared_origin - cyl.origin).length());
        let Some((p_min, p_max)) = aabb_radial_bounds(lo_w, hi_w, pad, cyl) else {
            return Ok(None);
        };
        r_min = r_min.min(p_min);
        r_max = r_max.max(p_max);
        any = true;
    }
    Ok((any && r_min.is_finite() && r_max.is_finite()).then_some((r_min, r_max)))
}

/// Collects deduplicated candidate separating cylinders from cylindrical faces of `a` and `b`,
/// anchored on each face's projected bounding-box centre.
fn candidate_separating_cylinders(
    k: &Kernel,
    a: &Brep,
    b: &Brep,
    scale: f64,
) -> Result<Vec<CylSpec>> {
    let dedup_eps = (1e-11 * scale).min(1e-7);
    let mut cyls: Vec<CylSpec> = Vec::new();
    for brep in [a, b] {
        for &f in brep.face_list() {
            if cyls.len() >= MAX_SEPARATING_CYLINDERS {
                return Ok(cyls);
            }
            let Some(SurfaceKind::Cone(cone)) = brep.face(f)?.surface.as_ref().map(Surface::kind)
            else {
                continue;
            };
            if !cone.is_cylinder() {
                continue;
            }
            let can = cone.canonical();
            let raw_origin = can.origin.origin();
            let Ok(axis) = can.origin.z_axis().unitize() else {
                continue;
            };
            let radius = can.radius.abs();
            if !(raw_origin.x.is_finite()
                && raw_origin.y.is_finite()
                && raw_origin.z.is_finite()
                && axis.x.is_finite()
                && axis.y.is_finite()
                && axis.z.is_finite()
                && radius.is_finite()
                && radius > 0.0)
            {
                continue;
            }
            let origin = match face_bounding_box(k, brep, f, false) {
                Ok(fb) => {
                    let cf = fb.min() + (fb.max() - fb.min()) * 0.5;
                    let proj = raw_origin + axis * (cf - raw_origin).dot(axis);
                    if proj.x.is_finite() && proj.y.is_finite() && proj.z.is_finite() {
                        proj
                    } else {
                        raw_origin
                    }
                }
                Err(e) if e.is_cancelled() => return Err(e),
                Err(_) => raw_origin,
            };
            let Ok([_, u, v]) = axis.make_unit_ortho_vectors(None) else {
                continue;
            };
            let eps = (1e-11 * scale).min(1e-7) + gamma(32) * origin.length();
            if !eps.is_finite() {
                continue;
            }
            let seen = cyls.iter().any(|c| {
                c.axis.dot(axis).abs() > 1.0 - 1e-12
                    && (c.radius - radius).abs() <= dedup_eps
                    && c.radial_dist(origin) <= dedup_eps
            });
            if !seen {
                cyls.push(CylSpec {
                    origin,
                    axis,
                    u,
                    v,
                    radius,
                    eps,
                });
            }
        }
    }
    Ok(cyls)
}

/// Whether every face of `brep` is certified to lie inside the closed cylinder `r <= cyl.radius + cyl.eps`.
fn body_inside_cylinder(
    k: &Kernel,
    brep: &Brep,
    prepared: &Prepared,
    cyl: &CylSpec,
) -> Result<bool> {
    let limit = cyl.radius + cyl.eps;
    for fp in &prepared.faces {
        k.check_cancelled(OP)?;
        if face_nurbs_radial_bounds(prepared.origin, fp, cyl)?
            .is_some_and(|(_, r_max)| r_max <= limit)
        {
            continue;
        }
        match fp.surface.kind() {
            SurfaceKind::Cone(cone) if cone.is_cylinder() => {
                let can = cone.canonical();
                let orig = can.origin.origin();
                let Ok(axis) = can.origin.z_axis().unitize() else {
                    return Ok(false);
                };
                let r = can.radius.abs();
                let fb = face_bounding_box(k, brep, fp.face, false)?;
                let (l, h) = (fb.min(), fb.max());
                let span = (h - l).length();
                if !span.is_finite() {
                    return Ok(false);
                }
                let cf = l + (h - l) * 0.5;
                let q = orig + axis * (cf - orig).dot(axis);
                let d_axis = cyl.radial_dist(q);
                let tilt = axis.cross(cyl.axis).length();
                let r_bound = r + d_axis + 0.5 * span * tilt + gamma(8) * (r + span + d_axis);
                if !(r_bound.is_finite() && r_bound <= limit) {
                    return Ok(false);
                }
            }
            SurfaceKind::Plane(_) => {
                let Some(fu) = brep.face(fp.face)?.faceuse else {
                    return Ok(false);
                };
                let mut edge_count = 0_usize;
                for lu in eu1::faceuse_loopuses(brep, fu, false, None)? {
                    for eu in loopuse::edgeuses(brep, lu, None, None)? {
                        let Some(e_id) = brep.edgeuse(eu)?.edge else {
                            return Ok(false);
                        };
                        let ed = brep.edge(e_id)?;
                        let Some(curve) = ed.curve.as_ref() else {
                            return Ok(false);
                        };
                        edge_count += 1;
                        match curve.kind() {
                            CurveKind::Line(_) => {
                                let (Some(sv), Some(ev)) = (
                                    edge::start_vertex(brep, e_id)?,
                                    edge::end_vertex(brep, e_id)?,
                                ) else {
                                    return Ok(false);
                                };
                                for vid in [sv, ev] {
                                    let pt = brep.vertex(vid)?.point;
                                    let d = cyl.radial_dist(pt);
                                    if !(d.is_finite() && d <= limit) {
                                        return Ok(false);
                                    }
                                }
                            }
                            CurveKind::Ellipse(ell) => {
                                let pos = ell.position();
                                let c = pos.origin();
                                let rx = ell.x_radius().abs();
                                let ry = ell.y_radius().abs();
                                let a2 = cyl.radial_vec(pos.x_axis() * rx);
                                let b2 = cyl.radial_vec(pos.y_axis() * ry);
                                let (_, max_r_ell) = ellipse_2d_radius_bounds(a2, b2);
                                let d_c = cyl.radial_dist(c);
                                let r_bound = d_c + max_r_ell + gamma(8) * (rx + ry + d_c);
                                if !(r_bound.is_finite() && r_bound <= limit) {
                                    return Ok(false);
                                }
                            }
                            _ => return Ok(false),
                        }
                    }
                }
                if edge_count == 0 {
                    return Ok(false);
                }
            }
            _ => return Ok(false),
        }
    }
    Ok(true)
}

/// Minimum distance from the 2D origin `(0, 0)` to line segment `a..b`.
fn origin_to_segment_2d(a: [f64; 2], b: [f64; 2]) -> f64 {
    let ab = [b[0] - a[0], b[1] - a[1]];
    let len2 = ab[0] * ab[0] + ab[1] * ab[1];
    let t = if len2 > 0.0 {
        (-(a[0] * ab[0] + a[1] * ab[1]) / len2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    det::hypot(a[0] + t * ab[0], a[1] + t * ab[1])
}

/// Whether every face of `brep` is certified to lie outside the open cylinder
/// `r < cyl.radius - cyl.eps`. Since `{r < R}` is connected and unbounded while `brep` is a
/// bounded closed manifold solid, this certifies that the entire solid lies in `r >= R`.
fn body_outside_cylinder(
    k: &Kernel,
    brep: &mut Brep,
    prepared: &Prepared,
    cyl: &CylSpec,
) -> Result<bool> {
    let limit = cyl.radius - cyl.eps;
    for fp in &prepared.faces {
        k.check_cancelled(OP)?;
        if face_nurbs_radial_bounds(prepared.origin, fp, cyl)?
            .is_some_and(|(r_min, _)| r_min >= limit)
        {
            continue;
        }
        match fp.surface.kind() {
            SurfaceKind::Cone(cone) if cone.is_cylinder() => {
                let can = cone.canonical();
                let orig = can.origin.origin();
                let Ok(axis) = can.origin.z_axis().unitize() else {
                    return Ok(false);
                };
                let r = can.radius.abs();
                let fb = face_bounding_box(k, brep, fp.face, false)?;
                let (l, h) = (fb.min(), fb.max());
                let span = (h - l).length();
                if !span.is_finite() {
                    return Ok(false);
                }
                let cf = l + (h - l) * 0.5;
                let q = orig + axis * (cf - orig).dot(axis);
                let d_axis = cyl.radial_dist(q);
                let tilt = axis.cross(cyl.axis).length();
                let r_bound = r - d_axis - 0.5 * span * tilt - gamma(8) * (r + span + d_axis);
                if !(r_bound.is_finite() && r_bound >= limit) {
                    return Ok(false);
                }
            }
            SurfaceKind::Plane(plane) => {
                let Ok(fnorm) = plane.position().z_axis().unitize() else {
                    return Ok(false);
                };
                let forig = plane.position().origin();
                let fb = face_bounding_box(k, brep, fp.face, false)?;
                let (l, h) = (fb.min(), fb.max());
                let span = (h - l).length();
                if !span.is_finite() {
                    return Ok(false);
                }
                // Case P1: planar face parallel to the cylinder axis (e.g. outer plate wall).
                let sin_err = fnorm.dot(cyl.axis).abs();
                if sin_err * span <= cyl.eps {
                    let cf = l + (h - l) * 0.5;
                    let q_axis = cyl.origin + cyl.axis * (cf - cyl.origin).dot(cyl.axis);
                    let d_plane = (forig - q_axis).dot(fnorm).abs()
                        - 0.5 * span * sin_err
                        - gamma(8) * (span + (forig - q_axis).length());
                    if d_plane.is_finite() && d_plane >= limit {
                        continue;
                    }
                    return Ok(false);
                }
                // Case P2: planar face perpendicular to the cylinder axis (e.g. plate face
                // pierced by the bore). The open disk around the axis point must lie strictly
                // outside the trimmed face: axis point classifies Unknown and every boundary
                // edge stays at radial distance >= limit.
                let tilt = fnorm.cross(cyl.axis).length();
                let denom = cyl.axis.dot(fnorm);
                if !(denom.abs() > 1.0 - 1e-12 && cyl.radius * tilt <= cyl.eps) {
                    return Ok(false);
                }
                let t = (forig - cyl.origin).dot(fnorm) / denom;
                let p_axis = cyl.origin + cyl.axis * t;
                if !(p_axis.x.is_finite() && p_axis.y.is_finite() && p_axis.z.is_finite()) {
                    return Ok(false);
                }
                let Ok(cp) = surface_closest_point(k, &fp.surface, p_axis) else {
                    return Ok(false);
                };
                let Some(&uv) = cp.uvs.first() else {
                    return Ok(false);
                };
                let Ok(eval_pt) = fp.surface.evaluate_point(k, uv) else {
                    return Ok(false);
                };
                if eval_pt.distance(p_axis) > cyl.eps {
                    return Ok(false);
                }
                match face_classify_uv(k, brep, fp.face, uv) {
                    Ok(PointClassType::Unknown) => {}
                    Err(e) if e.is_cancelled() => return Err(e),
                    _ => return Ok(false),
                }
                let Some(fu) = brep.face(fp.face)?.faceuse else {
                    return Ok(false);
                };
                let mut edge_count = 0_usize;
                for lu in eu1::faceuse_loopuses(brep, fu, false, None)? {
                    for eu in loopuse::edgeuses(brep, lu, None, None)? {
                        let Some(e_id) = brep.edgeuse(eu)?.edge else {
                            return Ok(false);
                        };
                        let ed = brep.edge(e_id)?;
                        let Some(curve) = ed.curve.as_ref() else {
                            return Ok(false);
                        };
                        edge_count += 1;
                        match curve.kind() {
                            CurveKind::Line(_) => {
                                let (Some(sv), Some(ev)) = (
                                    edge::start_vertex(brep, e_id)?,
                                    edge::end_vertex(brep, e_id)?,
                                ) else {
                                    return Ok(false);
                                };
                                let a2 = cyl.radial_uv(brep.vertex(sv)?.point);
                                let b2 = cyl.radial_uv(brep.vertex(ev)?.point);
                                let d = origin_to_segment_2d(a2, b2);
                                if !(d.is_finite() && d >= limit) {
                                    return Ok(false);
                                }
                            }
                            CurveKind::Ellipse(ell) => {
                                let pos = ell.position();
                                let c = pos.origin();
                                let rx = ell.x_radius().abs();
                                let ry = ell.y_radius().abs();
                                let a2 = cyl.radial_vec(pos.x_axis() * rx);
                                let b2 = cyl.radial_vec(pos.y_axis() * ry);
                                let (min_r_ell, max_r_ell) = ellipse_2d_radius_bounds(a2, b2);
                                let d_c = cyl.radial_dist(c);
                                let r_min_edge = (min_r_ell - d_c).max(d_c - max_r_ell)
                                    - gamma(8) * (rx + ry + d_c);
                                if !(r_min_edge.is_finite() && r_min_edge >= limit) {
                                    return Ok(false);
                                }
                            }
                            _ => {
                                let Some(ext) = curve.certified_bounding_box(k, &ed.interval)?
                                else {
                                    return Ok(false);
                                };
                                if !ext.is_defined() || !ed.tolerance.is_finite() {
                                    return Ok(false);
                                }
                                let pad = ed.tolerance.max(0.0) + cyl.eps;
                                let Some((r_min_edge, _)) =
                                    aabb_radial_bounds(ext.min(), ext.max(), pad, cyl)
                                else {
                                    return Ok(false);
                                };
                                if r_min_edge < limit {
                                    return Ok(false);
                                }
                            }
                        }
                    }
                }
                if edge_count == 0 {
                    return Ok(false);
                }
            }
            _ => return Ok(false),
        }
    }
    Ok(true)
}

/// Whether a cylindrical face of `a` or `b` defines an exact analytic separating cylinder
/// (`inner ⊂ {r <= R}` and `outer ⊂ {r >= R}`), proving `int(a) ∩ int(b) == ∅` for coaxial
/// flush pin-in-bore contact.
fn analytic_separating_cylinder_certifies_disjoint(
    k: &Kernel,
    a: &mut Brep,
    pa: &Prepared,
    b: &mut Brep,
    pb: &Prepared,
    scale: f64,
) -> Result<bool> {
    let cyls = candidate_separating_cylinders(k, a, b, scale)?;
    for cyl in &cyls {
        k.check_cancelled(OP)?;
        if body_inside_cylinder(k, a, pa, cyl)? && body_outside_cylinder(k, b, pb, cyl)? {
            return Ok(true);
        }
        if body_inside_cylinder(k, b, pb, cyl)? && body_outside_cylinder(k, a, pa, cyl)? {
            return Ok(true);
        }
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::primitive::api_primitives::create_box;

    #[test]
    fn depth_at_a_point_stops_projecting_at_the_work_limit() {
        let mut k = Kernel::default();
        let origin = Point3::new(0.0, 0.0, 0.0);
        let mut target = create_box(&mut k, origin, 10.0, 10.0, 10.0).unwrap();
        let prepared = Prepared::new(&k, &target, origin).unwrap();
        assert_eq!(prepared.faces.len(), 6);
        let query = BrepQuery::of_brep(&target);
        let point = Point3::new(5.0, 5.0, 5.0);
        let mut tested = MAX_PAIRS;
        let (lower, upper) = signed_depth_at(
            &k,
            &mut target,
            &prepared,
            &query,
            point,
            1e-5,
            5.0,
            1e-4,
            1e-3,
            &mut tested,
        )
        .unwrap();
        assert_eq!(tested, MAX_PAIRS);
        assert!(lower <= 0.0 && upper == f64::INFINITY, "[{lower}, {upper}]");

        tested = MAX_PAIRS - 1;
        let (lower, upper) = signed_depth_at(
            &k,
            &mut target,
            &prepared,
            &query,
            point,
            1e-5,
            5.0,
            1e-4,
            1e-3,
            &mut tested,
        )
        .unwrap();
        assert_eq!(tested, MAX_PAIRS);
        // Every face centre is 5 mm away. A projected face supplies an upper
        // bound, but proving a positive lower bound needs all six faces.
        assert!(
            lower <= 0.0 && (5.0..5.0 + 1e-12).contains(&upper),
            "[{lower}, {upper}]"
        );
    }

    #[test]
    fn contact_parallel_box_faces_close_the_lower_bound_before_one_thousand_pairs() {
        let mut k = Kernel::default();
        let mut a = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 10.0, 10.0, 10.0).unwrap();
        let mut b = create_box(&mut k, Point3::new(10.005, 0.0, 0.0), 10.0, 10.0, 10.0).unwrap();
        assert!(is_manifold_solid(&a).unwrap());
        assert!(is_manifold_solid(&b).unwrap());
        let origin = common_origin(&k, &a, &b).unwrap();
        let pa = Prepared::new(&k, &a, origin).unwrap();
        let pb = Prepared::new(&k, &b, origin).unwrap();
        // The two x intervals end at 10 and start at 10.005; y and z overlap.
        // Their least boundary distance is therefore 10.005 - 10 = 0.005 mm.
        let (lower, _, _, done) = bracket(&k, &mut a, &pa, &mut b, &pb, 0.00346, 999, &|lo, _| {
            lo > 0.00346
        })
        .unwrap();
        assert!(done, "the pair limit was reached");
        assert!((lower - 0.005).abs() < 1e-9, "lower={lower}");
        assert_eq!(
            meets(&k, &mut a, &mut b, 0.00346).unwrap().verdict,
            Verdict::No
        );
    }

    #[test]
    fn a_trim_part_on_a_diagonal_arc_clears_a_rectangle_its_box_meets() {
        // a sixteenth of a quarter circle of radius 2 about 45 degrees, as the rational
        // quadratic's control points: its box's outer corner stands about 0.1 off the arc
        let (t0, t1) = (
            std::f64::consts::FRAC_PI_4,
            std::f64::consts::FRAC_PI_4 + std::f64::consts::FRAC_PI_2 / 16.0,
        );
        let tm = 0.5 * (t0 + t1);
        let r = 2.0;
        let mid = r / det::cos(0.5 * (t1 - t0));
        let pts = vec![
            [r * det::cos(t0), r * det::sin(t0)],
            [mid * det::cos(tm), mid * det::sin(tm)],
            [r * det::cos(t1), r * det::sin(t1)],
        ];
        let (lo, hi) =
            pts.iter()
                .fold(([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]), |(l, h), p| {
                    (
                        [l[0].min(p[0]), l[1].min(p[1])],
                        [h[0].max(p[0]), h[1].max(p[1])],
                    )
                });
        let part = TrimPart {
            bounds: [lo[0], hi[0], lo[1], hi[1]],
            pts,
            widen: 0.0,
        };
        // a small square in the box's outer corner, 0.05 outside the circle
        let corner = [hi[0] - 0.01, hi[0], hi[1] - 0.01, hi[1]];
        assert!((det::hypot(hi[0], hi[1]) - r) > 0.05);
        assert!(!part.may_meet(corner));
        // and one on the arc still meets it
        let on = [
            r * det::cos(tm) - 0.005,
            r * det::cos(tm) + 0.005,
            r * det::sin(tm) - 0.005,
            r * det::sin(tm) + 0.005,
        ];
        assert!(part.may_meet(on));
    }

    #[test]
    fn contact_coaxial_cylinders_close_the_lower_bound_before_the_pair_limit() {
        use crate::primitive::api_primitives::create_cylinder;
        // a pin of radius r a gap inside a cylinder (#34448): each cap's plane runs on past
        // its circle into the other's wall, and the two walls run beside each other all round
        for (r, gap, tol) in [(2.0, 0.1, 0.0085), (32.0, 0.6, 0.029)] {
            let mut k = Kernel::default();
            let mut a = create_cylinder(&mut k, Point3::new(0.0, 0.0, 1.0), r, 15.0).unwrap();
            let mut b = create_cylinder(&mut k, Point3::new(0.0, 0.0, 0.0), r + gap, 17.0).unwrap();
            let origin = common_origin(&k, &a, &b).unwrap();
            let pa = Prepared::new(&k, &a, origin).unwrap();
            let pb = Prepared::new(&k, &b, origin).unwrap();
            let (lower, upper, _, done) =
                bracket(&k, &mut a, &pa, &mut b, &pb, tol, 1 << 15, &|lo, up| {
                    up <= tol || lo > tol
                })
                .unwrap();
            assert!(
                done,
                "r={r}: the pair limit was reached at [{lower}, {upper}]"
            );
            assert!(
                lower > tol && lower <= gap && upper < gap + 1e-9,
                "r={r}: [{lower}, {upper}]"
            );
            // the boundaries are apart and the cylinder encloses the pin: they meet
            assert_eq!(
                meets(&k, &mut a, &mut b, tol).unwrap().verdict,
                Verdict::Yes
            );
        }
    }
}
