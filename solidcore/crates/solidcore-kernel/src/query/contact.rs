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
//!   and its centre classifies outside the face) is dropped: a face's hole is no material. One that
//!   a trim crosses is cut back to the trim ([`cells::trimmed_hull`]), or a pin in a hole would be as near
//!   the plane over the hole as the plane's pieces are large. Two hulls are parted along their
//!   normals, the witness's direction and Gilbert's ([`gap_between`]); a cylinder, a cone or a
//!   sphere also by its closed-form distance ([`round_gap`]), whole.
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
//! or not decided is no answer. If the bracket still straddles `tol` after the first
//! [`FIRST_CONTACT_PAIRS`], a radial gap between the entire bodies, solids or open surfaces,
//! can prove separation (a pin in a through bore). Where it does not, the bracket is refined up to [`MAX_CONTACT_PAIRS`];
//! still straddling there, the answer is [`Verdict::Undecided`] with the bracket.
//!
//! [`meets`] first looks on the faces near the other body alone ([`met_near_the_other`]): a
//! witness found there is one of the whole bodies.
//!
//! Deviations: none (no upstream counterpart). No recursion: the pairs wait on a heap.

use crate::blend::fillet_section::interval::Ivl;
use crate::math::det;
use cad_geom::affine::{recenter_pair, translated_point, Matrix};
use cad_geom::interval::{round_down, round_up, Interval};
use cad_geom::Aabb3;
use std::cell::Cell;
use std::cmp::Ordering;
use std::collections::{BTreeMap, BinaryHeap};
use std::rc::Rc;
use std::sync::Arc;

use crate::curve::curve::{Curve, CurveKind};
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::certified::{gamma, Verdict};
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::geom::tol::{brep_zone_tol_3d, SmallTopoType};
use crate::geom::vector2d::Point2;
use crate::intersect::point_class::{PointClassType, PointClassification};
use crate::kernel::Kernel;
use crate::mass::integrator::properties::{no_unsure_region, region_material};
use crate::math::{Point3, Transform, Vec3};
use crate::offset::construction::bernstein::Binomials;
use crate::query::api_queries::{
    brep_ray_box, curve_closest_point, edge_closest_point, face_bounding_box, face_classify_uv,
    surface_closest_point,
};
use crate::query::brep::{BrepClassifier, BrepQuery};
use crate::query::distance_bound::{plane_distance_lower_bound, BezierPatches, Piece};
use crate::query::planar_disjoint::planar_interiors_disjoint;
use crate::surface::distance_bound::Hull;
use crate::surface::implicit::{AnalyticSupport, Implicit};
use crate::surface::plane::Plane;
use crate::surface::procedural_blend::NetScope;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::brep::p1::regions;
use crate::topology::brep::p2::{is_manifold_solid, ArenaNotifyState};
use crate::topology::brep::p3::brep_copy;
use crate::topology::brep::p5::transform_with_notifications;
use crate::topology::face::p2::faceuses;
use crate::topology::{edge, edgeuse::p1 as eu1, loopuse, Brep, EdgeuseId, FaceId, ShellId};
use crate::{EntityRef, Result, SolidError};

mod cells;
use cells::{below, cells_of, gap_between, out_of_true, reach_of, round_about, round_gap};
use cells::{FaceCell, PlacedCell, Side, Stand};

const OP: &str = "query::contact::meets";
const SOLID_GAP: &str = "query::contact::solid_gap";

/// The most piece pairs made for a distance-reporting answer.
pub const MAX_PAIRS: usize = 1 << 16;

/// The most piece pairs [`solid_gap`] and [`placed_gap`] make. Two surfaces that run side by side and
/// have no closed form for their distance ([`round_gap`]) are parted only by pieces whose bulge is less
/// than the gap, so the pairs needed grow as the gap gets smaller. An oval pin of half axes 14 and
/// 10 mm takes 73 499 pairs at 0.005 mm from its hole and 192 499 at 0.002 mm.
const MAX_GAP_PAIRS: usize = 1 << 21;

/// The most cells of the two bodies such a search makes: they, not the pairs, take its memory, about
/// 1.7 KB each.
const MAX_GAP_CELLS: usize = 1 << 19;

/// The most piece pairs made for one contact answer: more than a distance gets, as faces
/// close beside each other need finer pieces before the clearance is decided.
pub const MAX_CONTACT_PAIRS: usize = 1 << 18;

/// The pairs [`meets_prepared`] walks before it tries the radial gap.
const FIRST_CONTACT_PAIRS: usize = 1 << 9;

/// The pairs [`meets_prepared`] walks before it takes the radial gap for the answer where a point
/// of one body can't be placed in or out of the other.
const CONTACT_PAIRS_BEFORE_GAP: usize = 1 << 12;

/// The pairs [`solid_gap`]'s search makes before it looks for a point of one body well inside the
/// other.
const PAIRS_BEFORE_A_LOOK_INSIDE: usize = 1 << 12;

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

/// A reported gap and its two witness points in the caller's coordinates.
#[non_exhaustive]
pub struct PlacedGap {
    distance: f64,
    error: f64,
    witness: [[f64; 3]; 2],
}

impl PlacedGap {
    /// Distance, absolute error allowance, and the two world-space witnesses.
    pub const fn into_parts(self) -> (f64, f64, [[f64; 3]; 2]) {
        (self.distance, self.error, self.witness)
    }
}

/// The common local frame and rounding allowance for a placed gap query.
#[non_exhaustive]
pub struct GapPlacement {
    frames: [Matrix; 2],
    width: f64,
    cutoff: f64,
    origin: [f64; 3],
    rounding: f64,
    precision: f64,
    world_cutoff: f64,
    /// The width settled for after so many steps of the search.
    settle: Option<(f64, usize)>,
}

impl GapPlacement {
    /// Prepare a gap query at the given world precision and cutoff.
    ///
    /// # Errors
    /// Invalid frames, a non-positive or non-finite precision, or an invalid cutoff.
    pub fn new(a: &Matrix, b: &Matrix, precision: f64, cutoff: f64) -> Result<Self> {
        if !(precision.is_finite() && precision > 0.0 && cutoff >= 0.0) {
            return Err(SolidError::invalid_input(
                SOLID_GAP,
                "invalid precision or cutoff",
            ));
        }
        let (frames, rounding) = recenter_pair(a, b)
            .map_err(|_| SolidError::invalid_input(SOLID_GAP, "invalid placements"))?;
        let width = if rounding == 0.0 {
            precision
        } else {
            round_down(precision - 2.0 * rounding)
        };
        let [x, y, z, _] = a[3];
        Ok(Self {
            frames,
            width,
            cutoff: if rounding > 0.0 && cutoff.is_finite() {
                round_up(cutoff + rounding)
            } else {
                cutoff
            },
            origin: [x, y, z],
            rounding,
            precision,
            world_cutoff: cutoff,
            settle: None,
        })
    }

    /// Settle for a gap known to `width` once the search has taken `steps` steps and not reached
    /// the precision. The answer still states the error it has. A width under the precision is
    /// taken as that.
    #[must_use]
    pub fn settling_for(mut self, width: f64, steps: usize) -> Self {
        self.settle = width
            .is_finite()
            .then_some((width.max(self.precision), steps));
        self
    }

    /// The widest gap an answer may have: the precision, or the width settled for.
    fn widest(&self) -> f64 {
        self.settle.map_or(self.precision, |(width, _)| width)
    }

    /// Whether the width is settled for from the first step.
    pub fn settles_at_once(&self) -> bool {
        self.settle.is_some_and(|(_, steps)| steps == 0)
    }

    /// The largest witness distance that is within the cutoff, for coordinates up to `scale`.
    fn witness_limit(&self, scale: f64) -> f64 {
        // At the inclusive cutoff include the error allowance of distance_up. The
        // coordinate sum and the distance each contribute at most six times scale,
        // multiplied by gamma(5). Gamma(64) covers those terms and their rounding.
        if self.cutoff.is_finite() {
            round_up(self.cutoff + (gamma(64) * scale).min(self.width * 0.125))
        } else {
            self.cutoff
        }
    }

    /// Whether the search may stop at `bound` after `steps` steps.
    fn settled(&self, bound: Interval, steps: usize) -> bool {
        self.precise(bound)
            || self
                .settle
                .is_some_and(|(width, after)| steps >= after && narrow(bound, width))
    }

    /// The two body placements, relative to the first translation.
    pub const fn frames(&self) -> [Matrix; 2] {
        self.frames
    }

    /// Whether a local certificate can reach the requested world precision.
    /// The box test can still prove separation when it cannot.
    pub fn can_measure(&self) -> bool {
        self.width > 0.0
    }

    fn world_lower(&self, lower: f64) -> f64 {
        if self.rounding == 0.0 {
            lower
        } else {
            Interval::point(lower)
                .sub(Interval::point(self.rounding))
                .lo
        }
    }

    fn world_bounds(&self, lower: f64, upper: f64) -> Interval {
        let hi = if self.rounding == 0.0 {
            upper
        } else {
            Interval::point(upper)
                .add(Interval::point(self.rounding))
                .hi
        };
        Interval {
            lo: self.world_lower(lower),
            hi,
        }
    }

    fn precise(&self, bound: Interval) -> bool {
        narrow(bound, self.precision)
    }

    /// Whether the placed boxes, each widened for its body's tolerance, prove
    /// that the gap exceeds the cutoff.
    ///
    /// # Errors
    /// An invalid transformed box.
    pub fn boxes_apart(&self, a: (Aabb3, f64), b: (Aabb3, f64)) -> Result<bool> {
        let placed = |(bb, tolerance): (Aabb3, f64), frame: &Matrix| -> Result<Aabb3> {
            let bb = bb.inflated_outward(2.0 * tolerance);
            let (lo, hi) = Transform { m: *frame }.transformed_box(
                Point3::new(bb.min.x, bb.min.y, bb.min.z),
                Point3::new(bb.max.x, bb.max.y, bb.max.z),
            );
            let (min, max) = (lo.to_array().into(), hi.to_array().into());
            let bb = Aabb3 { min, max };
            if bb.is_empty() || !(bb.min.is_finite() && bb.max.is_finite()) {
                return Err(SolidError::invalid_input(SOLID_GAP, "invalid gap box"));
            }
            Ok(bb)
        };
        Ok(self.world_cutoff.is_finite()
            && !placed(a, &self.frames[0])?
                .inflated_outward(self.world_cutoff)
                .meets(&placed(b, &self.frames[1])?.inflated_outward(self.rounding)))
    }

    /// Read the local gap at the world cutoff and restore its world witness points.
    /// A gap straddling the cutoff within the rounding allowance is reported at the cutoff.
    ///
    /// # Errors
    /// Returns the bracket when the gap remains undecided at the requested precision.
    pub fn answer(&self, gap: Contact) -> std::result::Result<Option<PlacedGap>, [f64; 2]> {
        if gap.verdict == Verdict::No {
            return Ok(None);
        }
        let bound = self.world_bounds(gap.lower, gap.upper);
        if bound.lo > self.world_cutoff {
            return Ok(None);
        }
        let Some(at) = gap
            .witness
            .filter(|_| gap.verdict == Verdict::Yes && narrow(bound, self.widest()))
        else {
            return Err([bound.lo, bound.hi]);
        };
        let distance = if bound.lo <= 0.0 && bound.hi <= self.precision {
            0.0
        } else {
            bound.hi.min(self.world_cutoff)
        };
        let witness = at.map(|point| translated_point(point.to_array(), self.origin));
        if witness
            .iter()
            .flatten()
            .any(|coordinate| !coordinate.is_finite())
        {
            return Err([bound.lo, bound.hi]);
        }
        // TwoSum recovers the rounding of each translated coordinate. Include
        // the two displacements so the world witnesses meet the same precision
        // as the distance.
        let coordinate_error = |local: f64, origin: f64, world: f64| {
            let recovered = world - local;
            ((local - (world - recovered)) + (origin - recovered)).abs()
        };
        let displacement = |p: Point3, world: [f64; 3]| {
            let [px, py, pz] = p.to_array();
            let [ox, oy, oz] = self.origin;
            let [wx, wy, wz] = world;
            cad_geom::interval::norm3_upper([
                coordinate_error(px, ox, wx),
                coordinate_error(py, oy, wy),
                coordinate_error(pz, oz, wz),
            ])
        };
        let [a, b] = [
            displacement(at[0], witness[0]),
            displacement(at[1], witness[1]),
        ];
        let error =
            round_up((distance - bound.lo.max(0.0)).max(bound.hi - distance) + round_up(a + b));
        // (a width that was settled for bounds the bracket, not the rounding of the points too)
        if error <= self.precision || self.settle.is_some() {
            Ok(Some(PlacedGap {
                distance,
                error,
                witness,
            }))
        } else {
            Err([bound.lo, bound.hi])
        }
    }
}

/// Whether a bound is at most `width` wide.
fn narrow(bound: Interval, width: f64) -> bool {
    bound.is_finite() && round_up(bound.hi - bound.lo) <= width
}

/// A face's pieces and what decides whether a piece is on it.
struct FacePieces {
    face: FaceId,
    surface: Surface,
    /// Its form's certified distance from its definition, lost from every bound.
    slack: f64,
    pieces: Vec<Piece>,
    /// The decomposition reused for the many interior-point bounds in a depth query.
    depth_patches: Option<BezierPatches>,
    /// The parts of its own UV trim curves; `None` when a trim curve or its box is missing
    /// (then no piece is dropped).
    trims: Option<Vec<Arc<TrimPart>>>,
    planar_box: Option<([f64; 3], [f64; 3])>,
    /// The cylinder, cone or sphere the face lies on, about the common point.
    round: Option<Implicit>,
    binomials: Arc<Binomials>,
}

/// A body made ready for contact tests: its faces' pieces about a common point.
pub struct Prepared {
    origin: Point3,
    /// The longest side of its pieces' box about `origin`, taken twice.
    size: f64,
    faces: Vec<FacePieces>,
}

/// Which cell of a pair to split so that its bound rises.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Split {
    A,
    B,
    /// Whichever is larger.
    Larger,
}

/// A pair of pieces, one of each body, with its lower bound.
struct Pair {
    lower: f64,
    split: Split,
    a: (usize, Rc<PlacedCell>),
    b: (usize, Rc<PlacedCell>),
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
    Ok(box_pair_origin(body_box(k, a)?, body_box(k, b)?))
}

fn box_pair_origin((al, ah): (Point3, Point3), (bl, bh): (Point3, Point3)) -> Point3 {
    let mid = |x: f64, y: f64, z: f64, w: f64| 0.5 * (x.min(z) + y.max(w));
    Point3::new(
        mid(al.x, ah.x, bl.x, bh.x),
        mid(al.y, ah.y, bl.y, bh.y),
        mid(al.z, ah.z, bl.z, bh.z),
    )
}

/// The parts each Bézier segment of a trim curve is cut into for its boxes: a rectangle
/// that no part's box meets is proved clear of the curve.
const TRIM_PARTS: usize = 16;

/// A part of a UV trim curve: the box `[u0, u1, v0, v1]` it lies in, the points whose hull,
/// each coordinate widened by `widen`, holds it too.
#[derive(Debug, Clone, Default)]
struct TrimPart {
    bounds: [f64; 4],
    pts: Vec<[f64; 2]>,
    widen: f64,
    /// Its homogeneous control points and the error each coordinate may carry; none for a part
    /// known by its box alone.
    net: Vec<[f64; 3]>,
    err: f64,
}

impl TrimPart {
    /// The part of the homogeneous control points `net`, every coordinate within `err`. `size` and
    /// `wmin` are the largest coordinate and the least weight of the curve it is cut from
    /// ([`net_size`]).
    fn of(net: Vec<[f64; 3]>, err: f64, (size, wmin): (f64, f64)) -> Self {
        let pts: Vec<[f64; 2]> = net.iter().map(|q| [q[0] / q[2], q[1] / q[2]]).collect();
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
        Self {
            bounds: [lo[0] - widen, hi[0] + widen, lo[1] - widen, hi[1] + widen],
            pts,
            widen,
            net,
            err,
        }
    }

    /// The longer side of its box.
    fn size(&self) -> f64 {
        let [u0, u1, v0, v1] = self.bounds;
        (u1 - u0).max(v1 - v0)
    }

    /// Its two halves, whose hulls stand off the curve by a quarter as much; `None` for a straight
    /// part, which is its hull, and for one no wider than its error.
    fn halves(&self) -> Option<[Self; 2]> {
        if self.net.len() < 3 || self.size() <= 16.0 * self.widen {
            return None;
        }
        let of = net_size(&self.net);
        let err = self.err + gamma(3 * self.net.len()) * of.0;
        let (left, right) = split_net(&self.net, 0.5);
        Some([Self::of(left, err, of), Self::of(right, err, of)])
    }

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

    /// Points whose hull, widened as the part's is, holds what the part's hull has in the rectangle
    /// `[u0, u1, v0, v1]`: those of its triangles, each cut to the rectangle. All of the part's own
    /// points where there are more than a cubic's.
    fn within(&self, [u0, u1, v0, v1]: [f64; 4]) -> Vec<[f64; 2]> {
        let n = self.pts.len();
        if n > 4 {
            return self.pts.clone();
        }
        let size = self
            .bounds
            .iter()
            .chain(&[u0, u1, v0, v1])
            .fold(0.0_f64, |m, x| m.max(x.abs()));
        let room = self.widen + gamma(16) * size;
        let mut out = Vec::new();
        // (four points' hull is that of their four triangles, each without one of them)
        for skip in 0..if n == 4 { 4 } else { 1 } {
            let mut corners: Vec<[f64; 2]> = self
                .pts
                .iter()
                .enumerate()
                .filter(|(i, _)| n < 4 || *i != skip)
                .map(|(_, p)| *p)
                .collect();
            for (d, most) in [
                ([1.0, 0.0], u1),
                ([-1.0, 0.0], -u0),
                ([0.0, 1.0], v1),
                ([0.0, -1.0], -v0),
            ] {
                corners = below(&corners, |x| d[0] * x[0] + d[1] * x[1], most + room);
            }
            out.extend(corners);
        }
        out
    }
}

/// The NURBS form of a UV trim curve, where it has one.
fn trim_nurb(c: &Curve) -> Option<&crate::nurbs::crv_basic::Curve> {
    match c.kind() {
        CurveKind::BSpline(x) => x.gw_nurb(),
        CurveKind::Ellipse(x) => x.base().gw_nurb(),
        CurveKind::Hyperbola(x) => x.base().gw_nurb(),
        CurveKind::Parabola(x) => x.base().gw_nurb(),
        CurveKind::Line(x) => x.base().gw_nurb(),
        _ => None,
    }
}

/// The homogeneous control points of each Bézier segment of a UV trim curve's NURBS form; `None`
/// for a curve without one, or with weights that are not positive (no hull).
pub fn trim_segments(c: &Curve) -> Result<Option<Vec<Vec<[f64; 3]>>>> {
    match trim_nurb(c) {
        Some(nurb) => nurb_segments(nurb, || Ok(())),
        None => Ok(None),
    }
}

/// The homogeneous control points of each Bézier segment of a NURBS form ([`trim_segments`]),
/// polling once per segment after the extraction's own polls.
fn nurb_segments(
    c: &crate::nurbs::crv_basic::Curve,
    poll: impl Fn() -> Result<()>,
) -> Result<Option<Vec<Vec<[f64; 3]>>>> {
    use crate::nurbs::math::NOW;
    let mut out = Vec::new();
    for seg in c.decompose_bez_with_poll(&poll)? {
        poll()?;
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
        out.push(pts);
    }
    Ok(Some(out))
}

/// The boxes, `[u0, u1, v0, v1]`, of a UV trim curve's NURBS form. An axis-aligned line
/// needs one box. Other Bézier segments are cut in [`TRIM_PARTS`] by de Casteljau on
/// their homogeneous points. Each part's box holds its Euclidean control points and
/// includes subdivision rounding. A form without positive weights has no bound here.
fn nurb_parts(
    c: &crate::nurbs::crv_basic::Curve,
    poll: impl Fn() -> Result<()>,
) -> Result<Option<Vec<TrimPart>>> {
    let Some(segments) = nurb_segments(c, &poll)? else {
        return Ok(None);
    };
    segment_parts(segments, &poll).map(Some)
}

/// The largest coordinate of homogeneous control points, and their least weight.
fn net_size(net: &[[f64; 3]]) -> (f64, f64) {
    (
        net.iter().flatten().fold(0.0_f64, |m, v| m.max(v.abs())),
        net.iter().fold(f64::INFINITY, |m, q| m.min(q[2])),
    )
}

/// The control points of a Bézier segment's parts before and after `t`: de Casteljau on its
/// homogeneous points.
fn split_net(points: &[[f64; 3]], t: f64) -> (Vec<[f64; 3]>, Vec<[f64; 3]>) {
    let mut level = points.to_vec();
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
}

/// The boxes, `[u0, u1, v0, v1]`, of Bézier segments' homogeneous points ([`nurb_parts`]),
/// with the parts they box, polling once per box.
fn segment_parts(
    segments: Vec<Vec<[f64; 3]>>,
    poll: impl Fn() -> Result<()>,
) -> Result<Vec<TrimPart>> {
    let mut out = Vec::new();
    for pts in segments {
        let (size, wmin) = net_size(&pts);
        let degree = pts.len().saturating_sub(1);
        let parts = match pts.as_slice() {
            [[ax, ay, aw], [bx, by, bw]] if aw == bw && (ax == bx || ay == by) => 1,
            _ => TRIM_PARTS,
        };
        // At most `parts` levels of convex combinations: their rounding, of the size.
        let err = gamma(3 * degree * parts + 3) * size;
        let mut rest = pts;
        for i in 0..parts {
            poll()?;
            let t = 1.0 / (parts - i) as f64;
            let (part, next) = if i + 1 == parts {
                (rest.clone(), Vec::new())
            } else {
                split_net(&rest, t)
            };
            rest = next;
            out.push(TrimPart::of(part, err, (size, wmin)));
        }
    }
    Ok(out)
}

/// The boxes of face `f`'s own UV trim curves (each its NURBS form's parts,
/// [`nurb_parts`], or the curve's whole box where it has none); `None` where a trim curve or
/// its box is missing.
pub(crate) fn trim_boxes(k: &Kernel, b: &Brep, f: FaceId) -> Result<Option<Vec<[f64; 4]>>> {
    Ok(trim_parts(k, b, f, false, || Ok(()))?
        .map(|parts| parts.into_iter().map(|p| p.bounds).collect()))
}

/// The parts of face `f`'s own UV trim curves, as [`trim_boxes`] boxes them; for a proof that a
/// piece is off its face (`certified`) with certified boxes, `None` where a curve has none. Polls
/// as it goes.
fn trim_parts(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    certified: bool,
    poll: impl Fn() -> Result<()>,
) -> Result<Option<Vec<TrimPart>>> {
    let Some(fu) = b.face(f)?.faceuse else {
        return Ok(None);
    };
    let mut out = Vec::new();
    for lu in eu1::faceuse_loopuses(b, fu, false, None)? {
        poll()?;
        for eu in loopuse::edgeuses(b, lu, None, None)? {
            poll()?;
            // its own, or its mate's on the face's other side (the same face's parameters)
            let Some(c) = eu1::uv_trim_curve(b, eu)?.0 else {
                return Ok(None);
            };
            if let Some(n) = trim_nurb(c) {
                if let Some(parts) = nurb_parts(n, &poll)? {
                    out.extend(parts);
                    continue;
                }
            }
            let interval: Extent1d = c.natural_interval();
            let bounds = if certified {
                c.certified_bounding_box(k, &interval)?
            } else {
                c.calculate_bounding_box(
                    k,
                    &interval,
                    crate::nurbs::b_spline_curve::BoundingBoxRequest {
                        normal: true,
                        ..Default::default()
                    },
                    true,
                )?
                .normal
            };
            let Some(e) = bounds else {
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
                ..TrimPart::default()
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
    poll: impl Fn() -> Result<()>,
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
            poll()?;
            let Some(c) = eu1::uv_trim_curve(b, eu)?.0 else {
                return Ok(None);
            };
            // UV NURBS carry the 2D NOZ sentinel, so the 3D hull helper cannot
            // read them. Their positive-weight Euclidean control points still
            // enclose the curve; divide each coordinate outward before mapping.
            let points = if let Some(net) = c.b_spline_base().and_then(|base| base.gw_nurb()) {
                let mut points = Vec::new();
                for (i, q) in net.cpts().iter().enumerate() {
                    if i % 64 == 0 {
                        poll()?;
                    }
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
            for (i, (u, v)) in points.into_iter().enumerate() {
                if i % 64 == 0 {
                    poll()?;
                }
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
        Self::prepare(k, b, origin, false, None)
    }

    fn for_depth(k: &Kernel, b: &Brep, origin: Point3) -> Result<Self> {
        Self::prepare(k, b, origin, true, Some("query::contact::penetration"))
    }

    fn prepare(
        k: &Kernel,
        b: &Brep,
        origin: Point3,
        keep_patches: bool,
        poll_op: Option<&'static str>,
    ) -> Result<Self> {
        let poll = || {
            if let Some(op) = poll_op {
                k.check_cancelled(op)?;
            }
            Ok(())
        };
        let mut faces = Vec::new();
        let binomials = Arc::new(Binomials::new());
        for &f in b.face_list() {
            poll()?;
            let face = b.face(f)?;
            let surface = face
                .surface
                .as_ref()
                .ok_or_else(|| SolidError::invalid_input(OP, "a face without a surface"))?
                .clone();
            let patches = BezierPatches::of_with_poll(k, &surface, poll)?;
            let (pieces, slack) =
                patches.pieces_about_with_poll(Some(&face.uv_domain), origin, poll)?;
            let trims = trim_parts(k, b, f, true, poll)?
                .map(|parts| parts.into_iter().map(Arc::new).collect());
            let planar_box = if keep_patches {
                None
            } else {
                planar_trim_box(b, f, &surface, origin, poll)?
            };
            faces.push(FacePieces {
                planar_box,
                round: round_about(&surface, origin),
                binomials: Arc::clone(&binomials),
                face: f,
                surface,
                slack,
                pieces,
                depth_patches: keep_patches.then_some(patches),
                trims,
            });
        }
        if faces.is_empty() {
            return Err(SolidError::invalid_input(OP, "a body without faces"));
        }
        let mut size = 0.0_f64;
        for piece in faces.iter().flat_map(|f: &FacePieces| &f.pieces) {
            let hull = piece.hull()?;
            size = hull
                .lo
                .iter()
                .chain(&hull.hi)
                .fold(size, |m, x| m.max(2.0 * x.abs()));
        }
        Ok(Self {
            origin,
            size,
            faces,
        })
    }

    /// Keep only the faces `keep` names, by their place; the others, with their places, are
    /// returned for [`Self::put_back`].
    fn set_aside(&mut self, keep: &[bool]) -> Vec<(usize, FacePieces)> {
        let (kept, aside): (Vec<_>, Vec<_>) = std::mem::take(&mut self.faces)
            .into_iter()
            .enumerate()
            .partition(|(i, _)| keep.get(*i).copied().unwrap_or(true));
        self.faces = kept.into_iter().map(|(_, f)| f).collect();
        aside
    }

    /// Put the faces [`Self::set_aside`] returned back in their places.
    fn put_back(&mut self, aside: Vec<(usize, FacePieces)>) {
        let mut kept = std::mem::take(&mut self.faces).into_iter();
        for (place, face) in aside {
            let before = place.saturating_sub(self.faces.len());
            self.faces.extend(kept.by_ref().take(before));
            self.faces.push(face);
        }
        self.faces.extend(kept);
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
///
/// Where a cell lies on a cylinder, a cone or a sphere, the other's distance from that surface bounds
/// the pair too ([`round_gap`]), however large the first cell is: the other one is then split.
fn pair_lower(
    (a, on_a): (&PlacedCell, Option<&Implicit>),
    (b, on_b): (&PlacedCell, Option<&Implicit>),
    slack: f64,
    axis: Option<[f64; 3]>,
) -> (f64, Split) {
    let by_box = boxes_apart(a.bounds, b.bounds);
    // Along each piece's normal too: where two curved faces run beside each other (a pin in
    // its bore), the hulls' extents along it close in on the gap quadratically as the pieces
    // shrink, where the boxes, tilted against the surfaces, close in only linearly. Any
    // direction bounds the distance, so the normals need not be exact.
    let by_normals =
        gap_along(&a.hull, &b.hull, a.normal).max(gap_along(&a.hull, &b.hull, b.normal));
    let by_axis = axis.map_or(0.0, |u| gap_along(&a.hull, &b.hull, u));
    let by_hulls = by_box
        .max(by_normals)
        .max(by_axis)
        .max(gap_between(&a.hull, &b.hull));
    let from_a = round_gap(on_a, a, on_b, b);
    let from_b = round_gap(on_b, b, on_a, a);
    let split = if from_a.max(from_b) <= by_hulls {
        Split::Larger
    } else if from_a >= from_b {
        Split::B
    } else {
        Split::A
    };
    ((by_hulls.max(from_a).max(from_b) - slack).max(0.0), split)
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

/// The gap between two hulls along the direction `u` (any length), rounded down:
/// a lower bound of their distance; 0 for a direction not finite and nonzero.
fn gap_along(a: &Hull, b: &Hull, u: [f64; 3]) -> f64 {
    extents_apart(a.extent_along(u), b.extent_along(u), u)
}

/// The gap between two ranges of `x . u`, over the length of `u`, rounded down; 0 for a direction
/// not finite and nonzero.
fn extents_apart((a0, a1): (f64, f64), (b0, b1): (f64, f64), u: [f64; 3]) -> f64 {
    let square = u[0] * u[0] + u[1] * u[1] + u[2] * u[2];
    let len = if square >= SQUARES_ROUND_BY_SHARE {
        square.sqrt() * (1.0 + gamma(4))
    } else {
        cad_geom::interval::norm3_upper(u)
    };
    if !(len > 0.0 && len.is_finite()) {
        return 0.0;
    }
    let gap = (b0 - a1).max(a0 - b1).max(0.0);
    // (the difference rounded down by gamma_1 of its terms, then over the length)
    let gap = (gap - gamma(1) * (a0.abs() + a1.abs() + b0.abs() + b1.abs())).max(0.0);
    gap / len * (1.0 - gamma(2))
}

/// The distance of two boxes, each its low and high corner, rounded down: the length of their
/// gaps along the three axes, or the largest of the gaps (no more than the distance) where the
/// squares do not round by a share of themselves, past the largest number or below
/// [`SQUARES_ROUND_BY_SHARE`].
pub fn boxes_apart((al, ah): ([f64; 3], [f64; 3]), (bl, bh): ([f64; 3], [f64; 3])) -> f64 {
    let mut sum = 0.0_f64;
    let mut widest = 0.0_f64;
    for (((&x0, &x1), &y0), &y1) in al.iter().zip(&ah).zip(&bl).zip(&bh) {
        let gap = (y0 - x1).max(x0 - y1).max(0.0);
        // (the difference rounded up by at most gamma_1 of its terms)
        let gap = (gap - gamma(1) * (x0.abs() + x1.abs() + y0.abs() + y1.abs())).max(0.0);
        widest = widest.max(gap);
        sum += gap * gap;
    }
    if sum.is_finite() && sum >= SQUARES_ROUND_BY_SHARE {
        sum.sqrt() * (1.0 - gamma(5))
    } else {
        widest
    }
}

/// The least sum of squares whose terms' underflow is within the sum's own rounding: a square
/// below the least normal number rounds by up to half the smallest positive one, far less than
/// a rounding of a sum this large.
const SQUARES_ROUND_BY_SHARE: f64 = f64::MIN_POSITIVE / f64::EPSILON;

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

/// A point of body `b` for face `fp` at `uv`: evaluate the surface at a decisively
/// interior point or project a boundary classification onto the permitted trim or edge.
fn on_face(
    k: &Kernel,
    b: &mut Brep,
    fp: &FacePieces,
    uv: Point2,
    projection: Projection,
) -> Result<Option<Point3>> {
    match face_classify_uv(k, b, fp.face, uv) {
        Ok(PointClassType::Face) => Ok(Some(fp.surface.evaluate_point(k, uv)?)),
        Ok(PointClassType::Edge | PointClassType::Vertex)
            if matches!(projection, Projection::ToTrim | Projection::ToPlanarTrim) =>
        {
            nearest_trim_point(k, b, fp, uv)
        }
        Ok(PointClassType::Edge | PointClassType::Vertex)
            if matches!(projection, Projection::AtTrim) =>
        {
            let x = fp.surface.evaluate_point(k, uv)?;
            nearest_edge_point(k, b, fp.face, x)
        }
        Err(e) if e.is_cancelled() => Err(e),
        _ => Ok(None),
    }
}

/// Lift a point of the face's own trimming curve. The parameter-space foot
/// chooses the seed. Evaluating the face at that foot gives the boundary witness.
fn nearest_trim_point(
    k: &Kernel,
    b: &mut Brep,
    fp: &FacePieces,
    uv: Point2,
) -> Result<Option<Point3>> {
    if matches!(fp.surface.kind(), SurfaceKind::Plane(_)) {
        k.check_cancelled(SOLID_GAP)?;
        match prepare_planar_trims(k, b, fp.face) {
            Err(error) if error.is_cancelled() => return Err(error),
            Err(_) => return Ok(None),
            Ok(()) => {}
        }
    }
    let Some(fu) = b.face(fp.face)?.faceuse else {
        return Ok(None);
    };
    let seed = fp.surface.evaluate_point(k, uv)?;
    let mut best = None;
    let mut nearest = f64::INFINITY;
    for lu in eu1::faceuse_loopuses(b, fu, false, None)? {
        for eu in loopuse::edgeuses(b, lu, None, None)? {
            k.check_cancelled(SOLID_GAP)?;
            let Some(trim) = eu1::uv_trim_curve(b, eu)?.0 else {
                continue;
            };
            let foot = match curve_closest_point(k, trim, Point3::new(uv.x, uv.y, 0.0)) {
                Ok(foot) => foot.closest.point,
                Err(e) if e.is_cancelled() => return Err(e),
                Err(_) => continue,
            };
            let point = fp.surface.evaluate_point(k, Point2::new(foot.x, foot.y))?;
            let distance = distance_up(seed, point);
            if distance < nearest {
                nearest = distance;
                best = Some(point);
            }
        }
    }
    Ok(best)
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
            k.check_cancelled(OP)?;
            let Some(e) = b.edgeuse(eu)?.edge else {
                continue;
            };
            let c = match edge_closest_point(k, b, e, x) {
                Ok(c) => c,
                Err(e) if e.is_cancelled() => return Err(e),
                Err(_) => continue,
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

#[derive(Clone, Copy)]
enum Projection {
    Interior,
    AtTrim,
    ToPlanarTrim,
    ToTrim,
}

/// Project `x` onto `fp`'s surface and check the face. With trim projection
/// enabled, an off-face parameter seeds a witness on a trimming curve.
fn closest_on(
    k: &Kernel,
    b: &mut Brep,
    fp: &FacePieces,
    x: Point3,
    projection: Projection,
) -> Result<Option<(Point3, Point2)>> {
    let c = match surface_closest_point(k, &fp.surface, x) {
        Ok(c) => c,
        Err(e) if e.is_cancelled() => return Err(e),
        Err(_) => return Ok(None),
    };
    let Some(&uv) = c.uvs.first() else {
        return Ok(None);
    };
    let on = on_face(k, b, fp, uv, projection)?;
    let p = if on.is_none()
        && (matches!(projection, Projection::ToTrim)
            || matches!(projection, Projection::ToPlanarTrim)
                && matches!(fp.surface.kind(), SurfaceKind::Plane(_)))
    {
        k.check_cancelled(OP)?;
        nearest_trim_point(k, b, fp, uv)?
    } else {
        on
    };
    Ok(p.map(|p| (p, uv)))
}

/// How often two faces' pairs were taken for a witness since one last came nearer.
type Turns = BTreeMap<(usize, usize), u32>;

/// The bracket between `a` and `b` (as [`Prepared`]), refined until `stop` says done or the
/// pairs reach `limit`: `stop(lower, upper)`. Cancellation is checked on every iteration.
fn bracket(
    k: &Kernel,
    a: &mut Side<'_>,
    b: &mut Side<'_>,
    seed: f64,
    limit: usize,
    projection: Projection,
    initial: Option<Contact>,
    stop: &dyn Fn(f64, f64) -> bool,
) -> Result<(f64, f64, Option<[Point3; 2]>, bool)> {
    let (lower, best, done) = search(k, a, b, seed, limit, projection, initial, stop)?;
    Ok((lower, best.upper, best.witness, done))
}

/// [`bracket`] with all that is known of the nearest points.
fn search(
    k: &Kernel,
    a: &mut Side<'_>,
    b: &mut Side<'_>,
    seed: f64,
    limit: usize,
    projection: Projection,
    initial: Option<Contact>,
    stop: &dyn Fn(f64, f64) -> bool,
) -> Result<(f64, Best, bool)> {
    let mut best = Best {
        upper: initial.map_or(f64::INFINITY, |gap| gap.upper),
        witness: initial.and_then(|gap| gap.witness),
        faces: None,
        parted: false,
    };
    let (lower, done) = walk(k, a, b, seed, limit, projection, &mut best, stop)?;
    // A gap that is reported is read from the witness: the search may stop well within its width.
    if done && seed.is_infinite() && matches!(projection, Projection::ToPlanarTrim) {
        come_to_rest(k, a, b, &mut best)?;
    }
    Ok((lower.min(best.upper), best, done))
}

/// The nearest pair of points a search has found, and the faces they are on.
struct Best {
    upper: f64,
    witness: Option<[Point3; 2]>,
    faces: Option<(usize, usize)>,
    /// The two whole boundaries part along a witness's line, so neither body is in the other.
    parted: bool,
}

/// How many pairs a reported gap's search takes a last witness from.
const LAST_TURNS: usize = 16;

/// The most rounds [`come_to_rest`] moves a witness.
const ROUNDS_TO_REST: usize = 64;

/// Move the nearest points on, each to the other face's nearest, until they come no nearer.
fn come_to_rest(k: &Kernel, a: &mut Side<'_>, b: &mut Side<'_>, best: &mut Best) -> Result<()> {
    let (Some((ia, ib)), Some([mut p, _])) = (best.faces, best.witness) else {
        return Ok(());
    };
    let ((fa, _), (fb, _)) = (a.face(ia)?, b.face(ib)?);
    let slack = a.slack(fa) + b.slack(fb);
    for _ in 0..ROUNDS_TO_REST {
        k.check_cancelled(OP)?;
        let to_b = closest_on(k, b.brep, fb, b.back(p), Projection::ToTrim)?;
        let Some(q) = to_b.map(|(q, _)| b.forward(q)) else {
            break;
        };
        let to_a = closest_on(k, a.brep, fa, a.back(q), Projection::ToTrim)?;
        let Some(next) = to_a.map(|(p, _)| a.forward(p)) else {
            break;
        };
        let upper = distance_up(next, q) + slack;
        let gain = best.upper - upper;
        if gain > 0.0 {
            best.upper = upper;
            best.witness = Some([next, q]);
        }
        if gain <= 1e-12 * upper.max(1.0) {
            break;
        }
        p = next;
    }
    Ok(())
}

/// [`bracket`]'s search: the lower bound it reached, and whether `stop` was met.
fn walk(
    k: &Kernel,
    a: &mut Side<'_>,
    b: &mut Side<'_>,
    seed: f64,
    limit: usize,
    projection: Projection,
    best: &mut Best,
    stop: &dyn Fn(f64, f64) -> bool,
) -> Result<(f64, bool)> {
    let solid_gap = matches!(projection, Projection::ToPlanarTrim);
    // (a contact's tolerance is asked of every pair of pieces: its witness is part of the answer)
    let (faces_a, faces_b) = if solid_gap {
        (a.whole(), b.whole())
    } else {
        (a.pieces(k)?, b.pieces(k)?)
    };
    let axis_of = |witness: Option<[Point3; 2]>| {
        witness.map(|[p, q]: [Point3; 2]| [q.x - p.x, q.y - p.y, q.z - p.z])
    };
    // The two whole boundaries along the line of a witness: where they part there, the pairs need
    // no splitting (one plate over another, whatever holes they have).
    let parted = |witness: Option<[Point3; 2]>| {
        axis_of(witness).map_or(0.0, |u| {
            extents_apart(reach_of(&faces_a, u), reach_of(&faces_b, u), u)
        })
    };
    // Every pair of faces by their boxes: the least of their distances, and the pair whose
    // middles are nearest for a first witness.
    let mut least = f64::INFINITY;
    let mut nearest: Option<(f64, usize, usize)> = None;
    for (i, (_, sa, x)) in faces_a.iter().enumerate() {
        k.check_cancelled(OP)?;
        for (j, (_, sb, y)) in faces_b.iter().enumerate() {
            if j.trailing_zeros() == 8 {
                k.check_cancelled(OP)?;
            }
            least = least.min((boxes_apart(x.bounds, y.bounds) - sa - sb).max(0.0));
            let middles = middles_apart(x, y);
            if nearest.is_none_or(|(d, ..)| middles < d) {
                nearest = Some((middles, i, j));
            }
        }
    }
    if stop(least.min(best.upper), best.upper) {
        return Ok((least.min(best.upper), true));
    }
    // (also where the bounds settle a contact before a pair is taken for its witness)
    let first = nearest.and_then(|(_, i, j)| faces_a.get(i).zip(faces_b.get(j)));
    if let (None, Some(((ia, _, x), (ib, _, y)))) = (best.witness, first) {
        k.check_cancelled(OP)?;
        let onto = if solid_gap {
            Projection::ToTrim
        } else {
            projection
        };
        witness_from(k, (&mut *a, *ia, x), (&mut *b, *ib, y), best, onto)?;
    }
    let mut floor = 0.0_f64;
    if solid_gap {
        floor = parted(best.witness);
        best.parted = floor > 0.0;
        if stop(floor.max(least).min(best.upper), best.upper) {
            return Ok((floor.max(least).min(best.upper), true));
        }
    }
    // Pairs further apart than the answer can be are left out: `beyond` is the nearest of them.
    let far = if solid_gap {
        best.upper.min(seed)
    } else {
        f64::INFINITY
    };
    let mut beyond = f64::INFINITY;
    let mut heap = BinaryHeap::new();
    let mut made = 0_usize;
    for (ia, sa, x) in &faces_a {
        k.check_cancelled(OP)?;
        let (_, on_a) = a.face(*ia)?;
        for (ib, sb, y) in &faces_b {
            let by_box = (boxes_apart(x.bounds, y.bounds) - sa - sb).max(0.0);
            if by_box > far {
                beyond = beyond.min(by_box);
                continue;
            }
            if made >= limit {
                return Ok((floor.min(best.upper), false));
            }
            if made.trailing_zeros() >= 8 {
                k.check_cancelled(OP)?;
            }
            let (_, on_b) = b.face(*ib)?;
            let (lower, split) = pair_lower((x, on_a), (y, on_b), sa + sb, None);
            heap.push(Pair {
                lower,
                split,
                a: (*ia, Rc::clone(x)),
                b: (*ib, Rc::clone(y)),
            });
            made += 1;
        }
    }
    let mut turns = Turns::new();
    // witnesses first from every face pair whose bound is within `seed`, nearest first (the
    // pairs tie closely where two bodies lie along each other; each is visited once here). A gap
    // that has its witness takes the next ones as the pairs come up.
    let first_lower = heap
        .peek()
        .map_or(beyond, |p| p.lower.min(beyond))
        .max(floor);
    let mut first: Vec<&Pair> = if solid_gap && best.witness.is_some() {
        Vec::new()
    } else {
        heap.iter().filter(|p| p.lower <= seed).collect()
    };
    first.sort_by(|x, y| x.lower.total_cmp(&y.lower));
    for pair in first {
        k.check_cancelled(OP)?;
        let ((ia, x), (ib, y)) = (&pair.a, &pair.b);
        if pair.lower < best.upper && (!solid_gap || due(&mut turns, (*ia, *ib), seed.is_finite()))
        {
            let before = best.upper;
            witness_from(k, (&mut *a, *ia, x), (&mut *b, *ib, y), best, projection)?;
            if gained(before, best.upper, first_lower) {
                turns.remove(&(*ia, *ib));
            }
        }
        if solid_gap && stop(first_lower.min(best.upper), best.upper) {
            return Ok((first_lower.min(best.upper), true));
        }
        if stop(0.0, best.upper) {
            break;
        }
    }
    let mut measured = best.upper;
    if solid_gap {
        floor = floor.max(parted(best.witness));
        best.parted = floor > 0.0;
    }
    loop {
        k.check_cancelled(OP)?;
        let Some(mut pair) = heap.pop() else {
            // every piece proved off its face, or further apart than asked
            return Ok((beyond.min(best.upper), true));
        };
        if solid_gap && best.upper < measured {
            measured = best.upper;
            floor = floor.max(parted(best.witness));
            best.parted = floor > 0.0;
        }
        // A witness found after this pair was queued can separate its hulls without
        // subdividing them. Requeue the tightened bound so the heap still exposes the
        // global minimum; never use one pair's bound as the whole boundary's bound.
        let slack = a.slack(a.face(pair.a.0)?.0) + b.slack(b.face(pair.b.0)?.0);
        let tightened = axis_of(best.witness)
            .map_or(0.0, |u| {
                gap_along(&pair.a.1.hull, &pair.b.1.hull, u) - slack
            })
            .max(pair.lower);
        if tightened > pair.lower {
            pair.lower = tightened;
            heap.push(pair);
            continue;
        }
        let lower = pair.lower.max(floor).min(beyond).min(best.upper);
        if stop(lower, best.upper) {
            if solid_gap && seed.is_infinite() {
                // The nearest points of a gap that is reported: the pairs that could still be
                // nearer than the witness, least bound first, each have a turn.
                let mut next = Some(pair);
                for _ in 0..LAST_TURNS {
                    let Some(pair) = next.filter(|p| p.lower < best.upper) else {
                        break;
                    };
                    k.check_cancelled(OP)?;
                    let ((ia, x), (ib, y)) = (&pair.a, &pair.b);
                    witness_from(k, (&mut *a, *ia, x), (&mut *b, *ib, y), best, projection)?;
                    next = heap.pop();
                }
            }
            return Ok((lower.min(best.upper), true));
        }
        if made >= limit || (solid_gap && a.placed.saturating_add(b.placed) >= MAX_GAP_CELLS) {
            return Ok((lower, false));
        }
        let (ia, x) = &pair.a;
        let (ib, y) = &pair.b;
        // a witness from the pair's centres (none can be nearer than the pair's bound, so a
        // pair past the witness so far is skipped)
        if pair.lower < best.upper && (!solid_gap || due(&mut turns, (*ia, *ib), seed.is_finite()))
        {
            let before = best.upper;
            witness_from(k, (&mut *a, *ia, x), (&mut *b, *ib, y), best, projection)?;
            if gained(before, best.upper, lower) {
                turns.remove(&(*ia, *ib));
            }
            let lower = lower.min(best.upper);
            if solid_gap && stop(lower, best.upper) {
                return Ok((lower, true));
            }
        }
        // Split the larger piece, or the one whose size holds the bound down, unless that one is
        // much the smaller already: the other's surface may go on past its face toward it.
        let (sx, sy) = (x.size(), y.size());
        let split_a = match pair.split {
            Split::A => 8.0 * sx >= sy,
            Split::B => 8.0 * sy < sx,
            Split::Larger => sx >= sy,
        };
        let parts = if split_a {
            a.split(k, *ia, x)?
        } else {
            b.split(k, *ib, y)?
        };
        // the witness's direction, for the hulls' extents along it
        let axis = axis_of(best.witness);
        let ((_, on_a), (_, on_b)) = (a.face(*ia)?, b.face(*ib)?);
        for q in parts {
            let (qa, qb) = if split_a {
                (q, Rc::clone(y))
            } else {
                (Rc::clone(x), q)
            };
            let (lower, split) = pair_lower((&qa, on_a), (&qb, on_b), slack, axis);
            heap.push(Pair {
                lower: lower.max(pair.lower),
                split,
                a: (*ia, qa),
                b: (*ib, qb),
            });
            made += 1;
        }
    }
}

/// How far apart the middles of two cells' boxes are: which pair a first witness is taken from.
fn middles_apart(x: &PlacedCell, y: &PlacedCell) -> f64 {
    let ((xl, xh), (yl, yh)) = (x.bounds, y.bounds);
    xl.iter()
        .zip(&xh)
        .zip(yl.iter().zip(&yh))
        .map(|((a, b), (c, d))| {
            let gap = 0.5 * ((a + b) - (c + d));
            gap * gap
        })
        .sum()
}

/// Whether a witness that brought the upper bound from `before` to `upper` closed a sixty-fourth of
/// what was open. All round a rim each pair comes nearer by its rounding.
fn gained(before: f64, upper: f64, lower: f64) -> bool {
    let gain = before - upper;
    gain > 0.0 && (gain.is_infinite() || gain > (before - lower) / 64.0)
}

/// Whether to take a witness from these two faces again. Most pairs of two faces lead to the same
/// nearest points, so of a face pair's turns only the first, second, fourth and so on are taken. A
/// search for a contact (`near`) needs a witness only where the two meet: it lets a face pair be
/// split a few times first, which parts most of them.
fn due(turns: &mut Turns, faces: (usize, usize), near: bool) -> bool {
    let turn = turns.entry(faces).or_insert(0);
    *turn = turn.saturating_add(1);
    turn.is_power_of_two() && (*turn >= 8 || !near)
}

/// A witness from a pair's centres, each moved to the other's surface's closest point and
/// back ([`PROJECTIONS`] times), kept where both points are decisively on their faces and
/// nearer than `upper`.
fn witness_from(
    k: &Kernel,
    (a, ia, x): (&mut Side<'_>, usize, &PlacedCell),
    (b, ib, y): (&mut Side<'_>, usize, &PlacedCell),
    best: &mut Best,
    projection: Projection,
) -> Result<()> {
    let ((fa, _), (fb, _)) = (a.face(ia)?, b.face(ib)?);
    let (Some(x), Some(y)) = (x.cell.piece(), y.cell.piece()) else {
        return Ok(());
    };
    let slack = a.slack(fa) + b.slack(fb);
    let (_, ua) = x.centre();
    let (_, ub) = y.centre();
    let seed_projection = match projection {
        Projection::Interior => Projection::AtTrim,
        other => other,
    };
    let mut pa_pt = on_face(k, a.brep, fa, Point2::new(ua[0], ua[1]), seed_projection)?;
    let mut pb_pt = on_face(k, b.brep, fb, Point2::new(ub[0], ub[1]), seed_projection)?;
    if pa_pt.is_none() && pb_pt.is_none() && matches!(projection, Projection::ToTrim) {
        pa_pt = nearest_trim_point(k, a.brep, fa, Point2::new(ua[0], ua[1]))?;
        pb_pt = nearest_trim_point(k, b.brep, fb, Point2::new(ub[0], ub[1]))?;
    }
    // (each point in its body's own frame, the distance where the two stand)
    let mut last = f64::INFINITY;
    for _ in 0..PROJECTIONS {
        if let Some(p) = pa_pt {
            let from = b.back(a.forward(p));
            if let Some((q, _)) = closest_on(k, b.brep, fb, from, projection)? {
                pb_pt = Some(q);
            }
        }
        if let Some(q) = pb_pt {
            let from = a.back(b.forward(q));
            if let Some((p, _)) = closest_on(k, a.brep, fa, from, projection)? {
                pa_pt = Some(p);
            }
        }
        if let (Some(p), Some(q)) = (pa_pt, pb_pt) {
            let (p, q) = (a.forward(p), b.forward(q));
            let d = distance_up(p, q) + slack;
            if d < best.upper {
                best.upper = d;
                best.witness = Some([p, q]);
                best.faces = Some((ia, ib));
            }
            // (two faces' nearest points are found in a round or two; a gap's best is moved on
            // to its rest at the end)
            if matches!(projection, Projection::ToPlanarTrim) && d > last * (1.0 - 1.0 / 64.0) {
                break;
            }
            last = d;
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

enum Containment {
    Inside(Point3),
    Outside,
    Undecided,
}

/// Classifies every boundary shell of `inner` against `outer`: a witness if any shell has
/// a point inside `outer`'s material, or outside only when every distinct shell of `inner`
/// (every lump boundary and every cavity wall) has a point proved more than twice the
/// classification's tolerance from `outer`'s boundary
/// ([`crate::query::distance_bound::face_distance_lower_bound`] over `outer`'s faces) and
/// classified outside `outer`. An unclassified shell leaves containment undecided. `apart` is a
/// proved distance between the two boundaries: past the tolerance it stands for that of each point.
fn point_in(
    k: &Kernel,
    inner: &mut Side<'_>,
    outer: &Side<'_>,
    projection: Projection,
    apart: f64,
) -> Result<Containment> {
    use crate::query::distance_bound::face_distance_lower_bound;
    let p_inner = inner.prep;
    let solid: &Brep = outer.brep;
    let tol = brep_zone_tol_3d(k, solid, SmallTopoType::NormalSize);
    let clear = 2.0 * tol;
    let mut shells: BTreeMap<(Option<u32>, Option<u32>), Vec<usize>> = BTreeMap::new();
    for (idx, fp) in p_inner.faces.iter().enumerate() {
        let Some(key) = face_shell_key(inner.brep, fp.face)? else {
            return Ok(Containment::Undecided);
        };
        shells.entry(key).or_default().push(idx);
    }
    if shells.is_empty() {
        return Ok(Containment::Undecided);
    }
    let mut classifier = BrepClassifier::of_brep(solid);
    for face_indices in shells.into_values() {
        let mut shell_outside = false;
        'shell: for idx in face_indices {
            let Some(fp) = p_inner.faces.get(idx) else {
                return Ok(Containment::Undecided);
            };
            for piece in &fp.pieces {
                k.check_cancelled(OP)?;
                let (_, uv) = piece.centre();
                let Some(p) = on_face(k, inner.brep, fp, Point2::new(uv[0], uv[1]), projection)?
                else {
                    continue;
                };
                let placed = inner.forward(p);
                let p = outer.back(placed);
                let mut far = true;
                if apart <= clear {
                    for &g in solid.face_list() {
                        if face_distance_lower_bound(k, solid, g, p, clear)? <= clear {
                            far = false;
                            break;
                        }
                    }
                }
                if !far {
                    continue;
                }
                let class = classifier.point_3d_classify(k, p, tol, true);
                match classified_material(classifier.brep(), class)? {
                    Some(false) => {
                        shell_outside = true;
                        break 'shell;
                    }
                    Some(true) => return Ok(Containment::Inside(placed)),
                    // A touch test leaves the pair undecided there, and callers choose by that
                    // ([`meets_prepared`]). For a gap another point of the shell tells as well: this
                    // one's ray may graze an edge.
                    None if matches!(projection, Projection::AtTrim) => {
                        return Ok(Containment::Undecided);
                    }
                    None => {}
                }
            }
        }
        if !shell_outside {
            return Ok(Containment::Undecided);
        }
    }
    Ok(Containment::Outside)
}

/// The most points [`point_well_inside`] tries.
const POINTS_INSIDE: usize = 256;

/// A point of `inner`'s boundary in `outer`'s material and more than twice the classification's
/// tolerance from its boundary, from the middles of its pieces; `None` where none of them is.
fn point_well_inside(k: &Kernel, inner: &mut Side<'_>, outer: &Side<'_>) -> Result<Option<Point3>> {
    use crate::query::distance_bound::face_distance_lower_bound;
    let solid: &Brep = outer.brep;
    let tol = brep_zone_tol_3d(k, solid, SmallTopoType::NormalSize);
    let clear = 2.0 * tol;
    let prep = inner.prep;
    let mut classifier = BrepClassifier::of_brep(solid);
    let pieces = prep
        .faces
        .iter()
        .flat_map(|fp| fp.pieces.iter().map(move |piece| (fp, piece)));
    for (fp, piece) in pieces.take(POINTS_INSIDE) {
        k.check_cancelled(OP)?;
        let (_, [u, v]) = piece.centre();
        let uv = Point2::new(u, v);
        let Some(p) = on_face(k, inner.brep, fp, uv, Projection::ToTrim)? else {
            continue;
        };
        let placed = inner.forward(p);
        let p = outer.back(placed);
        let class = classifier.point_3d_classify(k, p, tol, true);
        if classified_material(classifier.brep(), class)? != Some(true) {
            continue;
        }
        let mut far = true;
        for &g in solid.face_list() {
            if face_distance_lower_bound(k, solid, g, p, clear)? <= clear {
                far = false;
                break;
            }
        }
        if far {
            return Ok(Some(placed));
        }
    }
    Ok(None)
}

/// Whether a point of this classification is in the material of `b`; `None` on its boundary and
/// for a classification that failed.
///
/// # Errors
///
/// A cancelled classification; those of [`region_material`].
pub fn classified_material(
    b: &Brep,
    class: Result<PointClassification<EntityRef>>,
) -> Result<Option<bool>> {
    let class = match class {
        Ok(class) => class,
        Err(e) if e.is_cancelled() => return Err(e),
        Err(_) => return Ok(None),
    };
    match (class.point_class(), class.object()) {
        (PointClassType::Region, Some(EntityRef::Region(r))) => region_material(b, r).map(Some),
        _ => Ok(None),
    }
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
    meets_limited(k, a, pa, b, tol, None)
}

/// [`meets`] that splits at most `splits` pairs of pieces past the first ones, for a caller
/// with another way to answer: [`Verdict::Undecided`] where that is not enough.
///
/// # Errors
///
/// Those of [`meets`].
pub fn meets_within(
    k: &Kernel,
    a: &mut Brep,
    b: &mut Brep,
    tol: f64,
    splits: usize,
) -> Result<Contact> {
    let origin = common_origin(k, a, b)?;
    let pa = Prepared::new(k, a, origin)?;
    meets_limited(k, a, &pa, b, tol, Some(splits))
}

fn meets_limited(
    k: &Kernel,
    a: &mut Brep,
    pa: &Prepared,
    b: &mut Brep,
    tol: f64,
    splits: Option<usize>,
) -> Result<Contact> {
    usable_tolerance(tol)?;
    let pb = Prepared::new(k, b, pa.origin)?;
    meets_both_prepared(k, (a, pa), (b, &pb), tol, splits)
}

fn usable_tolerance(tol: f64) -> Result<()> {
    if tol.is_finite() && tol > 0.0 {
        return Ok(());
    }
    Err(SolidError::invalid_input(
        OP,
        "the tolerance is finite and positive",
    ))
}

/// The search of [`meets_limited`], with both bodies prepared about one origin.
fn meets_both_prepared(
    k: &Kernel,
    (a, pa): (&mut Brep, &Prepared),
    (b, pb): (&mut Brep, &Prepared),
    tol: f64,
    splits: Option<usize>,
) -> Result<Contact> {
    let stop = |lower: f64, upper: f64| upper <= tol || lower > tol;
    // A radial gap costs far less to prove than the pairs of a close fit: try it as soon as
    // the first pairs leave the answer open, and walk the rest only where it proves nothing.
    let pieces = |p: &Prepared| p.faces.iter().map(|f| f.pieces.len()).sum::<usize>();
    let first_limit = splits.map_or(FIRST_CONTACT_PAIRS, |more| {
        pieces(pa)
            .saturating_mul(pieces(pb))
            .saturating_add(more)
            .min(MAX_CONTACT_PAIRS)
    });
    let mut sides = (Side::still(k, a, pa)?, Side::still(k, b, pb)?);
    let walk = |sides: &mut (Side<'_>, Side<'_>), limit: usize| {
        bracket(
            k,
            &mut sides.0,
            &mut sides.1,
            tol,
            limit,
            Projection::AtTrim,
            None,
            &stop,
        )
    };
    let mut first = walk(&mut sides, first_limit)?;
    // (a caller with a limit of its own has another way to answer)
    if !first.3 && splits.is_none() {
        let gap = usable_radial_gap(
            radial_clearance(k, sides.0.brep, pa, sides.1.brep, pb, tol),
            first.1,
        )?;
        // A walk that ends leaves the pair undecided where a point of one body can't be placed in
        // or out of the other, and callers choose by that: a Join puts a loose piece with the
        // first body it may meet (#35653). So the gap answers early only where the walk would
        // say the same.
        let early = gap.is_some() && met_by_containment(k, &mut sides)? == Verdict::No;
        if !early {
            first = walk(&mut sides, CONTACT_PAIRS_BEFORE_GAP)?;
        }
        if let Some(gap) = gap.filter(|&gap| !first.3 && gap <= first.1) {
            return Ok(Contact {
                verdict: Verdict::No,
                lower: first.0.max(gap),
                upper: first.1,
                witness: first.2,
            });
        }
        if !first.3 {
            first = walk(&mut sides, MAX_CONTACT_PAIRS)?;
        }
    }
    let (lower, upper, witness, done) = first;
    let verdict = if upper <= tol {
        Verdict::Yes
    } else if !done {
        Verdict::Undecided
    } else {
        // the boundaries are more than tol apart: they meet only if one encloses the other
        met_by_containment(k, &mut sides)?
    };
    Ok(Contact {
        verdict,
        lower,
        upper,
        witness,
    })
}

/// Whether one of two bodies whose boundaries are apart lies in the other: `Yes` where one does,
/// `No` where both are outside, `Undecided` where a point can't be placed.
fn met_by_containment(k: &Kernel, (a, b): &mut (Side<'_>, Side<'_>)) -> Result<Verdict> {
    Ok(
        match (
            point_in(k, b, a, Projection::AtTrim, 0.0)?,
            point_in(k, a, b, Projection::AtTrim, 0.0)?,
        ) {
            (Containment::Inside(_), _) | (_, Containment::Inside(_)) => Verdict::Yes,
            (Containment::Outside, Containment::Outside) => Verdict::No,
            _ => Verdict::Undecided,
        },
    )
}

/// Whether every one of `faces`, of `a`, is proved to lie more than `gap` from `b`'s boundary. No,
/// too, where that takes more than the first [`CONTACT_PAIRS_BEFORE_GAP`] pairs.
///
/// # Errors
///
/// `InvalidInput` for a gap not finite and positive; those of preparing either body.
pub fn faces_clear_of(
    k: &Kernel,
    a: &mut Brep,
    faces: &[FaceId],
    b: &mut Brep,
    gap: f64,
) -> Result<bool> {
    if !(gap.is_finite() && gap > 0.0) {
        return Err(SolidError::invalid_input(
            OP,
            "the gap is finite and positive",
        ));
    }
    let origin = common_origin(k, a, b)?;
    let mut pa = Prepared::new(k, a, origin)?;
    pa.faces.retain(|f| faces.contains(&f.face));
    if pa.faces.is_empty() {
        return Ok(true);
    }
    let pb = Prepared::new(k, b, origin)?;
    let (lower, ..) = bracket(
        k,
        &mut Side::still(k, a, &pa)?,
        &mut Side::still(k, b, &pb)?,
        gap,
        CONTACT_PAIRS_BEFORE_GAP,
        Projection::AtTrim,
        None,
        &|lower, upper| upper <= gap || lower > gap,
    )?;
    Ok(lower > gap)
}

/// [`meets_prepared`] for one pair: `a` prepared about the centre of both bodies' boxes.
///
/// # Errors
///
/// Those of [`meets_prepared`].
pub fn meets(k: &Kernel, a: &mut Brep, b: &mut Brep, tol: f64) -> Result<Contact> {
    let boxes = (body_box(k, a)?, body_box(k, b)?);
    let origin = box_pair_origin(boxes.0, boxes.1);
    let mut pa = Prepared::new(k, a, origin)?;
    usable_tolerance(tol)?;
    let mut pb = Prepared::new(k, b, origin)?;
    if let Some(contact) =
        met_near_the_other(k, (&mut *a, &mut pa), (&mut *b, &mut pb), boxes, tol)?
    {
        return Ok(contact);
    }
    meets_both_prepared(k, (a, &pa), (b, &pb), tol, None)
}

/// How much of the tolerance a witness of [`met_near_the_other`] may take. One nearer the
/// tolerance is left to the whole search, whose rounding then decides as it always did.
const WELL_WITHIN: f64 = 0.5;

/// [`met_near_the_other`] looks only where the faces near the other body hold at most one in this
/// many of the two bodies' pieces: with fewer left out it saves little, and it is extra work for
/// bodies that don't touch. Joining a ring to 50 wires that it touches took 21 % less time either
/// way; one that touches none of them took 13 % more without this limit and 4 % more with it.
const NEAR_SHARE: usize = 4;

/// A contact of `a` and `b` found on the faces whose boxes come within `tol` of the other body's
/// box: a wire touched at one end is not searched along its other faces (#46066). Only a witness
/// well within the tolerance answers, and it is a pair of points of the two bodies whatever was
/// left out, so a box too small costs time and no answer. Its `lower` is 0: the search saw
/// not all of the boundaries.
///
/// `None` where the whole search has to decide: no such witness before a pair is split, too little
/// to leave out ([`NEAR_SHARE`]), or more pairs of pieces than that search takes
/// ([`MAX_CONTACT_PAIRS`]), which it leaves undecided, and callers choose by that (#35653). `None`
/// too where the search here fails: the whole one may answer before it comes to the pieces that
/// failed. Only a stop is passed on. `pa` and `pb` have all their faces again on every return.
fn met_near_the_other(
    k: &Kernel,
    (a, pa): (&mut Brep, &mut Prepared),
    (b, pb): (&mut Brep, &mut Prepared),
    (box_a, box_b): ((Point3, Point3), (Point3, Point3)),
    tol: f64,
) -> Result<Option<Contact>> {
    let near =
        faces_near(k, a, box_b, tol).and_then(|near| Ok((near, faces_near(k, b, box_a, tol)?)));
    let Some((near_a, near_b)) = unless_stopped(near)? else {
        return Ok(None);
    };
    let some = |near: &[bool]| near.contains(&true);
    if !(some(&near_a) && some(&near_b)) {
        return Ok(None);
    }
    // (the pieces of the near faces, and of all)
    let pieces = |p: &Prepared, near: &[bool]| {
        let counts = p.faces.iter().map(|f| f.pieces.len()).zip(near);
        counts.fold((0, 0), |(few, all), (n, &near)| {
            (few + if near { n } else { 0 }, all + n)
        })
    };
    let (a_pieces, b_pieces) = (pieces(pa, &near_a), pieces(pb, &near_b));
    let (few, all) = ((a_pieces.0, b_pieces.0), (a_pieces.1, b_pieces.1));
    if all.0.saturating_mul(all.1) >= MAX_CONTACT_PAIRS
        || (few.0 + few.1).saturating_mul(NEAR_SHARE) > all.0 + all.1
    {
        return Ok(None);
    }
    let far = (pa.set_aside(&near_a), pb.set_aside(&near_b));
    let limit = few.0.saturating_mul(few.1);
    let found = Side::still(k, a, pa).and_then(|mut a| {
        bracket(
            k,
            &mut a,
            &mut Side::still(k, b, pb)?,
            tol,
            limit,
            Projection::AtTrim,
            None,
            &|lower, upper| upper <= tol || lower > tol,
        )
    });
    pa.put_back(far.0);
    pb.put_back(far.1);
    Ok(unless_stopped(found)?.and_then(|(_, upper, witness, _)| {
        (upper <= WELL_WITHIN * tol).then_some(Contact {
            verdict: Verdict::Yes,
            lower: 0.0,
            upper,
            witness,
        })
    }))
}

/// What a first look found: `None` where it failed, and an error only where it was stopped.
fn unless_stopped<T>(found: Result<T>) -> Result<Option<T>> {
    match found {
        Ok(found) => Ok(Some(found)),
        Err(e) if e.is_cancelled() || e.is_out_of_fuel() => Err(e),
        Err(_) => Ok(None),
    }
}

/// Which faces of `b`, in its face list's order, have a box that comes within `tol` of the box
/// `other`.
fn faces_near(k: &Kernel, b: &Brep, (lo, hi): (Point3, Point3), tol: f64) -> Result<Vec<bool>> {
    let other = (lo.to_array(), hi.to_array());
    b.face_list()
        .iter()
        .map(|&f| {
            let e = face_bounding_box(k, b, f, false)?;
            Ok(boxes_apart((e.min().to_array(), e.max().to_array()), other) <= tol)
        })
        .collect()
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
    // An infinite upper end is no witness and must never satisfy the width test.
    let stop =
        |lower: f64, upper: f64| upper.is_finite() && upper - lower <= width * upper.max(1.0);
    let (lower, upper, witness, done) = bracket(
        k,
        &mut Side::still(k, a, &pa)?,
        &mut Side::still(k, b, &pb)?,
        f64::INFINITY,
        MAX_PAIRS,
        Projection::AtTrim,
        None,
        &stop,
    )?;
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

/// Bracket the minimum distance between the solids, including their interiors. A solid
/// inside the other has zero gap, with the same material point returned for both.
/// A decided gap has absolute width at most the placement's precision in model units.
/// `No` proves that the solids are farther apart than the cutoff. Within the rounding allowance at the
/// inclusive cutoff, `Yes` can enclose a gap on either side of it.
///
/// # Errors
/// Failures preparing, classifying or measuring the faces.
pub fn solid_gap(
    k: &Kernel,
    a: &mut Brep,
    b: &mut Brep,
    placement: &GapPlacement,
) -> Result<Contact> {
    // The box used to cull rays during containment must come from the solid too.
    let locks = (a.locked_bounding_box(), b.locked_bounding_box());
    a.set_locked_bounding_box(None);
    b.set_locked_bounding_box(None);
    let result = solid_gap_unlocked(k, a, b, placement);
    a.set_locked_bounding_box(locks.0);
    b.set_locked_bounding_box(locks.1);
    result
}

fn solid_gap_unlocked(
    k: &Kernel,
    a: &mut Brep,
    b: &mut Brep,
    placement: &GapPlacement,
) -> Result<Contact> {
    let (width, cutoff) = (placement.width, placement.cutoff);
    let beyond = |lower| placement.world_lower(lower) > placement.world_cutoff;
    k.check_cancelled(SOLID_GAP)?;
    let _exact = NetScope::exact(k);
    // The face boxes used to choose an origin can miss the interior of a
    // ruled face. Only the enclosing ray boxes can rule out containment.
    let enclosing = |body: &Brep| -> Result<_> {
        let b = brep_ray_box(k, body)?;
        Ok((b.min(), b.max()))
    };
    let (a_box, b_box) = (enclosing(a)?, enclosing(b)?);
    let box_floor = boxes_apart(
        (a_box.0.to_array(), a_box.1.to_array()),
        (b_box.0.to_array(), b_box.1.to_array()),
    );
    if beyond(box_floor) {
        return Ok(gap_apart(box_floor));
    }
    if !placement.can_measure() {
        return Ok(Contact {
            verdict: Verdict::Undecided,
            lower: 0.0,
            upper: f64::INFINITY,
            witness: None,
        });
    }
    let scale = [a_box.0, a_box.1, b_box.0, b_box.1]
        .into_iter()
        .flat_map(Point3::to_array)
        .map(f64::abs)
        .fold(1.0, f64::max);
    let limit = placement.witness_limit(scale);
    let origin = box_pair_origin(a_box, b_box);
    let pa = Prepared::prepare(k, a, origin, false, Some(SOLID_GAP))?;
    let pb = Prepared::prepare(k, b, origin, false, Some(SOLID_GAP))?;
    let planar = planar_separation(k, a, &pa, b, &pb)?;
    let floor = planar.map_or(box_floor, |(gap, _)| box_floor.max(gap));
    if beyond(floor) {
        return Ok(gap_apart(floor));
    }
    let along = planar.map(|(_, n)| n);
    let corner = planar_corner_gap(k, a, &pa, b, &pb, floor, along, width)?;
    let analytic = analytic_gap(k, a, &pa, b, &pb, scale, corner, cutoff, width)?;
    let floor = analytic.lower;
    if beyond(floor) {
        return Ok(gap_apart(floor));
    }
    if analytic.upper <= limit && placement.precise(placement.world_bounds(floor, analytic.upper)) {
        return Ok(Contact {
            verdict: Verdict::Yes,
            ..analytic
        });
    }
    let (mut a, mut b) = (Side::still(k, a, &pa)?, Side::still(k, b, &pb)?);
    let pairs = [PAIRS_BEFORE_A_LOOK_INSIDE, MAX_GAP_PAIRS];
    settle_gap(k, &mut a, &mut b, placement, limit, analytic, pairs)
}

/// The search for the gap of two bodies, from the bracket `known`, to what `placement` asks for.
/// `limit` is its cutoff with the witness's rounding, `pairs` the most pairs made before a look for
/// an overlap and in all.
fn settle_gap<'s>(
    k: &Kernel,
    a: &mut Side<'s>,
    b: &mut Side<'s>,
    placement: &GapPlacement,
    limit: f64,
    known: Contact,
    pairs: [usize; 2],
) -> Result<Contact> {
    let beyond = |lower| placement.world_lower(lower) > placement.world_cutoff;
    let floor = known.lower;
    let steps = Cell::new(0_usize);
    let stop = |lower: f64, upper: f64| {
        steps.set(steps.get().saturating_add(1));
        let lower = lower.max(floor);
        beyond(lower)
            || (upper <= limit
                && placement.settled(placement.world_bounds(lower, upper), steps.get()))
    };
    let search = |a: &mut Side<'_>, b: &mut Side<'_>, pairs, from| {
        search(
            k,
            a,
            b,
            limit,
            pairs,
            Projection::ToPlanarTrim,
            Some(from),
            &stop,
        )
    };
    let [first, most] = pairs;
    let (mut lower, mut best, mut done) = search(a, b, first, known)?;
    if !done && most <= first {
        return Ok(Contact {
            verdict: Verdict::Undecided,
            lower: lower.max(floor),
            upper: best.upper,
            witness: best.witness,
        });
    }
    if !done && floor == 0.0 {
        // Two boundaries that cross at a grazing rim can keep a witness just off zero for as long
        // as the search runs. A point of one body well inside the other shows the overlap.
        let inside = match point_well_inside(k, a, b)? {
            Some(p) => Some(p),
            None => point_well_inside(k, b, a)?,
        };
        if let Some(p) = inside {
            return Ok(solid_overlap(p));
        }
    }
    if !done {
        let from = Contact {
            verdict: Verdict::Undecided,
            lower,
            upper: best.upper,
            witness: best.witness,
        };
        (lower, best, done) = search(a, b, most, from)?;
    }
    let (upper, witness) = (best.upper, best.witness);
    let lower = lower.max(floor);
    if floor == 0.0 && lower > 0.0 && !best.parted {
        // The solids may contain one another, but zero and the boundary
        // witness already bound the gap tightly enough in this case.
        if upper <= limit && placement.precise(placement.world_bounds(0.0, upper)) {
            return Ok(Contact {
                verdict: Verdict::Yes,
                lower: 0.0,
                upper,
                witness,
            });
        }
        let ab = point_in(k, a, b, Projection::ToTrim, lower)?;
        if let Containment::Inside(p) = ab {
            return Ok(solid_overlap(p));
        }
        let ba = point_in(k, b, a, Projection::ToTrim, lower)?;
        if let Containment::Inside(p) = ba {
            return Ok(solid_overlap(p));
        }
        if !matches!((ab, ba), (Containment::Outside, Containment::Outside)) {
            return Ok(Contact {
                verdict: Verdict::Undecided,
                lower: 0.0,
                upper,
                witness,
            });
        }
    }
    let verdict = if !done {
        Verdict::Undecided
    } else if beyond(lower) {
        Verdict::No
    } else {
        Verdict::Yes
    };
    Ok(Contact {
        verdict,
        lower,
        upper,
        witness,
    })
}

/// A body made ready for gap searches at many placements ([`placed_gap`]): its faces' pieces in its
/// own frame, and the cells they were split into, kept from one search to the next. They depend on
/// the body alone. Moving the body and making them again took most of a joint sweep's time.
pub struct GapBody {
    brep: Brep,
    prep: Prepared,
    cells: Vec<Option<Arc<FaceCell>>>,
    /// How many cells were split off since `cells` was made.
    kept: usize,
}

/// The most cells a [`GapBody`] keeps from one search to the next.
const MAX_KEPT_CELLS: usize = 1 << 16;

impl GapBody {
    /// `brep` made ready.
    ///
    /// # Errors
    /// `InvalidInput` for a body without faces; those of its faces' boxes and pieces.
    pub fn new(k: &Kernel, mut brep: Brep) -> Result<Self> {
        // (the box that culls rays during containment must come from the solid too)
        brep.set_locked_bounding_box(None);
        let _exact = NetScope::exact(k);
        let ray = brep_ray_box(k, &brep)?;
        let origin = box_pair_origin((ray.min(), ray.max()), (ray.min(), ray.max()));
        let prep = Prepared::prepare(k, &brep, origin, false, Some(SOLID_GAP))?;
        let cells = cells_of(k, &mut brep, &prep)?;
        Ok(Self {
            brep,
            prep,
            cells,
            kept: 0,
        })
    }

    fn side(&mut self, frame: Matrix, common: Point3) -> Side<'_> {
        let stand = Stand::new(frame, &self.prep, common);
        Side::new(&mut self.brep, &self.prep, &self.cells, Some(stand))
    }

    /// Keep the cells a search made, `new` of them, for the next one; past [`MAX_KEPT_CELLS`] let them
    /// all go, so a search that made very many holds their memory only while it runs.
    fn keep(&mut self, k: &Kernel, new: usize) -> Result<()> {
        self.kept = self.kept.saturating_add(new);
        if self.kept > MAX_KEPT_CELLS {
            self.cells = cells_of(k, &mut self.brep, &self.prep)?;
            self.kept = 0;
        }
        Ok(())
    }
}

/// [`solid_gap`] of two bodies kept in their own frames, where `placement` puts them, by the pair
/// search alone: for an answer to the width it settles for. For one that goes for the last digit
/// first, only what the two boundaries' extents along the line of a first witness give, which is all
/// of it for one plate over another; [`solid_gap`] has the closed forms for the others. `None` for a
/// placement that is not rigid.
///
/// # Errors
/// Failures classifying or measuring the faces.
pub fn placed_gap(
    k: &Kernel,
    a: &mut GapBody,
    b: &mut GapBody,
    placement: &GapPlacement,
) -> Result<Option<Contact>> {
    k.check_cancelled(SOLID_GAP)?;
    let [frame_a, frame_b] = placement.frames();
    if !placement.can_measure() || out_of_true(&frame_a).max(out_of_true(&frame_b)) > 1e-9 {
        return Ok(None);
    }
    let _exact = NetScope::exact(k);
    let at = |frame: Matrix, p: Point3| Transform { m: frame }.transform_point(p);
    let (pa, pb) = (at(frame_a, a.prep.origin), at(frame_b, b.prep.origin));
    let common = pa + (pb - pa) * 0.5;
    let scale = [(pa, a.prep.size), (pb, b.prep.size)]
        .into_iter()
        .flat_map(|(p, size)| p.to_array().map(|x| x.abs() + size))
        .fold(1.0, f64::max);
    let limit = placement.witness_limit(scale);
    let (mut side_a, mut side_b) = (a.side(frame_a, common), b.side(frame_b, common));
    let known = Contact {
        verdict: Verdict::Undecided,
        lower: 0.0,
        upper: f64::INFINITY,
        witness: None,
    };
    let pairs = if placement.settles_at_once() {
        [PAIRS_BEFORE_A_LOOK_INSIDE, MAX_GAP_PAIRS]
    } else {
        [0, 0]
    };
    let gap = settle_gap(k, &mut side_a, &mut side_b, placement, limit, known, pairs);
    let new = (side_a.new_cells, side_b.new_cells);
    a.keep(k, new.0)?;
    b.keep(k, new.1)?;
    gap.map(Some)
}

fn gap_apart(lower: f64) -> Contact {
    Contact {
        verdict: Verdict::No,
        lower,
        upper: f64::INFINITY,
        witness: None,
    }
}

/// A circular cylinder covering a solid, with its projected end planes. The
/// circle covers the actual trims as well as the curved faces.
#[derive(Clone, Copy)]
struct GapCylinder {
    spec: CylSpec,
    axis_span: Interval,
    centre: Point3,
}

impl GapCylinder {
    /// Axis foot at the common height of parallel cylinders or the closest
    /// approach of their axes. This only seeds a trimmed projection.
    fn seed(self, other: Self) -> Point3 {
        let axis = self.spec.axis;
        let alignment = axis.dot(other.spec.axis);
        let denom = 1.0 - alignment * alignment;
        let mid = self.axis_span.lo.midpoint(self.axis_span.hi);
        let height = if denom > gamma(16) {
            let d = other.centre - self.centre;
            let travel = (d.dot(axis) - alignment * d.dot(other.spec.axis)) / denom;
            (mid + travel).max(self.axis_span.lo).min(self.axis_span.hi)
        } else {
            let limit = other.axis_span.mul(Interval::point(alignment));
            let lo = self.axis_span.lo.max(limit.lo);
            let hi = self.axis_span.hi.min(limit.hi);
            lo.midpoint(hi)
                .max(self.axis_span.lo)
                .min(self.axis_span.hi)
        };
        self.centre + axis * (height - mid)
    }
}

fn gap_cylinder(
    k: &Kernel,
    b: &mut Brep,
    prep: &Prepared,
    choices: &[CylSpec],
) -> Result<Option<GapCylinder>> {
    for &spec in choices {
        if !body_inside_cylinder(k, b, prep, &spec, None)? {
            continue;
        }
        let Some((lo, hi)) = prepared_extent_along(Some(k), prep, spec.axis)? else {
            continue;
        };
        let mid = lo.midpoint(hi);
        let height = mid - (spec.origin - prep.origin).dot(spec.axis);
        return Ok(Some(GapCylinder {
            spec,
            axis_span: Interval { lo, hi },
            centre: spec.origin + spec.axis * height,
        }));
    }
    Ok(None)
}

/// Project the enclosed solid on an arbitrary direction. A cylinder is the
/// sum of its axis interval and the cross-sectional disc. For a ball, the
/// corresponding interval is its centre's projection plus or minus its radius.
fn gap_extent(
    k: &Kernel,
    b: &mut Brep,
    prep: &Prepared,
    cylinder: Option<GapCylinder>,
    sphere: Option<(Point3, f64)>,
    n: Vec3,
    scale: f64,
) -> Result<Option<Interval>> {
    let (lo, hi, size) = if let Some((centre, r)) = sphere {
        let delta = centre - prep.origin;
        let d = delta.dot(n);
        (d - r, d + r, scale.max(delta.length()).max(r))
    } else if let Some(cyl) = cylinder {
        let axis = cyl.spec.axis;
        let d = cyl.spec.origin - prep.origin;
        let axial = n.dot(axis);
        let offset = d.dot(n) - d.dot(axis) * axial;
        let radial = round_up(cyl.spec.radius + cyl.spec.eps) * n.cross(axis).length();
        let p = Interval::point(axial)
            .mul(cyl.axis_span)
            .add(Interval::point(offset));
        let size = scale
            .max(d.length())
            .max(cyl.spec.radius)
            .max(cyl.axis_span.lo.abs())
            .max(cyl.axis_span.hi.abs());
        (p.lo - radial, p.hi + radial, size)
    } else {
        return Ok(depth_extent_along(k, b, prep, n)?.map(|(lo, hi)| Interval { lo, hi }));
    };
    // n and the cylinder's frame are normalised to rounding. Include the
    // subtraction, dot/cross products, length and recombination at model scale.
    let pad = gamma(64) * size;
    let span = Interval {
        lo: round_down(lo - pad),
        hi: round_up(hi + pad),
    };
    Ok(span.is_finite().then_some(span))
}

/// Project a seed onto the actual faces and trims. The seed can come from an
/// untrimmed support, but only a point returned from a trimmed face is a witness.
fn gap_foot(
    k: &Kernel,
    b: &mut Brep,
    prep: &Prepared,
    seed: Point3,
) -> Result<Option<(Point3, f64)>> {
    let mut best = None;
    let mut nearest = f64::INFINITY;
    for fp in &prep.faces {
        k.check_cancelled(SOLID_GAP)?;
        if let Some((point, _)) = closest_on(k, b, fp, seed, Projection::ToTrim)? {
            let distance = distance_up(seed, point) + fp.slack;
            if distance < nearest {
                nearest = distance;
                best = Some((point, fp.slack));
            }
        }
    }
    Ok(best)
}

/// Project `seed` onto `other` and that point back onto `first`, and keep the pair in
/// `answer` where it is nearer than the witness there. `from_a`: `first` is the query's `a`.
fn gap_from_seed(
    k: &Kernel,
    (first, pf): (&mut Brep, &Prepared),
    (other, po): (&mut Brep, &Prepared),
    seed: Point3,
    from_a: bool,
    answer: &mut Contact,
) -> Result<()> {
    let Some((q, eq)) = gap_foot(k, other, po, seed)? else {
        return Ok(());
    };
    let Some((p, ep)) = gap_foot(k, first, pf, q)? else {
        return Ok(());
    };
    let upper = round_up(distance_up(p, q) + ep + eq);
    if upper >= answer.lower && upper < answer.upper {
        answer.upper = upper;
        answer.witness = Some(if from_a { [p, q] } else { [q, p] });
    }
    Ok(())
}

/// Try the closed-form radial and projected support bounds before walking the
/// piece heap. A projected gap applies to the whole solid (linear extrema are
/// on its boundary), and a concentric outside/inside pair bounds a bore gap
/// directly. A witness has to reach the bound for this to settle the query.
fn analytic_gap(
    k: &Kernel,
    a: &mut Brep,
    pa: &Prepared,
    b: &mut Brep,
    pb: &Prepared,
    scale: f64,
    mut answer: Contact,
    cutoff: f64,
    width: f64,
) -> Result<Contact> {
    let spheres = (ball(k, a)?, ball(k, b)?);
    let mut choices = candidate_separating_cylinders(k, a, b, scale)?;
    if choices.is_empty() && spheres == (None, None) {
        return Ok(answer);
    }
    choices.sort_by(|x, y| x.radius.total_cmp(&y.radius));
    let cylinders = (
        gap_cylinder(k, a, pa, &choices)?,
        gap_cylinder(k, b, pb, &choices)?,
    );
    let projected_floor = |a: &mut Brep, b: &mut Brep, along: Vec3| -> Result<f64> {
        let Ok(n) = along.unitize() else {
            return Ok(0.0);
        };
        let (Some(a_range), Some(b_range)) = (
            gap_extent(k, a, pa, cylinders.0, spheres.0, n, scale)?,
            gap_extent(k, b, pb, cylinders.1, spheres.1, n, scale)?,
        ) else {
            return Ok(0.0);
        };
        let len = cad_geom::interval::norm3_upper(n.to_array());
        let gap = b_range.sub(a_range).lo.max(a_range.sub(b_range).lo);
        Ok(round_down(gap / len))
    };
    let centre =
        |sphere: Option<(Point3, f64)>, cyl: Option<GapCylinder>, opposite: Option<GapCylinder>| {
            sphere
                .map(|(centre, _)| centre)
                .or_else(|| cyl.map(|c| opposite.map_or(c.centre, |o| c.seed(o))))
        };
    let centres = (
        centre(spheres.0, cylinders.0, cylinders.1),
        centre(spheres.1, cylinders.1, cylinders.0),
    );
    if let (Some(p), Some(q)) = centres {
        answer.lower = answer.lower.max(projected_floor(a, b, q - p)?);
        if answer.lower > cutoff {
            return Ok(answer);
        }
    }
    if (cylinders.0.is_some() || cylinders.1.is_some())
        && is_manifold_solid(a)?
        && is_manifold_solid(b)?
        && no_unsure_region(a).is_ok()
        && no_unsure_region(b).is_ok()
    {
        for (cyl, outer_body, outer_prep) in
            [(cylinders.0, &mut *b, pb), (cylinders.1, &mut *a, pa)]
        {
            let Some(GapCylinder { spec: inner, .. }) = cyl else {
                continue;
            };
            for other in &choices {
                let offset = inner.radial_dist(other.origin);
                let tilt = inner.axis.cross(other.axis).length();
                let radius = round_down(other.radius - offset - tilt * scale);
                let outer = CylSpec { radius, ..inner };
                let gap =
                    round_down(round_down(radius - outer.eps) - round_up(inner.radius + inner.eps));
                if gap > answer.lower && body_outside_cylinder(k, outer_body, outer_prep, &outer)? {
                    answer.lower = gap;
                    if gap > cutoff {
                        return Ok(answer);
                    }
                }
            }
        }
    }
    for from_a in [true, false] {
        let (first, pf, other, po, start, cyl) = if from_a {
            (&mut *a, pa, &mut *b, pb, centres.0, cylinders.0)
        } else {
            (&mut *b, pb, &mut *a, pa, centres.1, cylinders.1)
        };
        let Some(start) = start else {
            continue;
        };
        // An on-axis projection in a coaxial bore has no unique foot. Also
        // try its radial point. For adjacent cylinders the axis point yields
        // the radial direction between their centres directly.
        let radial = cyl.map(|c| start + c.spec.u * c.spec.radius);
        for point in std::iter::once(start).chain(radial) {
            gap_from_seed(
                k,
                (&mut *first, pf),
                (&mut *other, po),
                point,
                from_a,
                &mut answer,
            )?;
            if round_up(answer.upper - answer.lower) <= width {
                return Ok(answer);
            }
        }
    }
    if let Some([p, q]) = answer.witness {
        let proved = projected_floor(a, b, q - p)?;
        if proved <= answer.upper {
            answer.lower = answer.lower.max(proved);
        }
    }
    Ok(answer)
}

fn solid_overlap(p: Point3) -> Contact {
    Contact {
        verdict: Verdict::Yes,
        lower: 0.0,
        upper: 0.0,
        witness: Some([p, p]),
    }
}

/// How far apart two solids with plane faces only are along the face normal that parts them
/// most, less than zero where they overlap along every one, and that normal, pointing from
/// `a` to `b`. A positive separation between the bodies' projected trim bounds holds for their
/// interiors too. In a face-to-corner approach this can give the distance without
/// subdividing the wider boxes of the untrimmed face pieces.
fn planar_separation(
    k: &Kernel,
    a: &mut Brep,
    pa: &Prepared,
    b: &mut Brep,
    pb: &Prepared,
) -> Result<Option<(f64, Vec3)>> {
    let mut normals: Vec<Vec3> = Vec::new();
    for face in pa.faces.iter().chain(&pb.faces) {
        k.check_cancelled(SOLID_GAP)?;
        let SurfaceKind::Plane(plane) = face.surface.kind() else {
            return Ok(None);
        };
        let Ok(n) = plane.position().z_axis().unitize() else {
            continue;
        };
        if normals.len() < MAX_SEPARATING_NORMALS
            && !normals.iter().any(|&axis| n == axis || n == -axis)
        {
            normals.push(n);
        }
    }
    // (the trims' boxes once: a gear's hundreds of faces have as many normals)
    let (Some(da), Some(db)) = (trim_domains(k, a, pa)?, trim_domains(k, b, pb)?) else {
        return Ok(None);
    };
    let mut best: Option<(f64, Vec3)> = None;
    for n in normals {
        k.check_cancelled(SOLID_GAP)?;
        let ranges = domains_extent_along(pa, &da, n).zip(domains_extent_along(pb, &db, n));
        if let Some((gap, along)) = ranges.and_then(|(ra, rb)| parted_along(ra, rb, n)) {
            if best.is_none_or(|(most, _)| gap > most) {
                best = Some((gap, along));
            }
        }
    }
    Ok(best)
}

/// How far apart the two solids' extents along `n` are, rounded down and less than zero where
/// they overlap, and `n` turned to point from `a` to `b`.
fn separation_along(
    k: &Kernel,
    a: &mut Brep,
    pa: &Prepared,
    b: &mut Brep,
    pb: &Prepared,
    n: Vec3,
) -> Result<Option<(f64, Vec3)>> {
    let ranges = depth_extent_along(k, a, pa, n)?.zip(depth_extent_along(k, b, pb, n)?);
    Ok(ranges.and_then(|(ra, rb)| parted_along(ra, rb, n)))
}

/// How far apart two ranges of `x . n` are over the length of `n`, as [`separation_along`] gives it.
fn parted_along((a0, a1): (f64, f64), (b0, b1): (f64, f64), n: Vec3) -> Option<(f64, Vec3)> {
    let len = cad_geom::interval::norm3_upper(n.to_array());
    if !(len > 0.0 && len.is_finite()) {
        return None;
    }
    let ab = Interval::point(b0).sub(Interval::point(a1)).lo;
    let ba = Interval::point(a0).sub(Interval::point(b1)).lo;
    let gap = round_down(ab.max(ba) / len);
    Some((gap, if ab >= ba { n } else { -n }))
}

/// The bracket of the gap between two solids with plane faces only from the corners that face
/// each other along `along`, the direction [`planar_separation`] found. Where the solids are
/// nearest at a corner, its projection onto the other solid is the other witness, and their
/// extents along the line between the two prove it. Moving a point between two faces instead
/// closes in on their nearest points by only the squared cosine of the faces' angle a round:
/// two boxes at 18 degrees took thousands of polls where they nearly touch.
fn planar_corner_gap(
    k: &Kernel,
    a: &mut Brep,
    pa: &Prepared,
    b: &mut Brep,
    pb: &Prepared,
    lower: f64,
    along: Option<Vec3>,
    width: f64,
) -> Result<Contact> {
    let mut answer = Contact {
        verdict: Verdict::Undecided,
        lower,
        upper: f64::INFINITY,
        witness: None,
    };
    let Some(along) = along else {
        return Ok(answer);
    };
    for from_a in [true, false] {
        let (first, pf, other, po, reach) = if from_a {
            (&mut *a, pa, &mut *b, pb, along)
        } else {
            (&mut *b, pb, &mut *a, pa, -along)
        };
        let Some(seed) = furthest_vertex(k, first, pf.origin, reach)? else {
            continue;
        };
        gap_from_seed(k, (first, pf), (other, po), seed, from_a, &mut answer)?;
        if round_up(answer.upper - answer.lower) <= width {
            return Ok(answer);
        }
    }
    if let Some([p, q]) = answer.witness {
        if let Some((gap, _)) = separation_along(k, a, pa, b, pb, q - p)? {
            if gap <= answer.upper {
                answer.lower = answer.lower.max(gap);
            }
        }
    }
    Ok(answer)
}

/// The vertex of `b` furthest along `n`, measured about `origin`.
fn furthest_vertex(k: &Kernel, b: &Brep, origin: Point3, n: Vec3) -> Result<Option<Point3>> {
    let mut best: Option<(f64, Point3)> = None;
    for &v in b.vertex_list() {
        k.check_cancelled(SOLID_GAP)?;
        let point = b.vertex(v)?.point;
        let reach = (point - origin).dot(n);
        if best.is_none_or(|(most, _)| reach > most) {
            best = Some((reach, point));
        }
    }
    Ok(best.map(|(_, point)| point))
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
/// `Unsupported` for a surface definition with no exact depth enclosure. Invalid tolerance,
/// an operand that is not a closed manifold solid, cancellation or failure to prepare the faces
/// are reported separately.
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
                return Err(SolidError::Unsupported {
                    operation: OP,
                    reason: "the surface definition needs an exact depth enclosure",
                });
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
    if let (Some((ca, ra)), Some((cb, rb))) = (ball(k, &a)?, ball(k, &b)?) {
        let offset = cb - ca;
        let distance = cad_geom::interval::norm3_upper([offset.x, offset.y, offset.z]);
        let depth = (rb - (distance - ra).abs())
            .max(ra - (distance - rb).abs())
            .max(0.0);
        // Both directed depths are 1-Lipschitz in the centre distance.
        let round = [ca.x, ca.y, ca.z, cb.x, cb.y, cb.z, distance, ra, rb]
            .into_iter()
            .map(|x| gamma(32) * x.abs())
            .sum::<f64>();
        if depth.is_finite() && round.is_finite() {
            return Ok((round_down(depth - round).max(0.0), round_up(depth + round)));
        }
    }
    let pa = Prepared::for_depth(k, &a, origin)?;
    let pb = Prepared::for_depth(k, &b, origin)?;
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
        let overlap = round_up((a1 - b0).min(b1 - a0)).max(0.0);
        ceiling = ceiling.min(overlap);
        if ceiling <= tol {
            return Ok((0.0, ceiling));
        }
    }
    let (mut cylinders_a, mut cylinders_b) = (Vec::new(), Vec::new());
    if let Some(scale) = box_union_scale(body_box(k, &a)?, body_box(k, &b)?) {
        for cyl in candidate_separating_cylinders(k, &a, &b, scale)? {
            let overlap = round_up(2.0 * cyl.eps);
            if body_inside_cylinder(k, &mut a, &pa, &cyl, None)? {
                if overlap <= tol && body_outside_cylinder(k, &mut b, &pb, &cyl)? {
                    return Ok((0.0, overlap));
                }
                cylinders_a.push(cyl);
            }
            if body_inside_cylinder(k, &mut b, &pb, &cyl, None)? {
                if overlap <= tol && body_outside_cylinder(k, &mut a, &pa, &cyl)? {
                    return Ok((0.0, overlap));
                }
                cylinders_b.push(cyl);
            }
            if let Some(upper) = cylindrical_overlap_bound(k, &mut a, &pa, &mut b, &pb, &cyl, tol)?
            {
                return Ok((0.0, upper));
            }
            if let Some(upper) = cylindrical_overlap_bound(k, &mut b, &pb, &mut a, &pa, &cyl, tol)?
            {
                return Ok((0.0, upper));
            }
        }
    }
    let a_depth = directed_penetration(
        k,
        &mut a,
        &pa,
        &mut b,
        &pb,
        &normals,
        &cylinders_b,
        tol,
        ceiling,
        0.0,
    )?;
    let b_depth = directed_penetration(
        k,
        &mut b,
        &pb,
        &mut a,
        &pa,
        &normals,
        &cylinders_a,
        tol,
        ceiling,
        a_depth.0,
    )?;
    Ok((b_depth.0, a_depth.1.max(b_depth.1)))
}

/// A closed material boundary on one sphere covers that sphere. This gives a
/// constant-time bound on penetration even when a whole spherical face attains it.
fn ball(k: &Kernel, b: &Brep) -> Result<Option<(Point3, f64)>> {
    let mut support = None;
    for &f in b.face_list() {
        k.check_cancelled("query::contact::penetration")?;
        let Some(AnalyticSupport::Sphere { placement, radius }) =
            b.face(f)?.surface.as_ref().and_then(AnalyticSupport::of)
        else {
            return Ok(None);
        };
        let sphere = (placement.origin(), radius.abs());
        if support.is_some_and(|known| known != sphere) {
            return Ok(None);
        }
        support = Some(sphere);
    }
    if no_unsure_region(b).is_err() {
        return Ok(None);
    }
    Ok(support)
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

/// Clearance to a cylinder enclosing the target. For a parallel cylindrical
/// source face, its radius minus the axis offset bounds its distance from the
/// enclosing axis. This holds over the whole face, including a coaxial side
/// whose clearance is constant over a region.
fn cylindrical_depth(face: &FacePieces, cylinders: &[CylSpec]) -> f64 {
    let SurfaceKind::Cone(cone) = face.surface.kind() else {
        return f64::INFINITY;
    };
    if cone.semi_angle_deg() != 0.0 {
        return f64::INFINITY;
    }
    let can = cone.canonical();
    let Ok(axis) = can.origin.z_axis().unitize() else {
        return f64::INFINITY;
    };
    let origin = can.origin.origin();
    let radius = can.radius.abs();
    let mut upper = f64::INFINITY;
    for cyl in cylinders {
        if axis == cyl.axis || axis == -cyl.axis {
            let offset = cyl.radial_dist(origin);
            let round = gamma(16) * (radius + cyl.radius + (origin - cyl.origin).length());
            upper = upper.min(cyl.radius + cyl.eps - radius + offset + round + face.slack);
        }
    }
    upper.max(0.0)
}

/// A pair of enclosing and enclosed slab intersections. Every boundary face
/// lies beyond at least one plane of the inner intersection. An interior
/// witness therefore certifies the whole connected open intersection.
struct DepthSlab {
    direction: [f64; 3],
    norm: Interval,
    outer: [f64; 2],
    inner: [f64; 2],
}

fn slab_point_depth(slabs: &[DepthSlab], point: Point3) -> (f64, f64) {
    let mut lower = f64::INFINITY;
    let mut upper = f64::INFINITY;
    for slab in slabs {
        let projection = point
            .to_array()
            .into_iter()
            .zip(slab.direction)
            .fold(Interval::ZERO, |sum, (p, n)| {
                sum.add(Interval::point(p).scale(n))
            });
        let [lo, hi] = slab.inner.map(Interval::point);
        lower = lower.min(projection.sub(lo).div(slab.norm).lo);
        lower = lower.min(hi.sub(projection).div(slab.norm).lo);
        let [lo, hi] = slab.outer.map(Interval::point);
        upper = upper.min(projection.sub(lo).div(slab.norm).hi);
        upper = upper.min(hi.sub(projection).div(slab.norm).hi);
    }
    (lower, upper)
}

/// Distance between the rounded plane sample and its exact affine evaluation.
fn plane_sample_error(plane: &Plane, uv: Point2, point: Point3) -> f64 {
    let uv = plane
        .evaluation_domain()
        .map_or(uv, |domain| domain.clamp_point(uv));
    let scale = plane.uv_scale();
    let u = Interval::point(uv.x).scale(scale.x);
    let v = Interval::point(uv.y).scale(scale.y);
    let frame = plane.position();
    let origin = frame.origin();
    let x = frame.x_axis();
    let y = frame.y_axis();
    let axis_error = |origin, x, y, point| {
        let delta = Interval::point(origin)
            .add(u.scale(x))
            .add(v.scale(y))
            .sub(Interval::point(point));
        delta.lo.abs().max(delta.hi.abs())
    };
    cad_geom::interval::norm3_upper([
        axis_error(origin.x, x.x, y.x, point.x),
        axis_error(origin.y, x.y, y.y, point.y),
        axis_error(origin.z, x.z, y.z, point.z),
    ])
}

/// Build the inner enclosure only where every face is proved to occupy a thin
/// strip at the outside of an enclosing slab. An internal wall or void blocks
/// this shortcut unless it too lies entirely outside the proposed core.
fn depth_slabs(
    k: &Kernel,
    target: &mut Brep,
    prepared: &Prepared,
    query: &BrepQuery<'_>,
    outer: &[(Vec3, f64, f64)],
    class_tol: f64,
    strip: f64,
) -> Result<Option<Vec<DepthSlab>>> {
    if outer.is_empty()
        || prepared.faces.len() > 16
        || prepared.faces.iter().any(|face| face.pieces.len() != 1)
    {
        return Ok(None);
    }
    let mut slabs = outer
        .iter()
        .map(|&(n, lo, hi)| {
            let direction = n.to_array();
            let norm = direction
                .into_iter()
                .fold(Interval::ZERO, |s, x| s.add(Interval::point(x).square()));
            DepthSlab {
                direction,
                norm: norm.sqrt(),
                outer: [lo, hi],
                inner: [lo, hi],
            }
        })
        .collect::<Vec<_>>();
    for face in &prepared.faces {
        k.check_cancelled("query::contact::penetration")?;
        let mut covered = false;
        for slab in &mut slabs {
            let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
            for piece in &face.pieces {
                let (p0, p1) = piece.extent_along(slab.direction)?;
                lo = lo.min(round_down(p0 - face.slack));
                hi = hi.max(round_up(p1 + face.slack));
            }
            if !(lo.is_finite() && hi.is_finite() && lo <= hi) {
                continue;
            }
            if hi <= slab.outer[0] + strip {
                slab.inner[0] = slab.inner[0].max(hi);
                covered = true;
                break;
            }
            if lo >= slab.outer[1] - strip {
                slab.inner[1] = slab.inner[1].min(lo);
                covered = true;
                break;
            }
        }
        if !covered {
            return Ok(None);
        }
    }
    let (a, b) = body_box(k, target)?;
    let point = Point3::new(a.x.midpoint(b.x), a.y.midpoint(b.y), a.z.midpoint(b.z));
    // Depth patches in this query are made about the translated zero origin.
    if slab_point_depth(&slabs, point).0 <= class_tol {
        return Ok(None);
    }
    let class = query.point_3d_classify(k, target, point, class_tol, true)?;
    if let (PointClassType::Region, Some(EntityRef::Region(region))) =
        (class.point_class(), class.object())
    {
        if region_material(target, region)? {
            return Ok(Some(slabs));
        }
    }
    Ok(None)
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

/// Lower bound against the trimmed face. Subdivide only while a piece could
/// defeat the requested bound, and discard it only where the trim proves it
/// lies off the face. The nearest remaining piece bounds even an unfinished search.
fn point_trim_lower(
    k: &Kernel,
    body: &mut Brep,
    face: &FacePieces,
    point: Point3,
    want: f64,
    tested: &mut usize,
) -> Result<f64> {
    // A requested lower bound can be unreachable, for example when the closest
    // point of the supporting surface is on a trim. Keep the current certified
    // bound and let the enclosing face search reduce its reach instead.
    const MAX_POINT_PIECES: usize = 64;
    k.check_cancelled("query::contact::penetration")?;
    if let SurfaceKind::Plane(plane) = face.surface.kind() {
        if let Some(lower) = plane_distance_lower_bound(plane, point) {
            if lower >= want {
                return Ok(lower);
            }
        }
    }
    let domain = &body.face(face.face)?.uv_domain;
    let patches = face
        .depth_patches
        .as_ref()
        .ok_or_else(|| SolidError::invalid_input(OP, "missing penetration face patches"))?;
    let (pieces, slack) = patches.pieces_about_with_poll(Some(domain), point, || {
        k.check_cancelled("query::contact::penetration")
    })?;
    if pieces.is_empty() {
        return Ok(0.0);
    }
    let mut heap = BinaryHeap::from(pieces);
    let mut local = 0;
    while let Some(piece) = heap.pop() {
        let lower = (piece.lower - slack).max(0.0);
        k.check_cancelled("query::contact::penetration")?;
        if lower >= want || local >= MAX_POINT_PIECES || *tested >= MAX_PAIRS {
            return Ok(lower);
        }
        local += 1;
        *tested += 1;
        if piece_on_face(k, body, face, &piece)? != Some(false) {
            heap.extend(piece.quarters()?);
        }
    }
    Ok(f64::INFINITY)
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
        // A trimmed plane cannot supply a closer witness than its support.
        if matches!(face.surface.kind(), SurfaceKind::Plane(plane)
            if plane_distance_lower_bound(plane, point).is_some_and(|lower| lower >= upper))
        {
            continue;
        }
        *tested += 1;
        if let Some((near, _)) = closest_on(k, target, face, point, Projection::Interior)? {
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
            near_depth.max(round_up(tol))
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
        lower = lower.min(point_trim_lower(k, target, face, point, want, tested)?);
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
    cylinders: &[CylSpec],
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
    let inner = depth_slabs(k, target, to, &query, &slabs, class_tol, width * 0.25)?;
    let mut heap = BinaryHeap::new();
    for (face, fp) in from.faces.iter().enumerate() {
        let cylinder = cylindrical_depth(fp, cylinders);
        for piece in &fp.pieces {
            k.check_cancelled("query::contact::penetration")?;
            let upper = ceiling.min(cylinder).min(slab_depth(fp, piece, &slabs)?);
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
        let uv = Point2::new(u, v);
        let point = fp.surface.evaluate_point(k, uv)?;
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
        let (lower, centre_upper) =
            if let (Some(inner), SurfaceKind::Plane(plane)) = (&inner, fp.surface.kind()) {
                let (lo, hi) = slab_point_depth(inner, point);
                // Inside the core, its largest inscribed ball gives the lower
                // bound. Elsewhere only the enclosing slabs bound the signed depth.
                let lo = round_down(lo - plane_sample_error(plane, uv, point));
                (if lo > 0.0 { lo } else { f64::NEG_INFINITY }, hi)
            } else {
                signed_depth_at(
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
                )?
            };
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

/// Project the affine plane about the shared origin before adding its
/// parameter terms. Interval subtraction encloses the origin shift even
/// for small parts authored at large coordinates.
fn plane_trim_projection(plane: &Plane, uv: &Extent2d, origin: Point3, n: Vec3) -> Interval {
    let project = |p: Vec3, origin: Point3| {
        p.to_array()
            .into_iter()
            .zip(origin.to_array())
            .zip(n.to_array())
            .fold(Interval::ZERO, |sum, ((p, o), n)| {
                sum.add(
                    Interval::point(p)
                        .sub(Interval::point(o))
                        .mul(Interval::point(n)),
                )
            })
    };
    let at = plane.position();
    let scale = plane.uv_scale();
    let u = Interval {
        lo: uv.min().x,
        hi: uv.max().x,
    }
    .mul(Interval::point(scale.x));
    let v = Interval {
        lo: uv.min().y,
        hi: uv.max().y,
    }
    .mul(Interval::point(scale.y));
    project(at.origin(), origin)
        .add(project(at.x_axis(), Point3::ZERO).mul(u))
        .add(project(at.y_axis(), Point3::ZERO).mul(v))
}

/// The certified UV box of each face's trimming loops, for a body with plane faces only; `None`
/// where a face is not a plane or has no trims to box.
fn trim_domains(k: &Kernel, body: &mut Brep, prep: &Prepared) -> Result<Option<Vec<Extent2d>>> {
    use crate::topology::face::p1::certified_uv_trim_domain;
    use crate::topology::trimming_tools::{create_uv_trim_curves, face_uv_curves_present};

    let mut domains = Vec::new();
    for face in &prep.faces {
        k.check_cancelled("query::contact::penetration")?;
        if !matches!(face.surface.kind(), SurfaceKind::Plane(_)) {
            return Ok(None);
        }
        if !face_uv_curves_present(body, face.face)? {
            if let Err(error) = create_uv_trim_curves(k, body, face.face) {
                if error.is_cancelled() {
                    return Err(error);
                }
                return Ok(None);
            }
        }
        let Some(uv) = certified_uv_trim_domain(k, body, face.face)? else {
            return Ok(None);
        };
        domains.push(uv);
    }
    Ok(Some(domains))
}

/// On a plane, a projection has its extrema on the trimming loops. Map the
/// corners of their certified UV box ([`trim_domains`]) through the affine plane instead of using
/// the face's wider stored parameter box or the toleranced 3D edge records.
fn domains_extent_along(prep: &Prepared, domains: &[Extent2d], n: Vec3) -> Option<(f64, f64)> {
    let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
    for (face, uv) in prep.faces.iter().zip(domains) {
        let SurfaceKind::Plane(plane) = face.surface.kind() else {
            return None;
        };
        let range = plane_trim_projection(plane, uv, prep.origin, n);
        if !range.is_finite() {
            return None;
        }
        lo = lo.min(range.lo);
        hi = hi.max(range.hi);
    }
    (lo <= hi && lo.is_finite() && hi.is_finite()).then_some((lo, hi))
}

/// The certified range of `(x - origin) . n` over a body, from its trims where its faces are planes
/// and else from its pieces.
fn depth_extent_along(
    k: &Kernel,
    body: &mut Brep,
    prep: &Prepared,
    n: Vec3,
) -> Result<Option<(f64, f64)>> {
    let domains = trim_domains(k, body, prep)?;
    match domains.and_then(|domains| domains_extent_along(prep, &domains, n)) {
        Some(range) => Ok(Some(range)),
        None => prepared_extent_along(Some(k), prep, n),
    }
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
    k: &Kernel,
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
        k.check_cancelled(OP)?;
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
    if face_nurbs_max_along(k, prepared_origin, fp, p0, n)?.is_some_and(|hi| hi <= plane_eps) {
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
#[derive(Clone, Copy)]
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

/// Enclose the singular values of the matrix with columns `a` and `b`.
fn ellipse_2d_radius_bounds([ax, ay]: [f64; 2], [bx, by]: [f64; 2]) -> (f64, f64) {
    use cad_geom::interval::{norm3_upper, round_down, Interval};
    let (ax, ay, bx, by) = (
        Interval::point(ax),
        Interval::point(ay),
        Interval::point(bx),
        Interval::point(by),
    );
    let a2 = ax.square().add(ay.square());
    let b2 = bx.square().add(by.square());
    let half = Interval::point(0.5);
    let half_sum = a2.add(b2).mul(half);
    let half_diff = a2.sub(b2).mul(half);
    let dot = ax.mul(bx).add(ay.mul(by));
    let magnitude = |x: Interval| x.lo.abs().max(x.hi.abs());
    let swing = norm3_upper([magnitude(half_diff), magnitude(dot), 0.0]);
    let upper = half_sum.add(Interval::point(swing)).sqrt().hi;

    // The product of the singular values is the absolute determinant.
    // Dividing its lower bound by the larger singular value avoids cancellation
    // in the smaller eigenvalue of the Gram matrix.
    let determinant = ax.mul(by).sub(ay.mul(bx));
    let det_lower = determinant.lo.max(-determinant.hi).max(0.0);
    let lower = if upper.is_finite() && upper > 0.0 {
        round_down(det_lower / upper).max(0.0)
    } else {
        0.0
    };
    (lower, upper)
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
    k: &Kernel,
    prepared_origin: Point3,
    fp: &FacePieces,
    cyl: &CylSpec,
) -> Result<Option<(f64, f64)>> {
    let mut r_min = f64::INFINITY;
    let mut r_max = 0.0_f64;
    let mut any = false;
    for piece in &fp.pieces {
        k.check_cancelled(OP)?;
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
            k.check_cancelled(OP)?;
            if cyls.len() >= MAX_SEPARATING_CYLINDERS {
                return Ok(cyls);
            }
            let Some(SurfaceKind::Cone(cone)) = brep.face(f)?.surface.as_ref().map(Surface::kind)
            else {
                continue;
            };
            if cone.semi_angle_deg() != 0.0 {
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

/// Bounds of the distance from `cyl`'s axis to the points of a whole ball or torus. `None` for
/// any other surface, and where the surface's form is not proved to be the one it is labelled as.
/// The third number is how far rounding can put either bound off.
///
/// Seen along `cyl`'s axis, a torus's middle circle is an ellipse with the semi-axes `major` and
/// `major cos(tilt)`, so its points lie between `major cos(tilt)` and `major` from the centre
/// there. The axis passes the centre at some distance, and no point of the torus is further than
/// `minor` from its middle circle. A ball is the same with a middle circle of radius 0.
fn round_surface_radial_bounds(
    k: &Kernel,
    surface: &Surface,
    cyl: &CylSpec,
) -> Result<Option<(f64, f64, f64)>> {
    if !matches!(
        surface.kind(),
        SurfaceKind::Sphere(_) | SurfaceKind::Torus(_)
    ) {
        return Ok(None);
    }
    let support = match AnalyticSupport::check(k, surface) {
        Ok(support) => support,
        Err(e) if e.is_cancelled() => return Err(e),
        Err(_) => return Ok(None),
    };
    let (placement, major, minor) = match support {
        AnalyticSupport::Sphere { placement, radius } => (placement, 0.0, radius.abs()),
        AnalyticSupport::Torus {
            placement,
            major_radius,
            minor_radius,
        } => (placement, major_radius.abs(), minor_radius.abs()),
        _ => return Ok(None),
    };
    let Ok(axis) = placement.z_axis().unitize() else {
        return Ok(None);
    };
    let centre = placement.origin();
    let distance = cyl.radial_dist(centre);
    let narrow = major * axis.dot(cyl.axis).abs();
    let rounding = gamma(16) * (major + minor + distance + (centre - cyl.origin).length())
        + gamma(8) * centre.length();
    let lower = (narrow - distance).max(distance - major) - minor;
    let upper = major + distance + minor;
    Ok(
        (lower.is_finite() && upper.is_finite() && rounding.is_finite())
            .then_some((lower, upper, rounding)),
    )
}

/// Whether a whole ball or torus lies in (`Inside`) or out of (`Outside`) `cyl`. The cylinder's
/// own slack is not free to spend here: the surface's radii are exact, so an overlap past the
/// rounding of its bounds is one, however small.
fn round_surface_certifies(
    k: &Kernel,
    surface: &Surface,
    cyl: &CylSpec,
    side: RadialSide,
) -> Result<bool> {
    let Some((lower, upper, rounding)) = round_surface_radial_bounds(k, surface, cyl)? else {
        return Ok(false);
    };
    let past = match side {
        RadialSide::Inside => upper - cyl.radius,
        RadialSide::Outside => cyl.radius - lower,
    };
    Ok(past <= rounding && past + rounding <= cyl.eps)
}

/// Whether every face lies in the cylinder or the optional axial half-space.
/// Their union need not be bounded, but its complement is connected and unbounded.
fn body_inside_cylinder(
    k: &Kernel,
    brep: &mut Brep,
    prepared: &Prepared,
    cyl: &CylSpec,
    half_space: Option<(Point3, Vec3, f64)>,
) -> Result<bool> {
    let limit = cyl.radius + cyl.eps;
    for fp in &prepared.faces {
        k.check_cancelled(OP)?;
        if face_nurbs_radial_bounds(k, prepared.origin, fp, cyl)?
            .is_some_and(|(_, r_max)| r_max <= limit)
        {
            continue;
        }
        if let Some((origin, axis, eps)) = half_space {
            if face_nurbs_max_along(k, prepared.origin, fp, origin, axis)?
                .is_some_and(|upper| upper <= eps)
            {
                continue;
            }
        }
        match fp.surface.kind() {
            SurfaceKind::Cone(cone) if cone.semi_angle_deg() == 0.0 => {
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
            SurfaceKind::Plane(plane) => {
                prepare_planar_trims(k, brep, fp.face)?;
                let Some(fu) = brep.face(fp.face)?.faceuse else {
                    return Ok(false);
                };
                let mut edge_count = 0_usize;
                for lu in eu1::faceuse_loopuses(brep, fu, false, None)? {
                    for eu in loopuse::edgeuses(brep, lu, None, None)? {
                        k.check_cancelled(OP)?;
                        edge_count += 1;
                        if !planar_trim_certifies(k, brep, plane, eu, cyl, RadialSide::Inside)? {
                            return Ok(false);
                        }
                    }
                }
                if edge_count == 0 {
                    return Ok(false);
                }
            }
            SurfaceKind::Sphere(_) | SurfaceKind::Torus(_) => {
                if !round_surface_certifies(k, &fp.surface, cyl, RadialSide::Inside)? {
                    return Ok(false);
                }
            }
            _ => return Ok(false),
        }
    }
    Ok(true)
}

/// Bound the depth between a bored solid and a solid with a shoulder. If the bored
/// solid stays outside the shaft's cylinder, a point common to both bodies stays
/// outside it too. Travel parallel to the cylinder axis reaches the exterior of
/// either body within the overlap of the shoulder and the bored solid's slab.
fn cylindrical_overlap_bound(
    k: &Kernel,
    shaft: &mut Brep,
    ps: &Prepared,
    bore: &mut Brep,
    pb: &Prepared,
    cyl: &CylSpec,
    tol: f64,
) -> Result<Option<f64>> {
    let inner = CylSpec {
        radius: cyl.radius - 3.0 * cyl.eps,
        ..*cyl
    };
    if inner.radius <= 0.0 {
        return Ok(None);
    }
    let Some((lo, hi)) = depth_extent_along(k, bore, pb, cyl.axis)? else {
        return Ok(None);
    };
    for face in &ps.faces {
        k.check_cancelled("query::contact::penetration")?;
        let SurfaceKind::Plane(plane) = face.surface.kind() else {
            continue;
        };
        let placement = plane.position();
        // Use the face to choose the axial cut. The containment check below
        // certifies that cut independently of the face's normal.
        if placement.z_axis().cross(cyl.axis).length() > 1e-10 {
            continue;
        }
        let origin = placement.origin();
        let relative = origin - pb.origin;
        let coordinate = relative.dot(cyl.axis);
        let eps = cyl.eps + gamma(32) * (relative.length() + origin.length());
        for (axis, at, edge) in [(cyl.axis, coordinate, lo), (-cyl.axis, -coordinate, -hi)] {
            let overlap = round_up(at - edge + eps + gamma(4) * (at.abs() + edge.abs())).max(0.0);
            if overlap <= tol
                && body_inside_cylinder(k, shaft, ps, &inner, Some((origin, axis, eps)))?
                && body_outside_cylinder(k, bore, pb, cyl)?
            {
                return Ok(Some(overlap));
            }
        }
    }
    Ok(None)
}

/// Minimum distance from the 2D origin `(0, 0)` to line segment `a..b`.
fn origin_to_segment_2d(a: [f64; 2], b: [f64; 2]) -> f64 {
    let ab = [b[0] - a[0], b[1] - a[1]];
    let length = det::hypot(ab[0], ab[1]);
    if length == 0.0 {
        return det::hypot(a[0], a[1]);
    }
    let [u, v] = ab.map(|x| x / length);
    let t = (-(a[0] * u + a[1] * v)).min(length).max(0.0);
    det::hypot(a[0] + t * u, a[1] + t * v)
}

fn prepare_planar_trims(k: &Kernel, body: &mut Brep, face: FaceId) -> Result<()> {
    use crate::topology::trimming_tools::{create_uv_trim_curves, face_uv_curves_present};

    if !face_uv_curves_present(body, face)? {
        create_uv_trim_curves(k, body, face)?;
    }
    Ok(())
}

fn segment_radial_bounds(
    [(a, a_error), (b, b_error)]: [(Point3, f64); 2],
    cyl: &CylSpec,
) -> (f64, f64) {
    let pad =
        2.0 * a_error.max(b_error) + gamma(32) * (a.length() + b.length() + cyl.origin.length());
    (
        origin_to_segment_2d(cyl.radial_uv(a), cyl.radial_uv(b)) - pad,
        cyl.radial_dist(a).max(cyl.radial_dist(b)) + pad,
    )
}

/// Bound the radius on the edge curve. The lifted trim needs its own allowance.
fn edge_radial_bounds(
    k: &Kernel,
    curve: &Curve,
    interval: Extent1d,
    cyl: &CylSpec,
) -> Result<Option<(f64, f64)>> {
    let (lower, upper) = match curve.kind() {
        CurveKind::Line(line) => {
            let Some(ends) = line.segment_over(&interval) else {
                return Ok(None);
            };
            segment_radial_bounds(ends, cyl)
        }
        CurveKind::Ellipse(ellipse) => {
            let pos = ellipse.position();
            let rx = ellipse.x_radius().abs();
            let ry = ellipse.y_radius().abs();
            let a = cyl.radial_vec(pos.x_axis() * rx);
            let b = cyl.radial_vec(pos.y_axis() * ry);
            let (lo, hi) = ellipse_2d_radius_bounds(a, b);
            let distance = cyl.radial_dist(pos.origin());
            let pad = gamma(32) * (rx + ry + pos.origin().length() + cyl.origin.length());
            (
                (lo - distance).max(distance - hi) - pad,
                distance + hi + pad,
            )
        }
        _ => {
            let Some(extent) = curve.certified_bounding_box(k, &interval)? else {
                return Ok(None);
            };
            if !extent.is_defined() {
                return Ok(None);
            }
            return Ok(aabb_radial_bounds(extent.min(), extent.max(), cyl.eps, cyl));
        }
    };
    Ok((lower.is_finite() && upper.is_finite()).then_some((lower.max(0.0), upper)))
}

#[derive(Clone, Copy)]
enum RadialSide {
    Inside,
    Outside,
}

/// Bound the actual planar trim. An affine image of a trim line is a line.
/// For other curves, the edge bounds its trim after allowing for the proved
/// gap, since radial distance is 1-Lipschitz.
fn planar_trim_certifies(
    k: &Kernel,
    body: &Brep,
    plane: &Plane,
    edgeuse: EdgeuseId,
    cyl: &CylSpec,
    side: RadialSide,
) -> Result<bool> {
    let Some(trim) = eu1::uv_trim_curve(body, edgeuse)?.0 else {
        return Ok(false);
    };
    let margin = |(lo, hi)| {
        let slack = match side {
            RadialSide::Inside => cyl.radius + cyl.eps - hi,
            RadialSide::Outside => lo - (cyl.radius - cyl.eps),
        };
        round_down(slack)
    };
    if let CurveKind::Line(line) = trim.kind() {
        let Some(ends) = line.segment_over(&trim.natural_interval()) else {
            return Ok(false);
        };
        let lifted = ends.map(|(uv, uv_error)| {
            let [p, du, dv] = plane.first_partials(Point2::new(uv.x, uv.y));
            let (du, dv) = (du.length(), dv.length());
            let error = uv_error * (du + dv)
                + gamma(16)
                    * (plane.position().origin().length()
                        + (uv.x.abs() + uv_error) * du
                        + (uv.y.abs() + uv_error) * dv);
            (p, error)
        });
        let slack = margin(segment_radial_bounds(lifted, cyl));
        return Ok(slack.is_finite() && slack >= 0.0);
    }

    let Some(edge) = body.edgeuse(edgeuse)?.edge else {
        return Ok(false);
    };
    let edge = body.edge(edge)?;
    let Some(curve) = edge.curve.as_ref() else {
        return Ok(false);
    };
    let Some(bounds) = edge_radial_bounds(k, curve, edge.interval, cyl)? else {
        return Ok(false);
    };
    let margin = margin(bounds);
    if !(margin.is_finite() && margin > 0.0) {
        return Ok(false);
    }
    Ok(crate::topology::edgeuse::p3::trim_deviation_bound(
        k,
        body,
        edgeuse,
        trim,
        0.0,
        [margin; 2],
        None,
    )?
    .is_some_and(|gap| gap <= margin))
}

/// Whether every face of `brep` is certified to lie outside the open cylinder
/// `r < cyl.radius - cyl.eps`. Since `{r < R}` is connected and unbounded while the material
/// of `brep` is bounded by its faces, this certifies that the entire body lies in `r >= R`:
/// a solid cannot hold the cylinder in its material, and an open surface is only its faces.
fn body_outside_cylinder(
    k: &Kernel,
    brep: &mut Brep,
    prepared: &Prepared,
    cyl: &CylSpec,
) -> Result<bool> {
    let limit = cyl.radius - cyl.eps;
    for fp in &prepared.faces {
        k.check_cancelled(OP)?;
        if face_nurbs_radial_bounds(k, prepared.origin, fp, cyl)?
            .is_some_and(|(r_min, _)| r_min >= limit)
        {
            continue;
        }
        match fp.surface.kind() {
            SurfaceKind::Cone(cone) if cone.semi_angle_deg() == 0.0 => {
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
                prepare_planar_trims(k, brep, fp.face)?;
                let Some(fu) = brep.face(fp.face)?.faceuse else {
                    return Ok(false);
                };
                let mut edge_count = 0_usize;
                for lu in eu1::faceuse_loopuses(brep, fu, false, None)? {
                    for eu in loopuse::edgeuses(brep, lu, None, None)? {
                        k.check_cancelled(OP)?;
                        edge_count += 1;
                        if !planar_trim_certifies(k, brep, plane, eu, cyl, RadialSide::Outside)? {
                            return Ok(false);
                        }
                    }
                }
                if edge_count == 0 {
                    return Ok(false);
                }
            }
            SurfaceKind::Sphere(_) | SurfaceKind::Torus(_) => {
                if !round_surface_certifies(k, &fp.surface, cyl, RadialSide::Outside)? {
                    return Ok(false);
                }
            }
            _ => return Ok(false),
        }
    }
    Ok(true)
}

/// The radial proof is optional. A failed proof or a bound above the witness's
/// upper bound leaves the bracket undecided. A caller's stop still propagates.
fn usable_radial_gap(clearance: Result<Option<f64>>, upper: f64) -> Result<Option<f64>> {
    match clearance {
        Ok(Some(gap)) if gap <= upper => Ok(Some(gap)),
        Err(e) if e.is_cancelled() => Err(e),
        _ => Ok(None),
    }
}

/// Whether the faces of `b` bound all its material: a manifold solid, or a body with no
/// material (an open surface). A region the kernel is unsure of is an error.
fn faces_bound_the_material(b: &Brep) -> Result<bool> {
    let mut material = false;
    for r in regions(b, None)? {
        material |= region_material(b, r)?;
    }
    Ok(!material || is_manifold_solid(b)?)
}

/// A hole in a planar trim can keep the patch boxes overlapping. Try two cylinders
/// about the *same* axis instead. Distance to the axis is 1-Lipschitz, so if every
/// point of one body has radius at most r and every point of the other at least R,
/// their distance is at least R - r. A single separating cylinder would allow touch.
///
/// Neither body has to be closed: the two tests bound each face with its edges, and the
/// space inside r and the space outside R each reach past both bodies without crossing
/// the other's faces, so neither lies in the other's material.
fn radial_clearance(
    k: &Kernel,
    a: &mut Brep,
    pa: &Prepared,
    b: &mut Brep,
    pb: &Prepared,
    tol: f64,
) -> Result<Option<f64>> {
    if !faces_bound_the_material(a)? || !faces_bound_the_material(b)? {
        return Ok(None);
    }
    let Some(scale) = box_union_scale(body_box(k, a)?, body_box(k, b)?) else {
        return Ok(None);
    };
    for wall in candidate_separating_cylinders(k, a, b, scale)? {
        // The wall is that of the body inside (a pin), or that of the one around it (a bore).
        let within = CylSpec {
            radius: round_down(round_down(wall.radius - tol) - 4.0 * wall.eps),
            ..wall
        };
        for inner in [wall, within] {
            k.check_cancelled(OP)?;
            // Account for the slack on both face tests. Round the certified radii
            // outwards and the difference down before comparing it with the reach.
            let r = round_up(inner.radius + inner.eps);
            let outer = CylSpec {
                radius: round_up(round_up(r + tol) + 2.0 * inner.eps),
                ..inner
            };
            let gap = round_down(round_down(outer.radius - outer.eps) - r);
            if !(inner.radius > 0.0 && gap.is_finite() && gap > tol) {
                continue;
            }
            if (body_inside_cylinder(k, a, pa, &inner, None)?
                && body_outside_cylinder(k, b, pb, &outer)?)
                || (body_inside_cylinder(k, b, pb, &inner, None)?
                    && body_outside_cylinder(k, a, pa, &outer)?)
            {
                return Ok(Some(gap));
            }
        }
    }
    Ok(None)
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
        if body_inside_cylinder(k, a, pa, cyl, None)? && body_outside_cylinder(k, b, pb, cyl)? {
            return Ok(true);
        }
        if body_inside_cylinder(k, b, pb, cyl, None)? && body_outside_cylinder(k, a, pa, cyl)? {
            return Ok(true);
        }
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::primitive::api_primitives::{create_box, create_cone};

    #[test]
    fn a_gap_ignores_locked_boxes_and_preserves_the_lock() {
        let mut k = Kernel::default();
        let mut a = create_box(&mut k, Point3::ZERO, 10.0, 10.0, 10.0).unwrap();
        let mut b = create_box(&mut k, Point3::new(3.0, 3.0, 3.0), 4.0, 4.0, 4.0).unwrap();
        let locked = crate::geom::extent3d::Extent3d::from_points(
            Point3::new(100.0, 0.0, 0.0),
            Point3::new(110.0, 10.0, 10.0),
        );
        a.set_locked_bounding_box(Some(locked));
        let identity = cad_geom::affine::IDENTITY;
        let placement = GapPlacement::new(&identity, &identity, 1e-6, 1e-5).unwrap();
        let gap = solid_gap(&k, &mut a, &mut b, &placement).unwrap();
        assert_eq!(gap.verdict, Verdict::Yes, "{gap:?}");
        assert_eq!(placement.answer(gap).unwrap().unwrap().distance, 0.0);
        assert_eq!(a.locked_bounding_box(), Some(locked));
    }

    #[test]
    fn restoring_the_gap_bounds_includes_rounding_at_the_distance_scale() {
        let identity = cad_geom::affine::IDENTITY;
        let mut placement = GapPlacement::new(&identity, &identity, 2e-14, f64::INFINITY).unwrap();
        // Even a small translation allowance rounds the two bound endpoints
        // outwards at the gap's scale.
        placement.rounding = 1e-15;
        let bounds = placement.world_bounds(100.0, 100.0);
        assert!(bounds.lo < 100.0 && bounds.hi > 100.0);
        assert!(!placement.precise(bounds));
    }

    #[test]
    fn distant_boxes_can_prove_separation_before_gap_precision_is_available() {
        let a = cad_geom::affine::translation([1.0, 0.0, 0.0]).unwrap();
        let b = cad_geom::affine::translation([1e10, 0.0, 0.0]).unwrap();
        let placement = GapPlacement::new(&a, &b, 1e-7, 1e-6).unwrap();
        let cube = Aabb3 {
            min: [0.0; 3].into(),
            max: [1.0; 3].into(),
        };
        assert!(!placement.can_measure());
        assert!(placement.boxes_apart((cube, 0.0), (cube, 0.0)).unwrap());
    }

    #[test]
    fn a_gap_refuses_world_witnesses_that_cannot_keep_its_precision() {
        let frame = cad_geom::affine::translation([1e12, 0.0, 0.0]).unwrap();
        let placement = GapPlacement::new(&frame, &frame, 1e-6, f64::INFINITY).unwrap();
        let p = Point3::new(1.0, 0.0, 0.0);
        let q = Point3::new(1.00005, 0.0, 0.0);
        let d = q.x - p.x;
        assert!(placement
            .answer(Contact {
                verdict: Verdict::Yes,
                lower: d,
                upper: d,
                witness: Some([p, q])
            })
            .is_err());
    }

    #[test]
    fn a_gap_witness_lifts_the_trim_instead_of_the_stored_edge() {
        let mut k = Kernel::default();
        let mut body = create_box(&mut k, Point3::ZERO, 10.0, 10.0, 10.0).unwrap();
        let prep = Prepared::new(&k, &body, Point3::ZERO).unwrap();
        let bottom = prep.faces.iter().find(|f| {
            matches!(f.surface.kind(), SurfaceKind::Plane(p) if p.position().z_axis().z.abs() == 1.0 && p.position().origin().z == 0.0)
        }).unwrap();
        let query = Point3::new(15.0, 5.0, 0.0);
        let foot = surface_closest_point(&k, &bottom.surface, query).unwrap();
        let witness = nearest_trim_point(&k, &mut body, bottom, foot.uvs[0])
            .unwrap()
            .unwrap();
        assert!(
            witness.distance(Point3::new(10.0, 5.0, 0.0)) < 1e-10,
            "{witness:?}"
        );
        let mut shift = Axis2Placement::IDENTITY;
        // The 3D edge curve can be stored a small distance from its trim.
        shift.translate(Vec3::new(1e-8, 0.0, 0.0));
        for id in body.edge_list().to_vec() {
            body.edge_mut(id)
                .unwrap()
                .curve
                .as_mut()
                .unwrap()
                .transform(&k, &shift, None)
                .unwrap();
        }
        let witness = nearest_trim_point(&k, &mut body, bottom, foot.uvs[0])
            .unwrap()
            .unwrap();
        assert!(
            witness.distance(Point3::new(10.0, 5.0, 0.0)) < 1e-10,
            "{witness:?}"
        );
    }

    #[test]
    fn a_trim_curve_charges_for_extracting_its_bezier_spans() {
        use crate::nurbs::crv_basic::Curve;
        use crate::nurbs::math::{CPoint, NOW};

        const SPANS: u32 = 32;
        let points = (0..=SPANS)
            .map(|x| CPoint::new(f64::from(x), 0.0, 0.0, NOW))
            .collect();
        let knots = [0.0]
            .into_iter()
            .chain((0..=SPANS).map(f64::from))
            .chain([f64::from(SPANS)])
            .collect();
        let trim = Curve::new(points, 1, knots).unwrap();
        let mut k = Kernel::default();
        // After extraction each axis-aligned span takes two polls: one for
        // the span and one for its single box. Extraction needs fuel too.
        k.set_cancel_token(crate::kernel::CancelToken::with_fuel(u64::from(2 * SPANS)));
        let error = nurb_parts(&trim, || k.check_cancelled("trim test")).unwrap_err();
        assert!(error.is_out_of_fuel(), "{error}");
    }

    #[test]
    fn trim_preparation_polls_inside_one_loop() {
        use crate::topology::trimming_tools::create_uv_trim_curves;

        let mut k = Kernel::default();
        let mut body = create_box(&mut k, Point3::ZERO, 10.0, 10.0, 10.0).unwrap();
        let face = body.face_list()[0];
        create_uv_trim_curves(&k, &mut body, face).unwrap();
        k.set_cancel_token(crate::kernel::CancelToken::after_polls(2));
        let error = trim_parts(&k, &body, face, true, || {
            k.check_cancelled("query::contact::penetration")
        })
        .unwrap_err();
        assert!(error.is_cancelled(), "{error}");
    }

    #[test]
    fn a_distant_plane_trim_keeps_its_sub_ulp_projection() {
        use crate::geom::vector2d::Vec2;

        let origin = Point3::new(1e12, 0.0, 0.0);
        let domain = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let plane = Plane::new(
            origin,
            Vec3::new(1.0, 1.0, 0.0),
            Vec3::new(-1.0, 1.0, 0.0),
            Vec2::new(1.0, 1.0),
            &domain,
        );
        let range = plane_trim_projection(&plane, &domain, origin, Vec3::X);
        let reach = 1.0 / 2.0_f64.sqrt();
        assert!(range.lo <= -reach && range.hi >= reach, "{range:?}");
        assert!(range.hi - range.lo < 2.0 * reach + 1e-12, "{range:?}");
    }

    #[test]
    fn plane_depth_sample_encloses_rounding_after_cancellation() {
        use crate::geom::{extent2d::Extent2d, vector2d::Vec2};

        let travel = 1e12;
        let plane = Plane::new(
            Point3::new(-travel, 0.0, 0.0),
            Vec3::X,
            Vec3::Y,
            Vec2::new(1.0 + f64::EPSILON, 1.0),
            &Extent2d::from_bounds(0.0, 0.0, 2.0 * travel, 1.0),
        );
        let uv = Point2::new(travel, 0.0);
        let evaluated = plane.evaluate_point(uv);
        let error = plane_sample_error(&plane, uv, evaluated);
        let displacement = (evaluated.x - travel * f64::EPSILON).abs();
        assert!(displacement > 1e-5 && error >= displacement && error < 1e-3);
    }

    #[test]
    fn slab_depth_witness_cannot_skip_an_off_centre_void() {
        use crate::boolean::api_brep::boolean_difference;

        let mut k = Kernel::default();
        let mut solid = create_box(&mut k, Point3::ZERO, 10.0, 10.0, 10.0).unwrap();
        let outer = [
            (Vec3::X, 0.0, 10.0),
            (Vec3::Y, 0.0, 10.0),
            (Vec3::Z, 0.0, 10.0),
        ];
        let prepared = Prepared::for_depth(&k, &solid, Point3::ZERO).unwrap();
        let query = BrepQuery::of_brep(&solid);
        let slabs = depth_slabs(&k, &mut solid, &prepared, &query, &outer, 1e-5, 1e-4)
            .unwrap()
            .unwrap();
        let (lo, hi) = slab_point_depth(&slabs, Point3::new(1.0, 5.0, 5.0));
        assert!(lo <= 1.0 && hi >= 1.0 && hi - lo < 1e-6, "[{lo}, {hi}]");
        let (_, outside) = slab_point_depth(&slabs, Point3::new(-1.0, 5.0, 5.0));
        assert!((-1.0..-0.999999).contains(&outside), "{outside}");

        let void = create_box(&mut k, Point3::new(1.0, 1.0, 1.0), 2.0, 2.0, 2.0).unwrap();
        let mut hollow = boolean_difference(&mut k, solid, void).unwrap();
        let prepared = Prepared::for_depth(&k, &hollow, Point3::ZERO).unwrap();
        let query = BrepQuery::of_brep(&hollow);
        assert!(
            depth_slabs(&k, &mut hollow, &prepared, &query, &outer, 1e-5, 1e-4)
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn a_shallow_taper_does_not_have_a_constant_radial_depth() {
        let mut k = Kernel::default();
        let base = 4.0;
        let top = base - 1e-7;
        let height = 1e7;
        let body = create_cone(&mut k, Point3::ZERO, base, top, height).unwrap();
        let prepared = Prepared::new(&k, &body, Point3::ZERO).unwrap();
        let face = prepared
            .faces
            .iter()
            .find(|f| matches!(f.surface.kind(), SurfaceKind::Cone(c) if c.is_cylinder() && c.semi_angle_deg() != 0.0))
            .unwrap();
        assert_eq!(body.face_list().len(), 3);
        assert_eq!(body.edge_list().len(), 3);
        assert_eq!(body.vertex_list().len(), 2);
        assert_eq!(body.shells().len(), 2);
        let outer = CylSpec {
            origin: Point3::ZERO,
            axis: Vec3::Z,
            u: Vec3::X,
            v: Vec3::Y,
            radius: base + 1.0,
            eps: 0.0,
        };
        // The narrow end is farther inside the enclosing cylinder than the base.
        assert!(cylindrical_depth(face, &[outer]) >= outer.radius - top);
    }

    #[test]
    fn thin_projected_ellipse_keeps_its_minor_radius_in_the_bound() {
        let minor = 1.1e-8;
        let (lo, hi) = ellipse_2d_radius_bounds([1.0, 0.0], [0.0, minor]);
        assert!(
            0.0 < lo && lo <= minor && hi >= 1.0 && hi.is_finite(),
            "radial bounds [{lo}, {hi}]"
        );
    }

    #[test]
    fn cylindrical_enclosure_polls_inside_the_face_hulls() {
        let mut k = Kernel::default();
        let mut body = create_box(&mut k, Point3::ZERO, 10.0, 10.0, 10.0).unwrap();
        let prepared = Prepared::new(&k, &body, Point3::ZERO).unwrap();
        assert_eq!(prepared.faces.len(), 6);
        let cylinder = CylSpec {
            origin: Point3::ZERO,
            axis: Vec3::Z,
            u: Vec3::X,
            v: Vec3::Y,
            radius: 100.0,
            eps: 0.0,
        };
        // Its large cylinder encloses every face's piece. Counting only faces
        // leaves this budget unspent. Counting the pieces reaches cancellation.
        k.set_cancel_token(crate::kernel::CancelToken::after_polls(7));
        let error = body_inside_cylinder(&k, &mut body, &prepared, &cylinder, None).unwrap_err();
        assert!(error.is_cancelled(), "{error}");
    }

    /// Two points 3, 4 and 12 apart along the axes are 13 apart; the bound is just below. At
    /// 1e155 the square is past the largest number, at 2e-162 it is below the smallest: the
    /// bound stays below the distance there too (it was infinite, and 2.2e-162).
    #[test]
    fn the_distance_of_boxes_is_never_above_it() {
        let point = |x: f64, y: f64, z: f64| ([x, y, z], [x, y, z]);
        let origin = point(0.0, 0.0, 0.0);
        let d = boxes_apart(origin, point(3.0, 4.0, 12.0));
        assert!(d <= 13.0 && d > 13.0 - 1e-12, "{d}");
        let d = boxes_apart(point(1.0, 1.0, 1.0), ([0.0; 3], [2.0; 3]));
        assert!(d == 0.0, "{d}");
        let d = boxes_apart(origin, point(1e155, 0.0, 0.0));
        assert!(d <= 1e155 && d > 0.999_999e155, "{d:e}");
        let d = boxes_apart(origin, point(0.0, 2e-162, 0.0));
        assert!(d <= 2e-162 && d > 1.999_999e-162, "{d:e}");
        let d = boxes_apart(origin, point(0.0, 0.0, 1e-200));
        assert!(d <= 1e-200 && d > 0.999_999e-200, "{d:e}");
    }

    #[test]
    fn radial_proof_failure_leaves_contact_undecided_but_preserves_cancellation() {
        let failure = SolidError::invalid_input(OP, "cylinder unavailable");
        assert_eq!(usable_radial_gap(Err(failure), 0.25), Ok(None));
        assert_eq!(usable_radial_gap(Ok(None), 0.25), Ok(None));
        assert_eq!(usable_radial_gap(Ok(Some(0.26)), 0.25), Ok(None));
        assert_eq!(usable_radial_gap(Ok(Some(0.25)), 0.25), Ok(Some(0.25)));
        for stop in [
            SolidError::cancelled(OP),
            SolidError::OutOfFuel {
                operation: OP,
                spent: 1,
                limit: 1,
            },
        ] {
            assert_eq!(usable_radial_gap(Err(stop.clone()), 0.25), Err(stop));
        }
    }

    #[test]
    fn depth_at_a_point_stops_projecting_at_the_work_limit() {
        let mut k = Kernel::default();
        let origin = Point3::new(0.0, 0.0, 0.0);
        let mut target = create_box(&mut k, origin, 10.0, 10.0, 10.0).unwrap();
        let prepared = Prepared::for_depth(&k, &target, origin).unwrap();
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
        let (lower, _, _, done) = bracket(
            &k,
            &mut Side::still(&k, &mut a, &pa).unwrap(),
            &mut Side::still(&k, &mut b, &pb).unwrap(),
            0.00346,
            999,
            Projection::AtTrim,
            None,
            &|lo, _| lo > 0.00346,
        )
        .unwrap();
        assert!(done, "the pair limit was reached");
        assert!((lower - 0.005).abs() < 1e-9, "lower={lower}");
        assert_eq!(
            meets(&k, &mut a, &mut b, 0.00346).unwrap().verdict,
            Verdict::No
        );
    }

    #[test]
    fn a_plate_turning_into_a_blocks_edge_is_measured_from_that_edge() {
        // A plate 100 x 4 x 50 hinged on the z axis swings toward a block whose edge stands at
        // (80, 30). The plate's far face is the plane y cos t - x sin t = 4, so that edge is
        // 30 cos t - 80 sin t - 4 from it, and past the edge the two overlap.
        let touch = det::atan2(30.0, 80.0) - det::asin(4.0 / det::hypot(80.0, 30.0));
        let identity = cad_geom::affine::IDENTITY;
        let scale = 112.0;
        for t in [
            0.0,
            0.1,
            0.3,
            touch - 1e-3,
            touch - 1e-6,
            touch - 1e-8,
            touch + 1e-6,
            touch + 1e-3,
        ] {
            let (sin, cos) = (det::sin(t), det::cos(t));
            let turned = [
                [cos, sin, 0.0, 0.0],
                [-sin, cos, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
                [0.0, 0.0, 0.0, 1.0],
            ];
            let expected = (30.0 * cos - 80.0 * sin - 4.0).max(0.0);
            for plate_first in [true, false] {
                let mut k = Kernel::default();
                let mut plate = create_box(&mut k, Point3::ZERO, 100.0, 4.0, 50.0).unwrap();
                crate::topology::brep::mirror::transform_matrix(&mut k, &mut plate, &turned, false)
                    .unwrap();
                let mut block =
                    create_box(&mut k, Point3::new(60.0, 30.0, 0.0), 20.0, 20.0, 50.0).unwrap();
                let precision = scale * 1e-6 / 8.0;
                let placement =
                    GapPlacement::new(&identity, &identity, precision, f64::INFINITY).unwrap();
                // Setting up two boxes takes about 730 polls.
                k.set_cancel_token(crate::kernel::CancelToken::with_fuel(1_200));
                let (a, b) = if plate_first {
                    (&mut plate, &mut block)
                } else {
                    (&mut block, &mut plate)
                };
                let gap = solid_gap(&k, a, b, &placement).unwrap();
                let at = format!("{t} plate first {plate_first}: {gap:?}, expected {expected}");
                assert_eq!(gap.verdict, Verdict::Yes, "{at}");
                assert!(
                    gap.lower <= expected + 1e-12 && expected - 1e-12 <= gap.upper,
                    "{at}"
                );
                assert!(gap.upper - gap.lower <= precision, "{at}");
            }
        }
    }

    /// A block with a bore of radius `bore` along z through it, from z = 0 to 10.
    fn bored_block(k: &mut Kernel, bore: f64) -> Brep {
        use crate::boolean::api_brep::boolean_difference;
        use crate::primitive::api_primitives::create_cylinder;
        let block = create_box(k, Point3::new(-20.0, -20.0, 0.0), 40.0, 40.0, 10.0).unwrap();
        let hole = create_cylinder(k, Point3::new(0.0, 0.0, -1.0), bore, 12.0).unwrap();
        boolean_difference(k, block, hole).unwrap()
    }

    /// The gap of `a` and `b` to a thousandth of `size`, within `fuel` polls.
    fn rough_gap(k: &mut Kernel, a: &mut Brep, b: &mut Brep, size: f64, fuel: u64) -> Contact {
        let identity = cad_geom::affine::IDENTITY;
        let placement =
            GapPlacement::new(&identity, &identity, size * 1e-3, f64::INFINITY).unwrap();
        k.set_cancel_token(crate::kernel::CancelToken::with_fuel(fuel));
        let gap = solid_gap(k, a, b, &placement).unwrap();
        k.set_cancel_token(crate::kernel::CancelToken::after_polls(u64::MAX));
        gap
    }

    #[test]
    fn a_trim_without_a_proved_box_leaves_out_no_piece() {
        use crate::curve::offset_curve::OffsetCurve;
        use crate::topology::trimming_tools::create_uv_trim_curves;
        // The box of an offset curve is that of points along it: a piece it leaves out may hold a
        // part of the face.
        let mut k = Kernel::default();
        let mut body = create_box(&mut k, Point3::ZERO, 10.0, 10.0, 10.0).unwrap();
        let face = body.face_list()[0];
        create_uv_trim_curves(&k, &mut body, face).unwrap();
        let trims = |k: &Kernel, body: &Brep| trim_parts(k, body, face, true, || Ok(())).unwrap();
        assert!(trims(&k, &body).is_some());
        let fu = body.face(face).unwrap().faceuse.unwrap();
        let lu = eu1::faceuse_loopuses(&body, fu, false, None).unwrap()[0];
        let eu = loopuse::edgeuses(&body, lu, None, None).unwrap()[0];
        let (straight, holder) = eu1::uv_trim_curve(&body, eu).unwrap();
        let straight = straight.unwrap().copy(&k).unwrap();
        let along = straight.natural_interval();
        let beside = OffsetCurve::new(2, straight, along, Vec3::Z, 0.0, true).unwrap();
        body.edgeuse_mut(holder.unwrap()).unwrap().uv_trim_curve = Some(Curve::from(beside));
        assert!(trims(&k, &body).is_none());
        assert!(Prepared::new(&k, &body, Point3::ZERO).unwrap().faces[0]
            .trims
            .is_none());
    }

    #[test]
    fn a_direction_whose_square_rounds_away_gives_no_gap_too_large() {
        // Two ranges one unit of length apart along x, for lengths of the direction whose squares
        // are ordinary numbers, a few of the smallest number, and none.
        for u in [1.0, 2.5e-162, 1e-170, 1e170] {
            let gap = extents_apart((0.0, 0.0), (u, u), [u, 0.0, 0.0]);
            assert!(gap <= 1.0, "{u}: {gap}");
        }
    }

    #[test]
    fn a_ball_in_its_socket_is_measured_from_the_rim() {
        use crate::boolean::api_brep::boolean_difference;
        use crate::primitive::api_primitives::create_sphere;
        // A ball of radius 10 in a socket of radius 10.4 cut into a block's top at z = 0, and slid
        // out by t: nearest the rim, sqrt(10.4^2 + t^2) - 10. The top's plane runs on into the
        // ball, and 150000 polls did not tell the two apart.
        for t in [0.0, 1.0, 4.0] {
            let mut k = Kernel::default();
            let block =
                create_box(&mut k, Point3::new(-16.0, -16.0, -18.0), 32.0, 32.0, 18.0).unwrap();
            let hollow = create_sphere(&mut k, Point3::ZERO, 10.4).unwrap();
            let mut socket = boolean_difference(&mut k, block, hollow).unwrap();
            let mut ball = create_sphere(&mut k, Point3::new(0.0, 0.0, t), 10.0).unwrap();
            let gap = rough_gap(&mut k, &mut socket, &mut ball, 35.0, 20_000);
            let expected = det::hypot(10.4, t) - 10.0;
            assert_eq!(gap.verdict, Verdict::Yes, "{t}: {gap:?}");
            assert!(
                gap.lower <= expected && (gap.upper - expected).abs() < 1e-8,
                "{t}: {gap:?}, expected {expected}"
            );
            assert!(gap.upper - gap.lower <= 0.035, "{t}: {gap:?}");
        }
    }

    #[test]
    fn a_cone_just_clear_of_its_pocket_is_told_apart_at_its_rim() {
        use crate::boolean::api_brep::boolean_difference;
        // A cone of half-angle atan(1/2) above a pocket of the same angle, lifted by h along the
        // axis: h / sqrt(5) clear all round. The plane of its base runs on past the rim into the
        // pocket's wall, nearer to the rim than the hull of a sixty-fourth of the circle is, 0.02.
        for lift in [1e-3, 1e-2, 0.05] {
            let mut k = Kernel::default();
            let block =
                create_box(&mut k, Point3::new(-25.0, -25.0, 0.0), 50.0, 50.0, 38.0).unwrap();
            let hollow = create_cone(&mut k, Point3::new(0.0, 0.0, 2.0), 0.0, 19.0, 38.0).unwrap();
            let pocket = boolean_difference(&mut k, block, hollow).unwrap();
            let at = Point3::new(0.0, 0.0, 2.0 + lift);
            let cone = create_cone(&mut k, at, 0.0, 16.0, 32.0).unwrap();
            let mut pocket = GapBody::new(&k, pocket).unwrap();
            let mut cone = GapBody::new(&k, cone).unwrap();
            let clear = lift / 5.0_f64.sqrt();
            let identity = cad_geom::affine::IDENTITY;
            for (cutoff, wanted) in [(0.5 * clear, Verdict::No), (2.0 * clear, Verdict::Yes)] {
                let placement = GapPlacement::new(&identity, &identity, 1e-5, cutoff)
                    .unwrap()
                    .settling_for(0.16, 0);
                k.set_cancel_token(crate::kernel::CancelToken::with_fuel(10_000));
                let gap = placed_gap(&k, &mut pocket, &mut cone, &placement)
                    .unwrap()
                    .unwrap();
                assert_eq!(gap.verdict, wanted, "{lift} at {cutoff}: {gap:?}");
                assert!(
                    gap.lower <= clear + 1e-9 && clear - 1e-9 <= gap.upper,
                    "{lift}: {gap:?}"
                );
            }
        }
    }

    #[test]
    fn a_body_lets_the_cells_of_its_searches_go_past_the_most_it_keeps() {
        use crate::boolean::api_brep::boolean_difference;
        // The cone of the test above, 0.01 above its pocket. Every cell split off is counted once,
        // however many searches split it.
        fn cells(body: &GapBody) -> usize {
            let mut open: Vec<Arc<FaceCell>> = body.cells.iter().flatten().cloned().collect();
            let mut count = 0;
            while let Some(cell) = open.pop() {
                count += 1;
                open.extend(cell.parts.get().into_iter().flatten().cloned());
            }
            count
        }
        let mut k = Kernel::default();
        let block = create_box(&mut k, Point3::new(-25.0, -25.0, 0.0), 50.0, 50.0, 38.0).unwrap();
        let hollow = create_cone(&mut k, Point3::new(0.0, 0.0, 2.0), 0.0, 19.0, 38.0).unwrap();
        let pocket = boolean_difference(&mut k, block, hollow).unwrap();
        let cone = create_cone(&mut k, Point3::new(0.0, 0.0, 2.01), 0.0, 16.0, 32.0).unwrap();
        let mut pocket = GapBody::new(&k, pocket).unwrap();
        let mut cone = GapBody::new(&k, cone).unwrap();
        // 0.01 / sqrt(5) = 0.0045 apart, so further than 0.002: only cells much smaller than the rim
        // tell that.
        let identity = cad_geom::affine::IDENTITY;
        let placement = GapPlacement::new(&identity, &identity, 1e-5, 0.002)
            .unwrap()
            .settling_for(0.16, 0);
        let gap = |a: &mut GapBody, b: &mut GapBody| {
            let gap = placed_gap(&k, a, b, &placement).unwrap().unwrap();
            assert_eq!(gap.verdict, Verdict::No, "{gap:?}");
        };
        let made = [cells(&pocket), cells(&cone)];
        gap(&mut pocket, &mut cone);
        let kept = [pocket.kept, cone.kept];
        assert!(kept[0] + kept[1] > 0);
        gap(&mut pocket, &mut cone);
        assert_eq!([pocket.kept, cone.kept], kept);
        for (body, (made, kept)) in [&mut pocket, &mut cone]
            .into_iter()
            .zip(made.into_iter().zip(kept))
        {
            assert_eq!(cells(body), made + kept);
            body.keep(&k, MAX_KEPT_CELLS - kept).unwrap();
            assert_eq!(cells(body), made + kept);
            body.keep(&k, 1).unwrap();
            assert_eq!((cells(body), body.kept), (made, 0));
        }
        gap(&mut pocket, &mut cone);
        assert_eq!([pocket.kept, cone.kept], kept);
    }

    #[test]
    fn a_pin_across_a_shaft_is_measured_from_the_hole_in_it() {
        use crate::boolean::api_brep::boolean_difference;
        use crate::primitive::api_primitives::{create_cylinder, create_cylinder_on};
        // A pin of radius 3.6 in a hole of radius 4 across a shaft of radius 10, 0.4 apart all
        // round. The hole's rim lies on the shaft's curved face, which runs on over the pin.
        let mut k = Kernel::default();
        let across = Axis2Placement::new(
            Point3::new(-15.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            Vec3::new(0.0, 0.0, 1.0),
        );
        let shaft = create_cylinder(&mut k, Point3::new(0.0, 0.0, -20.0), 10.0, 40.0).unwrap();
        let hole = create_cylinder_on(&mut k, &across, 4.0, 30.0).unwrap();
        let mut shaft = boolean_difference(&mut k, shaft, hole).unwrap();
        let mut pin = create_cylinder_on(&mut k, &across, 3.6, 30.0).unwrap();
        let gap = rough_gap(&mut k, &mut shaft, &mut pin, 49.0, 60_000);
        assert_eq!(gap.verdict, Verdict::Yes, "{gap:?}");
        assert!(
            gap.lower <= 0.4 + 1e-9 && (gap.upper - 0.4).abs() < 1e-6,
            "{gap:?}"
        );
        assert!(gap.upper - gap.lower <= 0.049, "{gap:?}");
    }

    #[test]
    fn a_body_kept_in_its_own_frame_has_the_gaps_of_the_moved_body() {
        use crate::primitive::api_primitives::create_cylinder;
        // A pin of radius 5.6 in a bore of radius 6, 0.4 apart, and the same pin lifted off the
        // block's top at z = 10 by 3: where both stand turned and 2 m away. Then the pin pushed 1
        // to the side, 0.6 into the block.
        let mut k = Kernel::default();
        let mut block = {
            let block = bored_block(&mut k, 6.0);
            GapBody::new(&k, block).unwrap()
        };
        let pin = create_cylinder(&mut k, Point3::new(0.0, 0.0, 2.0), 5.6, 6.0).unwrap();
        let mut pin = GapBody::new(&k, pin).unwrap();
        let (sin, cos) = (0.6, 0.8);
        let place = |x: f64, z: f64| {
            // (turned about x, then moved)
            [
                [1.0, 0.0, 0.0, 0.0],
                [0.0, cos, sin, 0.0],
                [0.0, -sin, cos, 0.0],
                [1845.0 + x, -1890.0 - sin * z, 1712.0 + cos * z, 1.0],
            ]
        };
        for (x, z, expected) in [
            (0.0, 0.0, 0.4),
            (0.0, 11.0, det::hypot(3.0, 0.4)),
            (1.0, 0.0, 0.0),
        ] {
            let placement = GapPlacement::new(&place(0.0, 0.0), &place(x, z), 5e-6, f64::INFINITY)
                .unwrap()
                .settling_for(0.04, 0);
            assert!(placement.settles_at_once());
            let gap = placed_gap(&k, &mut block, &mut pin, &placement)
                .unwrap()
                .unwrap();
            let (distance, error, [p, q]) = placement.answer(gap).unwrap().unwrap().into_parts();
            assert!(
                (distance - expected).abs() < 1e-6 && error <= 0.04,
                "{x} {z}: {distance}"
            );
            let between = Point3::new(p[0], p[1], p[2]).distance(Point3::new(q[0], q[1], q[2]));
            assert!((between - distance).abs() < 1e-6, "{x} {z}: {p:?} {q:?}");
            // Within 1e-5 of each other only where they overlap, whichever is asked first.
            for flip in [false, true] {
                let near = GapPlacement::new(&place(0.0, 0.0), &place(x, z), 5e-6, 1e-5)
                    .unwrap()
                    .settling_for(0.04, 0);
                let back = GapPlacement::new(&place(x, z), &place(0.0, 0.0), 5e-6, 1e-5)
                    .unwrap()
                    .settling_for(0.04, 0);
                let gap = if flip {
                    placed_gap(&k, &mut pin, &mut block, &back)
                } else {
                    placed_gap(&k, &mut block, &mut pin, &near)
                };
                let met = gap.unwrap().unwrap().verdict;
                let wanted = if expected == 0.0 {
                    Verdict::Yes
                } else {
                    Verdict::No
                };
                assert_eq!(met, wanted, "{x} {z} {flip}");
            }
        }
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
            ..TrimPart::default()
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
            let (lower, upper, _, done) = bracket(
                &k,
                &mut Side::still(&k, &mut a, &pa).unwrap(),
                &mut Side::still(&k, &mut b, &pb).unwrap(),
                tol,
                1 << 15,
                Projection::AtTrim,
                None,
                &|lo, up| up <= tol || lo > tol,
            )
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

    /// A bar along x whose far end, from x = 20, is a stack of `n` discs of two radii.
    fn bar_with_discs(k: &mut Kernel, n: usize) -> Brep {
        use crate::boolean::api_brep::boolean_union;
        use crate::primitive::api_primitives::create_cylinder;
        let mut bar = create_box(k, Point3::new(0.0, -1.0, -1.0), 30.0, 2.0, 2.0).unwrap();
        for i in 0..n {
            let z = 1.0 + i as f64;
            let radius = if i % 2 == 0 { 3.0 } else { 2.0 };
            let disc = create_cylinder(k, Point3::new(25.0, 0.0, z - 0.25), radius, 1.25).unwrap();
            bar = boolean_union(k, bar, disc).unwrap();
        }
        bar
    }

    /// The whole search, as `meets` was before it looked near the other body first.
    fn whole_search(k: &Kernel, a: &mut Brep, b: &mut Brep, tol: f64) -> Contact {
        let pa = Prepared::new(k, a, common_origin(k, a, b).unwrap()).unwrap();
        meets_prepared(k, a, &pa, b, tol).unwrap()
    }

    #[test]
    fn a_contact_at_one_end_is_found_on_the_faces_there() {
        let mut k = Kernel::default();
        let mut bar = bar_with_discs(&mut k, 12);
        let mut block = create_box(&mut k, Point3::new(-4.0, -5.0, -5.0), 5.0, 10.0, 10.0).unwrap();
        let polls = |k: &mut Kernel, f: &mut dyn FnMut(&Kernel) -> Contact| {
            let count = crate::kernel::CancelToken::after_polls(u64::MAX);
            k.set_cancel_token(count.clone());
            let contact = f(k);
            assert_eq!(contact.verdict, Verdict::Yes, "{contact:?}");
            count.polls().unwrap()
        };
        let whole = polls(&mut k, &mut |k| whole_search(k, &mut bar, &mut block, 1e-3));
        let near = polls(&mut k, &mut |k| {
            meets(k, &mut bar, &mut block, 1e-3).unwrap()
        });
        assert!(
            2 * near < whole,
            "{near} checks for a stop near the block, {whole} in all"
        );
        let contact = meets(&k, &mut bar, &mut block, 1e-3).unwrap();
        assert_eq!(contact.lower, 0.0, "the faces left out may be anywhere");
        let [p, q] = contact.witness.unwrap();
        assert!(
            distance_up(p, q) <= 1e-3 && p.x <= 1.0 + 1e-3,
            "{p:?} {q:?}"
        );
    }

    #[test]
    fn a_body_just_out_of_reach_and_one_inside_are_decided_as_before() {
        let mut k = Kernel::default();
        let mut bar = bar_with_discs(&mut k, 2);
        // The bar starts at x = 0: blocks that end 0.0011 and 0.0009 before it.
        for (gap, verdict) in [(0.0011, Verdict::No), (0.0009, Verdict::Yes)] {
            let corner = Point3::new(-5.0 - gap, -5.0, -5.0);
            let mut block = create_box(&mut k, corner, 5.0, 10.0, 10.0).unwrap();
            assert_eq!(
                meets(&k, &mut bar, &mut block, 1e-3).unwrap().verdict,
                verdict
            );
            assert_eq!(
                meets(&k, &mut block, &mut bar, 1e-3).unwrap().verdict,
                verdict
            );
        }
        // The side of the disc of radius 3 about x = 25, whose box alone reaches these blocks.
        for (gap, verdict) in [(0.0011, Verdict::No), (0.0009, Verdict::Yes)] {
            let corner = Point3::new(28.0 + gap, -0.5, 1.2);
            let mut block = create_box(&mut k, corner, 1.0, 1.0, 0.5).unwrap();
            assert_eq!(
                meets(&k, &mut bar, &mut block, 1e-3).unwrap().verdict,
                verdict
            );
            assert_eq!(
                meets(&k, &mut block, &mut bar, 1e-3).unwrap().verdict,
                verdict
            );
        }
        // Wholly inside the bar, near none of its faces but the sides: no boundaries touch.
        let mut inside = create_box(&mut k, Point3::new(5.0, -0.5, -0.5), 1.0, 1.0, 1.0).unwrap();
        assert_eq!(
            meets(&k, &mut bar, &mut inside, 1e-3).unwrap().verdict,
            Verdict::Yes
        );
        assert_eq!(
            meets(&k, &mut inside, &mut bar, 1e-3).unwrap().verdict,
            Verdict::Yes
        );
        // The box of the bar with its discs reaches this block, and no face of the bar does.
        let mut beside = create_box(&mut k, Point3::new(5.0, -0.5, 2.0), 1.0, 1.0, 0.5).unwrap();
        assert_eq!(
            meets(&k, &mut bar, &mut beside, 1e-3).unwrap().verdict,
            Verdict::No
        );
    }

    /// A gap that equals the tolerance to rounding is undecided, and looking near the other body
    /// first must not turn that into an answer: Join passes such a body over (#35653).
    #[test]
    fn a_gap_at_the_tolerance_itself_stays_undecided() {
        let mut k = Kernel::default();
        let mut bar = bar_with_discs(&mut k, 2);
        let gap = 0.0014;
        let corner = Point3::new(-5.0 - gap, -5.0, -5.0);
        let mut block = create_box(&mut k, corner, 5.0, 10.0, 10.0).unwrap();
        let mut undecided = 0;
        for ulps in -8..=8 {
            let tol = gap + f64::from(ulps) * 1e-16;
            let before = whole_search(&k, &mut bar, &mut block, tol);
            let now = meets(&k, &mut bar, &mut block, tol).unwrap();
            assert_eq!(now.verdict, before.verdict, "{tol}");
            assert_eq!(
                (now.lower, now.upper),
                (before.lower, before.upper),
                "{tol}"
            );
            undecided += usize::from(before.verdict == Verdict::Undecided);
        }
        assert!(undecided > 0, "no tolerance here is left undecided");
    }

    #[test]
    fn a_first_look_that_fails_leaves_the_answer_to_the_whole_search() {
        let failure = SolidError::invalid_input(OP, "no such piece");
        assert_eq!(unless_stopped::<f64>(Err(failure)), Ok(None));
        assert_eq!(unless_stopped(Ok(0.25)), Ok(Some(0.25)));
        for stop in [
            SolidError::cancelled(OP),
            SolidError::OutOfFuel {
                operation: OP,
                spent: 1,
                limit: 1,
            },
        ] {
            assert_eq!(unless_stopped::<f64>(Err(stop.clone())), Err(stop));
        }
    }

    #[test]
    fn faces_set_aside_go_back_to_their_places() {
        let mut k = Kernel::default();
        let b = bar_with_discs(&mut k, 2);
        let mut prep = Prepared::new(&k, &b, Point3::ZERO).unwrap();
        let places = |p: &Prepared| p.faces.iter().map(|f| f.face).collect::<Vec<_>>();
        let all = places(&prep);
        for pattern in [0b1011_0110_u32, 0, u32::MAX, 1, 0b10, 0b0111_0001] {
            let keep: Vec<bool> = (0..all.len())
                .map(|i| pattern >> (i % 32) & 1 == 1)
                .collect();
            let aside = prep.set_aside(&keep);
            assert_eq!(aside.len(), keep.iter().filter(|k| !**k).count());
            prep.put_back(aside);
            assert_eq!(places(&prep), all, "{pattern:b}");
        }
    }

    /// Pairs of bodies placed at random about the tolerance: looking near the other body first
    /// answers as the whole search does.
    #[test]
    fn random_pairs_about_the_reach_are_answered_as_by_the_whole_search() {
        use crate::primitive::api_primitives::{create_cylinder, create_sphere};
        let mut seed = 46066_u64;
        let mut random = || {
            // splitmix64
            seed = seed.wrapping_add(0x9e37_79b9_7f4a_7c15);
            let mut z = seed;
            z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            ((z ^ (z >> 31)) >> 11) as f64 / (1_u64 << 53) as f64
        };
        let mut k = Kernel::default();
        let mut bar = bar_with_discs(&mut k, 12);
        let mut bored = bored_block(&mut k, 6.0);
        let (mut seen, mut short) = ([0_usize; 3], 0_usize);
        for turn in 0..1000 {
            let size = 0.5 + 4.0 * random();
            let at = Point3::new(
                // (every other one at the end without discs)
                if turn % 2 == 0 { 12.0 } else { 40.0 } * random() - 8.0,
                14.0 * random() - 7.0,
                14.0 * random() - 7.0,
            );
            let mut other = match turn % 4 {
                0 => create_box(&mut k, at, size, 0.5 * size, 2.0 * size),
                1 => create_sphere(&mut k, at, size),
                2 => create_cylinder(&mut k, at, size, 3.0),
                _ => create_cone(&mut k, at, size, 0.5 * size, 2.0),
            }
            .unwrap();
            let body = if turn % 3 == 0 { &mut bored } else { &mut bar };
            let apart = boundary_distance(&k, body, &mut other, 1e-4).unwrap().upper;
            let share = [0.3, 0.6, 0.999, 1.0, 1.001, 1.9, 2.1, 4.0][turn % 8];
            let tol = (apart * share).clamp(1e-6, 1.0);
            let before = whole_search(&k, body, &mut other, tol).verdict;
            let now = meets(&k, body, &mut other, tol).unwrap().verdict;
            assert_eq!(now, before, "pair {turn}: {apart} apart, tolerance {tol}");
            let boxes = (body_box(&k, body).unwrap(), body_box(&k, &other).unwrap());
            let origin = box_pair_origin(boxes.0, boxes.1);
            let mut pa = Prepared::new(&k, body, origin).unwrap();
            let mut pb = Prepared::new(&k, &other, origin).unwrap();
            let first =
                met_near_the_other(&k, (body, &mut pa), (&mut other, &mut pb), boxes, tol).unwrap();
            short += usize::from(first.is_some());
            seen[match before {
                Verdict::Yes => 0,
                Verdict::No => 1,
                Verdict::Undecided => 2,
            }] += 1;
        }
        assert!(
            seen[0] > 100 && seen[1] > 100 && short > 50,
            "yes, no, undecided: {seen:?}, {short} by the first look"
        );
    }
}
