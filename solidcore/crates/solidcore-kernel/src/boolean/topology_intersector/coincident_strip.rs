//! Not upstream (#15718, replacing WR-614's removal, tangency-labs/solidcore#1794): the
//! crossing line of two planar faces that lie within the intersection tolerance of each
//! other wherever both exist beside it is no event, decided from the operands' geometry
//! before the face pair is intersected.
//!
//! Two planes crossing at a small angle θ meet in a line fixed only to `tol / sin θ`.
//! The signed distance to a plane is affine in the point: zero on the crossing line,
//! growing linearly to either side. The rule is for a crossing through both faces: each
//! has an edge end strictly on either side of it, beyond the end's slack (below). Two faces that meet only along their
//! boundaries (a shared edge, from opposite sides, at any angle) have no pieces beside the
//! line to pair, and are intersected as upstream does. Take each side of the crossing.
//! When on both sides one of the two faces lies, over the whole face, within the
//! intersection tolerance of the other face's plane, then every point where both faces
//! exist beside the crossing lies within that tolerance of the other face. The two face
//! pieces form one coincident pair and the crossing is a line where two coincident pieces
//! cross within their tolerance, not a feature: the face pair makes no curve, no edge
//! definition and no vertex definitions for it ([`crossing_inside_coincident_pair`]).
//! Where both faces go on past the tolerance on one side, the crossing is an exit and
//! stays.
//!
//! Upstream makes the crossing an edge definition. Its end vertices, a tolerance or less
//! from the bounds' vertices, are picked per B-rep (`SmProtoVertex::GetFinalVertex`) and
//! never related by `SetRelationships`, so `SmMerge::MakeFaceuse` fails on the edge's
//! inconsistent vertex mates (`SM_ERR`); or its ends make a chain of points pairwise
//! within the tolerance that no vertex covers. WR-614 removed the crossing's edge
//! definition after the intersection, which left its end vertex definitions (a dangling
//! edge in each end face) and missed the crossing once the classification had read it as
//! running along the bounds; it also required the bounds to run parallel to the crossing
//! and farther from it than the tolerance. Deciding the rule up front, from the planes and
//! the faces' boundaries, removes all three.
//!
//! The decision is a certificate over the whole face, not a sample and not an assumption
//! about its shape. A face is compact, so the supremum of an affine function over it is
//! reached on its boundary (inner loops included: they are checked too, and need not be).
//! Each boundary edge lies in the convex hull of its hull points (a line's ends, a
//! B-spline's control points; tangency-labs/solidcraft#16146's enclosures, with their
//! coordinate errors). So when every hull point of every edge of the face is closer to the
//! other plane than the tolerance on that side, with its error and the distance's rounding
//! added, every point of the face is. Holes, reentrant notches and bowed edges cannot break
//! this: it bounds the face, not one edge beside the line. A face with an edge whose curve
//! has no certain hull never qualifies, and a NaN anywhere refuses. The face itself is the
//! region of its own plane its trims bound, which the edge curves follow only to the edge's
//! tolerance and their offset from that plane: both are added to each hull point's error
//! (`boundary_slack`), so a grown edge tolerance or an edge off its plane cannot hide a
//! crossing.
//!
//! The ends of a crossing that stays (not upstream; own design): the crossing is fixed
//! only to `tol / sin θ` across a strip bounded by edges of the two faces, so at each end
//! of it the crossing's end and the ends of the edges bounding the strip are one contact
//! point (docs/booleans.md, "One point or two"), though they lie farther apart than their
//! tolerances. [`strip_contacts`] reads the strip from the face pairs' curve intervals
//! before any of their proto vertices is made and declares each end a contact: the segment
//! across the strip, widened by the tolerance within which its edges cover the crossing
//! and by how far their ends lie off their offsets. The strip ends at the innermost
//! bounding edge on each side, each proved on the other face's plane over its hull.
//! Where an edge bounds the crossing on one side only (the other face goes on out of
//! tolerance), the half strip between them is such a contact too, and the crossing stays
//! an edge. A crossing inside a coincident pair never gets that far (it makes no curve);
//! the strip is read from edge-on-face curve intervals whose offsets from the crossing
//! line, and coverage of it, are bounded over each curve's certified hull
//! (`Curve::hull_points_over`), never from samples.
//!
//! The edges of a strip whose crossing is dropped (not upstream; own design,
//! tangency-labs/solidcraft#43110): the crossing is dropped, and the ends of the strip's two
//! long edges are matched with points of the other operand, at the intersection tolerance.
//! The edges themselves reach the other face only through the curves of the faces beside
//! them, and those are read on an edge within the intersector's own, smaller tolerance. For
//! two box bottoms turned against each other by 0.2° about a line 2 above them, the edges lie
//! 1.22e-5 off the other bottom: between the two. The strip then has its four corners on both
//! operands and no edge across either face, so it is no face of its own and the merge finds no
//! sector for the faces at it. [`missing_strip_edges`] gives such an edge its line on the other
//! face, between the two corners there that its own ends are matched with. It does so only
//! where the kernel is asked for such edges
//! ([`ContactReadings::with_strip_edges`](crate::kernel::ContactReadings::with_strip_edges)), so
//! after every other way was refused: elsewhere it notes that a strip lacked an edge and changes
//! nothing.
//!
//! | Rust | Upstream |
//! |------|----------|
//! | `crossing_inside_coincident_pair` (crate) | none (own design) |
//! | [`missing_strip_edges`] (super) | none (own design, #43110) |
//! | [`strip_contacts`] (super) | none (own design) |
//! | [`seam_strip_contacts`] (super) | none (own design, #19680) |
//!
//! The strip beside a seam (not upstream; #19680): two curved faces crossing at a small
//! angle meet in a curve fixed only to the band over the sine of that angle, and where a
//! seam of one face lies within the band of the other face's surface beside the curve, the
//! strip between them lies within the band of both surfaces. The seam bounds no material,
//! so nothing else relates the curve's ends to the seam's points across the strip:
//! [`seam_strip_contacts`] declares each end of the curve and its foot on the seam one
//! contact, once the strip is proved (the seam piece within the band of the other surface,
//! the angle enclosed by the two surfaces' normal cones, the curve and the seam piece within
//! the strip's width of each other: `surface/normal_cone.rs`, `seam_strip_width`).
//!
//! Deviations: not upstream at all; always on. The planar strip rule is for planes only (two
//! planar faces whose boundary edges are lines or B-splines); the seam strip for a seam
//! piece that a plane, cylinder, sphere or extrusion holds within the band, and two
//! surfaces with a normal cone (`Surface::normal_cone_in_ball`); every other pair is
//! intersected as upstream does.

use std::collections::btree_map::{BTreeMap, Entry};

use crate::curve::curve::p2::CurveKind;
use crate::curve::curve::Curve;
use crate::curve::line::Line;
use crate::curve::proximity::foot_on;
use crate::error::topology::TopologyFailure;
use crate::error::EntityRef;
use crate::error::{Result, SolidError};
use crate::geom::extent1d::Extent1d;
use crate::geom::solution_array::SolutionObject;
use crate::geom::tol::{xsect_tol3d, xsect_tol_3d_from_zones, zone_tol3d, USE_DEFAULT};
use crate::intersect::curve_class::p1::CurveClassification;
use crate::intersect::point_class::ClassGeometry;
use crate::intersect::point_class::{object_zone_tol_3d, ClassObject, PointClassType};
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3, EFF_ZERO, EFF_ZERO_SQRT};
use crate::nurbs::math::gamma;
use crate::surface::normal_cone::{may_have_normal_cones, seam_strip_width};
use crate::surface::surface::p2::SurfaceKind;
use crate::surface::surface::Surface;
use crate::topology::face::p2 as face_p2;
use crate::topology::proto_topology::DeclaredContact;
use crate::topology::topology_traverser::face_edges;
use crate::topology::{edge, Brep, EdgeId, FaceId};

use super::duplicate_edge_run::{edge_ends, end_on_edge};
use super::p1::{can_imprint, ignore_soft, new_curve_classification, FaceIntersection};
use super::p2::IntersectorBrepP2;
use super::seam_run::SeamRun;

const OP_STRIP: &str =
    "boolean::topology_intersector::coincident_strip::crossing_inside_coincident_pair";
const OP_STRIP_CONTACTS: &str = "boolean::topology_intersector::coincident_strip::strip_contacts";
const OP_STRIP_EDGES: &str = "boolean::topology_intersector::coincident_strip::missing_strip_edges";
const OP_SEAM_STRIP: &str = "boolean::topology_intersector::coincident_strip::seam_strip_contacts";

/// How far past a tolerance a curve intersection can still report a contact at `p`, and so how far
/// past the band a strip beside a seam still counts as within it (#41283). The solver ends each
/// curve's own point within its scaled zero, `EFF_ZERO * (1 + |x|)`, of the curve (the last step,
/// as [`foot_on`] asks its drop for), so the distance of two of them is off by twice that, and by
/// the rounding of their coordinates. A strip in between was neither one line with its seam nor two.
fn last_step(p: Point3) -> f64 {
    let size = p.x.abs().max(p.y.abs()).max(p.z.abs());
    2.0 * EFF_ZERO * (1.0 + size) + gamma(32) * size
}

/// An edge definition (or a curve interval of a face pair that becomes one) as the strip
/// test reads it: what it is (`id`: its index), its
/// source objects and their classification types in B-reps 1 and 2, the start and end of its
/// curve over its interval, the points whose convex hull holds the curve there (`None`: no
/// certified hull), and its tolerance.
struct Def<O, I> {
    id: I,
    src: [(PointClassType, Option<O>); 2],
    ends: [Point3; 2],
    hull: Option<Vec<(Point3, f64)>>,
    tol: f64,
}

/// A face pair's intersection as `intersect_topology` keeps it until the proto topology is
/// made: the two faces, whether their surfaces coincide, the intersection and its single
/// points.
pub(super) type FacePairIntersection<O> = (O, O, bool, FaceIntersection<O>, Vec<Point3>);

/// One side of a strip: the offset of its bounding edge from the crossing line, the
/// tolerance within which that edge covers the crossing's length, and how far its ends lie
/// from the offset across the line and along it beyond `end_tol` ([`band_offset`]): a
/// contact at a crossing's end reaches the edge's end there within `end_tol + slack`.
#[derive(Clone, Copy, Debug)]
struct Side {
    off: Vec3,
    end_tol: f64,
    slack: f64,
}

impl Side {
    /// How far the side's points at a crossing's end reach from its contact segment.
    fn reach(self) -> f64 {
        (self.end_tol + self.slack) * (1.0 + gamma(1))
    }
}

/// The strip about a crossing: the sides edge-on-face definitions give it, and the two sides
/// that close it when it is bounded on both.
struct Strip {
    sides: Vec<Side>,
    closed: Option<[Side; 2]>,
}

/// Origin and unit normal of a planar face's surface.
#[derive(Clone, Copy)]
pub(super) struct PlanePos {
    pub(super) origin: Point3,
    pub(super) unit_normal: Vec3,
}

impl PlanePos {
    /// Extracts the origin and unit normal of a planar surface with a valid normal.
    pub(super) fn from_surface(srf: &Surface) -> Option<Self> {
        let SurfaceKind::Plane(plane) = srf.kind() else {
            return None;
        };
        let pos = plane.position();
        let n = pos.z_axis();
        if !n.is_initialized() {
            return None;
        }
        let len = n.length();
        (len > EFF_ZERO).then(|| Self {
            origin: pos.origin(),
            unit_normal: n / len,
        })
    }

    /// The signed distance of `pt` from the plane, and a bound on its rounding: the
    /// difference, the dot product and the normal's own normalisation, each a few
    /// rounded operations on coordinates no larger than `|pt| + |origin|`.
    pub(super) fn signed_distance(self, pt: Point3) -> (f64, f64) {
        let rounding = gamma(16) * (pt.length() + self.origin.length());
        ((pt - self.origin).dot(self.unit_normal), rounding)
    }

    /// An upper bound of the distance from the plane of the point `q` whose coordinates are
    /// within `e` of it: the difference rounds by `γ_1` and the dot by `γ_3` of `|q - origin|`
    /// per component, the normal is unit within `γ_8` (as `curve::plane_of`).
    fn distance_bound(self, q: Point3, e: f64) -> f64 {
        let w = q - self.origin;
        (w.dot(self.unit_normal).abs() * (1.0 + gamma(8))
            + 2.0 * (gamma(1) + gamma(3)) * w.length() * (1.0 + gamma(5))
            + 2.0 * e)
            * (1.0 + gamma(2))
    }
}

/// Whether the crossing line of planar faces `fa` and `fb` (of the two operands) lies
/// inside a coincident pair of their pieces (module docs): each face crosses the line, and
/// on each side of the line one of the two faces lies, over its whole boundary, closer to
/// the other face's plane than their intersection tolerance. `false` for any face that is
/// not planar, for planes closer to parallel than `EFF_ZERO_SQRT`, and for a face that does
/// not reach both sides of the line.
///
/// # Errors
///
/// Those of the curve evaluations and the zone tolerances; cancellation.
pub(crate) fn crossing_inside_coincident_pair<O: ClassObject>(
    k: &Kernel,
    brep: &mut impl IntersectorBrepP2<O>,
    fa: O,
    fb: O,
) -> Result<bool> {
    k.check_cancelled(OP_STRIP)?;
    let (Some(pa), Some(pb)) = (plane_pos(brep, fa), plane_pos(brep, fb)) else {
        return Ok(false);
    };
    // the other plane's normal turned toward fa's, so that both measure "above" alike
    let pb = PlanePos {
        origin: pb.origin,
        unit_normal: if pa.unit_normal.dot(pb.unit_normal) < 0.0 {
            -pb.unit_normal
        } else {
            pb.unit_normal
        },
    };
    let sine = pa.unit_normal.cross(pb.unit_normal).length();
    let crossing = sine > EFF_ZERO_SQRT;
    if !crossing {
        return Ok(false);
    }
    // Each face crosses the line: a point of the face near one of its edge ends lies
    // strictly above the other face's plane and one strictly below (beyond the end's
    // `boundary_slack` and the distance's rounding). Faces that only meet the line
    // along their boundary, as two faces meeting along a shared edge from opposite sides,
    // have no piece on both sides of it: there is no coincident pair, whatever the angle.
    if !crosses_plane(k, brep, fa, pa, pb, sine)? || !crosses_plane(k, brep, fb, pb, pa, sine)? {
        return Ok(false);
    }
    let tol = xsect_tol_3d_from_zones(
        k,
        object_zone_tol_3d(k, &*brep, Some(fa))?,
        object_zone_tol_3d(k, &*brep, Some(fb))?,
    );
    // On fa, the side of the crossing a point lies on is the sign of its distance above
    // fb's plane; on fb, the sign of its distance below fa's (fa rises above fb on one
    // side of the line exactly where fb lies below fa). `flip` turns fb's into fa's sense.
    // per face, whether it lies within the tolerance above the crossing and below it
    let mut sides = [(false, false); 2];
    for (side, (face, own_plane, other_plane, flip)) in [(fa, pa, pb, 1.0), (fb, pb, pa, -1.0)]
        .into_iter()
        .enumerate()
    {
        k.check_cancelled(OP_STRIP)?;
        let within = |hull: &Hull, sigma: f64| {
            hull_within_band_on_side(hull, other_plane, flip * sigma, tol)
        };
        if let Some(slot) = sides.get_mut(side) {
            *slot = boundary_sides(k, brep, face, own_plane, sine, within)?;
        }
    }
    let [(a_above, a_below), (b_above, b_below)] = sides;
    // A strip between an edge of each face: one face bounds the pair on one side of the
    // crossing and the other face on the other. A face within the tolerance of the other
    // plane on both sides by itself lies in that plane over its whole extent: the crossing
    // runs through it from edge to edge, where the faces beside it meet the other plane in
    // curves that end on the crossing, so it is an event and stays (a cube whose top lies
    // within the tolerance of a plane crossing it at 2e-6 was otherwise left with those
    // curves ending in nothing and refused as an open loop).
    Ok((a_above && b_below) || (b_above && a_below))
}

/// One edge's hull points, each with the error bound of its coordinates.
type Hull = Vec<(Point3, f64)>;

/// Whether every boundary edge of `face`, inner loops included, is `within` on the side
/// above (`1.0`) and on the side below (`-1.0`), judged by its hull points, each with a
/// bound on how far the face's own boundary near it can be in the
/// distance to the other plane ([`boundary_slack`]: the coordinates' error, the point's
/// offset from the face's own plane `own`, and the edge's zone tolerance across the
/// crossing, `sine` being the sine of the planes' angle); on neither when the face has no edges
/// or an edge has no curve, no interval or no certain hull (a curve kind whose evaluation
/// is not its control polygon's): the face then never qualifies.
///
/// # Errors
///
/// Those of the topology walk and the zone tolerances.
fn boundary_sides<O: ClassObject>(
    k: &Kernel,
    brep: &impl IntersectorBrepP2<O>,
    face: O,
    own: PlanePos,
    sine: f64,
    within: impl Fn(&Hull, f64) -> bool,
) -> Result<(bool, bool)> {
    const NEITHER: (bool, bool) = (false, false);
    let (mut any, mut above, mut below) = (false, true, true);
    for edge in brep.face_edges_kept(k, face)? {
        let edge_zone = object_zone_tol_3d(k, brep, Some(edge))?;
        let Some(ivl) = brep.edge_interval(edge) else {
            return Ok(NEITHER);
        };
        let Some(curve) = brep.edge_curve(edge).flatten().and_then(|c| brep.curve(c)) else {
            return Ok(NEITHER);
        };
        let Some(hull) = curve.hull_points_over(&ivl) else {
            return Ok(NEITHER);
        };
        let hull: Hull = hull
            .into_iter()
            .map(|(q, e)| (q, boundary_slack(own, sine, edge_zone, q, e)))
            .collect();
        any = true;
        above = above && within(&hull, 1.0);
        below = below && within(&hull, -1.0);
        // (nothing a later edge could change)
        if !above && !below {
            return Ok(NEITHER);
        }
    }
    Ok((any && above, any && below))
}

/// How far, in the distance to the other plane, the face's own boundary can be from the hull
/// point `q` of one of its edges (coordinates within `e`): the face is the region of its own
/// plane `own` its trims bound, and the edge's 3D curve lies within the edge's zone
/// tolerance `edge_zone` of them (validity invariant: an edge is within its tolerance of
/// its faces' trims). A boundary point `p` near `q` lies in `own`, so `p - q` has the
/// component `-h` along `own`'s normal (`h` the signed distance of `q` from `own`, with its
/// rounding) and an in-plane part no longer than `edge_zone + e`. The other plane's unit
/// normal has a component of length `sine` in `own`'s plane and one of at most 1 along its
/// normal, so the distance changes by at most `|h| + sine (edge_zone + e)`; with `q`'s own
/// error `e` that is the slack. A grown edge tolerance, or an edge off its face's plane,
/// widens it. NaN propagates (and refuses where it is compared).
pub(super) fn boundary_slack(own: PlanePos, sine: f64, edge_zone: f64, q: Point3, e: f64) -> f64 {
    let (h, h_rounding) = own.signed_distance(q);
    (e + h.abs() + h_rounding + sine * (edge_zone + e)) * (1.0 + gamma(4))
}

/// Whether every hull point of a boundary edge (`hull`, each with the error bound of its
/// coordinates) lies strictly below `tol` in the signed distance `sense · g` from `plane`,
/// with the point's error and the distance's rounding added: the edge lies in the convex
/// hull of these points and `g` is affine in the point, so the edge's points do too. Each
/// point is compared on its own and the comparison is written so that a NaN distance or
/// error refuses (no `f64::max`, which drops a NaN).
fn hull_within_band_on_side(hull: &[(Point3, f64)], plane: PlanePos, sense: f64, tol: f64) -> bool {
    hull.iter().all(|&(q, e)| {
        let (g, rounding) = plane.signed_distance(q);
        sense * g + e + rounding < tol
    })
}

/// Whether `face` (on its own plane `own`) reaches strictly above `plane` and strictly
/// below it, judged at its edge ends ([`beside`]): each end is a point of the edge curve,
/// which the face's own boundary follows only to the edge's zone tolerance and the end's
/// offset from `own`, so an end counts on a side only past that slack ([`boundary_slack`],
/// `sine` being the sine of the planes' angle) and the distance's rounding. An edge end
/// that lies on the other plane within its own tolerance, as along an edge two faces
/// share, counts on neither side. The face points so found lie on both sides, and the
/// face's interior, which is connected, reaches both: the crossing line runs through it.
///
/// # Errors
///
/// Those of the topology walk, the zone tolerances and the end evaluations.
fn crosses_plane<O: ClassObject>(
    k: &Kernel,
    brep: &impl IntersectorBrepP2<O>,
    face: O,
    own: PlanePos,
    plane: PlanePos,
    sine: f64,
) -> Result<bool> {
    let (mut above, mut below) = (false, false);
    for edge in brep.face_edges_kept(k, face)? {
        let (Some(curve), Some(ivl)) = (
            brep.edge_curve(edge).flatten().and_then(|c| brep.curve(c)),
            brep.edge_interval(edge),
        ) else {
            continue;
        };
        let edge_zone = object_zone_tol_3d(k, brep, Some(edge))?;
        for t in [ivl.min(), ivl.max()] {
            let q = curve.evaluate_point(k, t)?;
            let (up, down) = beside(own, plane, sine, edge_zone, q);
            above |= up;
            below |= down;
        }
        if above && below {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether the face near its edge end `q` (an edge of zone tolerance `edge_zone`, the face
/// on plane `own`) lies strictly above `plane`, and whether strictly below: the signed
/// distance must pass the end's [`boundary_slack`] (with the evaluated point's error,
/// a few units in the last place of `|q|`) and the distance's rounding. NaN counts on
/// neither side.
fn beside(own: PlanePos, plane: PlanePos, sine: f64, edge_zone: f64, q: Point3) -> (bool, bool) {
    let (g, rounding) = plane.signed_distance(q);
    let margin = boundary_slack(own, sine, edge_zone, q, gamma(8) * q.length()) + rounding;
    (g > margin, g < -margin)
}

/// The plane of `face` when its surface is planar with a valid normal.
fn plane_pos<O: ClassObject>(brep: &impl IntersectorBrepP2<O>, face: O) -> Option<PlanePos> {
    let srf = brep
        .face_surface(face)
        .flatten()
        .and_then(|s| brep.surface(s))?;
    PlanePos::from_surface(srf)
}

/// The matched corners and mated edges of two operands, as the intersector found them before
/// any face pair: (B-rep 1's vertex, B-rep 2's vertex), and (B-rep 1's edge, B-rep 2's edge,
/// threshold).
#[derive(Clone, Copy)]
pub(super) struct Matched<'a, O> {
    pub(super) corners: &'a [(O, O)],
    pub(super) edges: &'a [(O, O, f64)],
}

impl<O: Copy + PartialEq> Matched<'_, O> {
    /// The other operand's vertex that `v` is one point with; `v` is B-rep 2's when `second`.
    /// `None` where it has none, or more than one.
    fn corner(&self, v: O, second: bool) -> Option<O> {
        let mut found = None;
        for &(a, b) in self.corners {
            let (own, theirs) = if second { (b, a) } else { (a, b) };
            if own == v {
                if found.is_some_and(|f| f != theirs) {
                    return None;
                }
                found = Some(theirs);
            }
        }
        found
    }

    /// Whether `e` is one line with an edge of the other operand; `e` is B-rep 2's when `second`.
    fn has_edge(&self, e: O, second: bool) -> bool {
        self.edges
            .iter()
            .any(|&(a, b, _)| e == if second { b } else { a })
    }
}

/// Adds to `intersections` the edges missing from the strips of the face pairs `dropped`, whose
/// crossing lies inside a coincident pair ([`crossing_inside_coincident_pair`]; module docs, "The
/// edges of a strip whose crossing is dropped"). A line edge of one face of such a pair gets a line
/// on the other face when all of this holds:
///
/// - each of its ends is one point with a corner of the other operand (`matched`), and it is not
///   one line with an edge there;
/// - all of it lies within the intersection tolerance of the other face's plane
///   ([`edge_on_plane`]);
/// - no curve of any face pair runs along it on the other face already;
/// - the line between those two corners runs inside the other face from one to the other, and
///   meets nothing else of it.
///
/// The interval is the one the faces beside the edge give where it lies nearer: on the edge from
/// vertex to vertex on one side, across the face on the other. Only where the kernel is asked for
/// such edges ([`with_strip_edges`](crate::kernel::ContactReadings::with_strip_edges)); elsewhere
/// the first one missing is noted, and none is added. Returns the curves made, for the caller to
/// delete with those of the face pairs.
///
/// # Errors
///
/// Those of the topology walks, the zone tolerances and the curve classification; a curve store
/// that is full; cancellation.
pub(super) fn missing_strip_edges<O: ClassObject + SolutionObject + Ord>(
    k: &Kernel,
    brep: &mut impl IntersectorBrepP2<O>,
    dropped: &[(O, O)],
    matched: Matched<'_, O>,
    intersections: &mut Vec<FacePairIntersection<O>>,
    tol: f64,
) -> Result<Vec<O>> {
    let mut curves = Vec::new();
    for &(f1, f2) in dropped {
        for (face, other, second) in [(f1, f2, false), (f2, f1, true)] {
            let Some(other_plane) = plane_pos(brep, other) else {
                continue;
            };
            for edge in brep.face_edges(face)? {
                k.check_cancelled(OP_STRIP_EDGES)?;
                if matched.has_edge(edge, second) {
                    continue;
                }
                let Some(ends) = matched_ends(brep, edge, matched, second)? else {
                    continue;
                };
                if !line_along_plane(k, brep, edge, other_plane, other, tol)?
                    || runs_on_face(brep, intersections, edge, other, second)?
                {
                    continue;
                }
                let Some((curve, across)) = line_across(k, brep, other, ends, tol, &mut curves)?
                else {
                    continue;
                };
                // (asked last: this notes that there was such a strip)
                if !k.contact_readings().takes_strip_edges() {
                    return Ok(curves);
                }
                let along = whole_edge(k, brep, curve, edge, face, ends, tol)?;
                let (mut cc1, mut cc2) = if second {
                    (across, along)
                } else {
                    (along, across)
                };
                cc1.set_point_class_parameters_mut(k, brep, false)?;
                cc2.set_point_class_parameters_mut(k, brep, false)?;
                let found = FaceIntersection {
                    curves_3d: vec![curve],
                    cc1: vec![cc1],
                    cc2: vec![cc2],
                    cc_curves: [Vec::new(), Vec::new(), Vec::new()],
                    this_uv_curves: Vec::new(),
                    other_uv_curves: Vec::new(),
                    points_3d: Vec::new(),
                };
                intersections.push((f1, f2, false, found, Vec::new()));
            }
        }
    }
    Ok(curves)
}

/// The two vertices of `edge`, each with the other operand's vertex it is one point with;
/// `None` unless both have one and the two are different.
fn matched_ends<O: ClassObject>(
    brep: &impl IntersectorBrepP2<O>,
    edge: O,
    matched: Matched<'_, O>,
    second: bool,
) -> Result<Option<[(O, O); 2]>> {
    let Some(start) = brep.edge_start_vertex(edge)? else {
        return Ok(None);
    };
    let Some(end) = brep.edge_other_vertex(edge, Some(start))? else {
        return Ok(None);
    };
    let (Some(a), Some(b)) = (matched.corner(start, second), matched.corner(end, second)) else {
        return Ok(None);
    };
    Ok((start != end && a != b).then_some([(start, a), (end, b)]))
}

/// Whether `edge` is a line that lies within the intersection tolerance of `plane`, that of the
/// face `other`, all over ([`edge_on_plane`]).
fn line_along_plane<O: ClassObject>(
    k: &Kernel,
    brep: &impl IntersectorBrepP2<O>,
    edge: O,
    plane: PlanePos,
    other: O,
    tol: f64,
) -> Result<bool> {
    let (Some(ivl), Some(curve)) = (
        brep.edge_interval(edge),
        brep.edge_curve(edge).flatten().and_then(|c| brep.curve(c)),
    ) else {
        return Ok(false);
    };
    if !matches!(curve.kind(), CurveKind::Line(_)) {
        return Ok(false);
    }
    let Some(hull) = curve.hull_points_over(&ivl) else {
        return Ok(false);
    };
    let other_tol = object_zone_tol_3d(k, brep, Some(other))?;
    Ok(edge_on_plane(k, brep, edge, &hull, plane, other_tol, tol).is_some())
}

/// Whether a curve of `intersections` already runs along part of `edge`, of B-rep 2 when
/// `second`, on the face `other` of the other operand.
fn runs_on_face<O: ClassObject>(
    brep: &impl IntersectorBrepP2<O>,
    intersections: &[FacePairIntersection<O>],
    edge: O,
    other: O,
    second: bool,
) -> Result<bool> {
    let Some(ends) = edge_ends(brep, edge) else {
        return Ok(false);
    };
    for (_, _, _, fi, _) in intersections {
        for (cc1, cc2) in fi.cc1.iter().zip(&fi.cc2) {
            let (own, theirs) = if second { (cc2, cc1) } else { (cc1, cc2) };
            for ll in 0..own.size().min(theirs.size()) {
                let (on, across) = (own.at(ll)?.mid, theirs.at(ll)?.mid);
                if on.point_class() == PointClassType::Edge
                    && end_on_edge(brep, ends, PointClassType::Edge, on.object())
                    && across.object() == Some(other)
                {
                    return Ok(true);
                }
            }
        }
    }
    Ok(false)
}

/// The line on the face `other` between its vertices in `ends` (the second of each), and its
/// classification there, where that is one interval inside the face from the one vertex to the
/// other; `None` for any other. The curve is added to `curves` whichever it is.
fn line_across<O: ClassObject>(
    k: &Kernel,
    brep: &mut impl IntersectorBrepP2<O>,
    other: O,
    ends: [(O, O); 2],
    tol: f64,
    curves: &mut Vec<O>,
) -> Result<Option<(O, CurveClassification<O>)>> {
    let [(_, a), (_, b)] = ends;
    let (from, to) = (brep.vertex_point(a)?, brep.vertex_point(b)?);
    // (no line where the two corners are one point, or a coordinate is NaN)
    let long = from.distance(to) > 4.0 * tol;
    if !long {
        return Ok(None);
    }
    let curve = brep
        .insert_curve(Curve::from(Line::from_points(from, to, 3)))
        .ok_or_else(|| SolidError::topology(OP_STRIP_EDGES, TopologyFailure::CurveStoreFull))?;
    curves.push(curve);
    let domain = Extent1d::from_min_max(0.0, 1.0);
    let mut across = new_curve_classification(k, curve, &domain, None, tol)?;
    if ignore_soft(brep.face_curve_on_classify_mut(k, other, true, &mut across))?.is_none()
        || across.size() != 1
    {
        return Ok(None);
    }
    let ivl = across.at(0)?;
    let is = |found: PointClassType, object: Option<O>, v: O| {
        found == PointClassType::Vertex && object == Some(v)
    };
    let inside = is(ivl.start.point_class(), ivl.start.object(), a)
        && ivl.mid.point_class() == PointClassType::Face
        && is(ivl.end.point_class(), ivl.end.object(), b);
    Ok(inside.then_some((curve, across)))
}

/// The classification of `curve` as the whole of `edge`, a line edge of `face`, from the first
/// of its vertices in `ends` to the second.
fn whole_edge<O: ClassObject>(
    k: &Kernel,
    brep: &impl IntersectorBrepP2<O>,
    curve: O,
    edge: O,
    face: O,
    ends: [(O, O); 2],
    tol: f64,
) -> Result<CurveClassification<O>> {
    let middle = brep
        .edge_interval(edge)
        .ok_or_else(|| SolidError::invalid_input(OP_STRIP_EDGES, "edge without an interval"))?
        .mid();
    let domain = Extent1d::from_min_max(0.0, 1.0);
    let zone = zone_tol3d(k, tol);
    let mut along = CurveClassification::with_curve_interval(k, curve, domain, zone);
    along.set_face(Some(face));
    let [(start, _), (end, _)] = ends;
    let ivl = along.at_mut(0)?;
    for pc in [&mut ivl.start, &mut ivl.mid, &mut ivl.end] {
        pc.set_face(Some(face));
        pc.set_src_zone_tol_3d(zone);
    }
    ivl.start
        .set_class_object(PointClassType::Vertex, Some(start));
    ivl.end.set_class_object(PointClassType::Vertex, Some(end));
    // (a line's middle is the middle of its interval whichever way it runs)
    ivl.mid.set_class_object(PointClassType::Edge, Some(edge));
    ivl.mid.set_t_param(middle, false);
    Ok(along)
}

/// The contact points of the coincident strips among the face pairs' curve intervals
/// `intersections` (each a face pair, whether its surfaces coincide, its intersection and its
/// single points), before any of their proto vertices is made (module docs, "The strip's
/// ends"). Each
/// interval that will become a proto edge (its ends and middle imprintable in both B-reps,
/// its middle on no vertex) is read as an edge definition of tolerance `tol` (the manager's,
/// which a new proto edge's definition gets); for each crossing in a strip, each end of it
/// is one contact: the segment across the strip at that end, from one side's bounding edge
/// to the other's, widened by the tolerance within which the sides cover the crossing.
///
/// # Errors
///
/// Those of the curve evaluations and of the strip test; [`SolidError::InvalidInput`] for a
/// classification whose curve cannot be resolved.
pub(super) fn strip_contacts<O: ClassObject + SolutionObject + Ord>(
    k: &Kernel,
    brep: &mut impl IntersectorBrepP2<O>,
    intersections: &[FacePairIntersection<O>],
    tol: f64,
) -> Result<Vec<DeclaredContact>> {
    k.check_cancelled(OP_STRIP_CONTACTS)?;
    let tol = zone_tol3d(k, tol);
    let mut defs = Vec::new();
    for (_, _, _, fi, _) in intersections {
        for (cc1, cc2) in fi.cc1.iter().zip(&fi.cc2) {
            let curve = cc1.curve().and_then(|c| brep.curve(c)).ok_or_else(|| {
                SolidError::invalid_input(OP_STRIP_CONTACTS, "curve handle cannot be resolved")
            })?;
            for ll in 0..cc1.size() {
                let (ci1, ci2) = (cc1.at(ll)?, cc2.at(ll)?);
                let imprintable = [ci1, ci2].iter().all(|ci| {
                    can_imprint(ci.start.point_class())
                        && can_imprint(ci.mid.point_class())
                        && can_imprint(ci.end.point_class())
                        && ci.mid.point_class() != PointClassType::Vertex
                });
                if !imprintable {
                    continue;
                }
                let ivl = ci1.interval;
                defs.push(Def {
                    id: defs.len(),
                    src: [
                        (ci1.mid.point_class(), ci1.mid.object()),
                        (ci2.mid.point_class(), ci2.mid.object()),
                    ],
                    ends: [
                        curve.evaluate_point(k, ivl.min())?,
                        curve.evaluate_point(k, ivl.max())?,
                    ],
                    hull: curve.hull_points_over(&ivl),
                    tol,
                });
            }
        }
    }
    let mut contacts = Vec::new();
    for crossing in &defs {
        k.check_cancelled(OP_STRIP_CONTACTS)?;
        let Some(strip) = in_coincident_strip(k, brep, crossing, &defs)? else {
            continue;
        };
        for end in crossing.ends {
            contacts.extend(strip.contacts_at(end));
        }
    }
    Ok(contacts)
}

/// Not upstream (#19680): the contact points a proved strip between an intersection
/// curve and a seam of one of its two faces declares (docs/booleans.md, "Seams and poles"
/// and "One point or two"). For each curve interval of a face pair and each seam edge of
/// either face (the face on both sides of it): the curve's two ends are dropped onto the
/// seam (where to look); the seam piece between the two feet, when it is a piece (a curve
/// that crosses the seam drops both ends onto one point and declares nothing), lies
/// within the band of both tolerances of the other face's surface, and the two surfaces
/// are proved to cross along the curve, so the strip between the curve and the seam is
/// proved, of the width `w` ([`seam_strip_width`]). Where each end lies within `w` of its
/// foot and the curve and the seam piece are proved within `w` of each other
/// ([`Curve::proved_together`](crate::curve::curve::Curve)), each end of the curve and its
/// foot are one contact point, the segment between them widened by the band (the system
/// zone tolerance, the curve's, plus the seam's own, at most the B-rep's): the strip's
/// end, as the planar strips declare theirs ([`strip_contacts`]). A coincident pair, a
/// face without a seam, or anything not proved declares nothing. With the contacts come the
/// intervals whose strip is no wider than the band, which are on the seam
/// ([`read_runs_on_seams`](super::seam_run::read_runs_on_seams), #41283).
///
/// # Errors
///
/// The kernel's cancellation and those of the topology and curve queries.
pub(super) fn seam_strip_contacts<O: ClassObject + SolutionObject + Ord>(
    k: &Kernel,
    brep: &impl IntersectorBrepP2<O>,
    intersections: &[FacePairIntersection<O>],
) -> Result<(Vec<DeclaredContact>, Vec<SeamRun<O>>)> {
    // the curve's own tolerance, the system zone tolerance (each body's zone tolerance
    // reads the same)
    let tol = zone_tol3d(k, USE_DEFAULT);
    let face_of = |o: O| match ClassGeometry::topology_entity(brep, o) {
        Some((b, EntityRef::Face(f))) => Some((b, f)),
        _ => None,
    };
    let mut contacts = Vec::new();
    let mut runs = Vec::new();
    // each face's seam edges, looked for once: a plate with many holes meets every wall of a
    // tool, and nothing changes its edges between two of them
    let mut seams_of: BTreeMap<O, Vec<EdgeId>> = BTreeMap::new();
    for (pair, (f1, f2, coincident, fi, _)) in intersections.iter().enumerate() {
        if *coincident {
            continue;
        }
        k.check_cancelled(OP_SEAM_STRIP)?;
        let (Some((b1, g1)), Some((b2, g2))) = (face_of(*f1), face_of(*f2)) else {
            continue;
        };
        let (Some(s1), Some(s2)) = (face_p2::surface(b1, g1)?, face_p2::surface(b2, g2)?) else {
            continue;
        };
        // each face's seam edges, the face's surface and the other's
        let mut seams = Vec::new();
        for (first, o, b, g, own, crossing) in
            [(true, *f1, b1, g1, s1, s2), (false, *f2, b2, g2, s2, s1)]
        {
            let of_face = match seams_of.entry(o) {
                Entry::Occupied(found) => found.into_mut(),
                Entry::Vacant(slot) => slot.insert(seam_edges(k, b, g)?),
            };
            seams.extend(of_face.iter().map(|&e| (first, b, e, own, crossing)));
        }
        if seams.is_empty() {
            continue;
        }
        for (ci, cc) in fi.cc1.iter().enumerate() {
            let Some(curve) = cc.curve().and_then(|c| ClassGeometry::curve(brep, c)) else {
                continue;
            };
            for ll in 0..cc.size() {
                let ivl = cc.at(ll)?.interval;
                let ordered = ivl.min() < ivl.max();
                if !ordered {
                    continue;
                }
                for &(first, b, e, own, crossing) in &seams {
                    let Some(ends) = seam_strip_ends(k, b, e, curve, &ivl, [own, crossing], tol)?
                    else {
                        continue;
                    };
                    contacts.extend(ends);
                    // (#41283) no wider than the band, the curve is on the seam
                    let within = ends.iter().all(|c| c.a.distance(c.b) <= c.radius);
                    if let (true, Some(seam)) =
                        (within, brep.topology_handle_in(b, EntityRef::Edge(e)))
                    {
                        runs.push(SeamRun {
                            at: [pair, ci, ll],
                            first,
                            seam,
                            ends,
                        });
                    }
                }
            }
        }
    }
    Ok((contacts, runs))
}

/// The seam edges of face `f`: those with the face on both of their sides.
fn seam_edges(k: &Kernel, b: &Brep, f: FaceId) -> Result<Vec<EdgeId>> {
    let mut seams = Vec::new();
    for e in face_edges(b, f)? {
        k.work_counters.add_crossed_face_edge();
        if edge::face_on_both_sides(b, e, f)? {
            seams.push(e);
        }
    }
    Ok(seams)
}

/// The two contacts [`seam_strip_contacts`] declares for the curve `curve` over `ivl`, the
/// intersection of the surfaces `[own, crossing]`, and the seam edge `e` of a face on `own`;
/// none where the strip is not proved.
fn seam_strip_ends(
    k: &Kernel,
    b: &Brep,
    e: EdgeId,
    curve: &Curve,
    ivl: &Extent1d,
    surfaces: [&Surface; 2],
    tol: f64,
) -> Result<Option<[DeclaredContact; 2]>> {
    let [own, crossing] = surfaces;
    if !may_have_normal_cones(own, crossing) {
        return Ok(None);
    }
    let Some(seam) = edge::curve(b, e)? else {
        return Ok(None);
    };
    let seam_ivl = edge::interval(b, e)?;
    let ends = [
        curve.evaluate_point(k, ivl.min())?,
        curve.evaluate_point(k, ivl.max())?,
    ];
    let step = last_step(ends[0]).max(last_step(ends[1]));
    let band = tol + edge::tolerance(b, e)?.min(b.tolerance()) + step;
    let mut feet = [0.0; 2];
    for (foot, end) in feet.iter_mut().zip(ends) {
        let Some((s, _)) = foot_on(k, seam, &seam_ivl, end)? else {
            return Ok(None);
        };
        *foot = s;
    }
    let [s0, s1] = feet;
    let (lo, hi) = (s0.min(s1), s0.max(s1));
    let ordered = lo < hi;
    if !ordered {
        return Ok(None);
    }
    let piece = Extent1d::from_min_max(lo, hi);
    let Some(width) = seam_strip_width(k, curve, ivl, own, crossing, seam, &piece, band)? else {
        return Ok(None);
    };
    let mut contacts = [DeclaredContact {
        a: Point3::UNDEF,
        b: Point3::UNDEF,
        radius: band,
    }; 2];
    for (contact, (end, s)) in contacts.iter_mut().zip(ends.into_iter().zip(feet)) {
        let on = seam.evaluate_point(k, s)?;
        let gap = end.distance(on) + gamma(8) * (end.length() + on.length());
        let within = gap <= width;
        if !within {
            return Ok(None);
        }
        (contact.a, contact.b) = (end, on);
    }
    if !curve.proved_together(k, ivl, seam, &piece, width, &[])? {
        return Ok(None);
    }
    Ok(Some(contacts))
}

impl Strip {
    /// The contacts at the crossing's end `end`: the segment across the strip between its
    /// two closing sides, or the half strip to each side when it is not closed, each
    /// reaching its sides' ends there ([`Side::reach`]).
    fn contacts_at(&self, end: Point3) -> Vec<DeclaredContact> {
        if let Some([a, b]) = self.closed {
            return vec![DeclaredContact {
                a: end + a.off,
                b: end + b.off,
                radius: a.reach().max(b.reach()),
            }];
        }
        self.sides
            .iter()
            .map(|side| DeclaredContact {
                a: end,
                b: end + side.off,
                radius: side.reach(),
            })
            .collect()
    }
}

/// Whether no side of `all` lies between `side` and the crossing: none on its side of the
/// line (offsets at an acute angle) nearer the line. A strip ends at its innermost side;
/// one farther out bounds nothing beside the crossing.
fn is_innermost(side: &Side, all: &[Side]) -> bool {
    let reach = side.off.length();
    !all.iter()
        .any(|t| t.off.dot(side.off) > 0.0 && t.off.length() < reach)
}

/// The two sides that close the strip: an innermost side of `first` and one of `other` on
/// opposite sides of the crossing, innermost among `first`, `other` and `between` (sides
/// that cannot close the strip with these but still lie between, or not); `None` where no
/// such pair is innermost.
fn closing_pair(first: &[Side], other: &[Side], between: &[Side]) -> Option<[Side; 2]> {
    let all: Vec<Side> = first.iter().chain(other).chain(between).copied().collect();
    first
        .iter()
        .filter(|a| is_innermost(a, &all))
        .find_map(|&a| {
            other
                .iter()
                .filter(|b| is_innermost(b, &all))
                .find(|b| a.off.dot(b.off) < 0.0)
                .map(|&b| [a, b])
        })
}

/// Whether `face`'s interior along `edge` lies toward the crossing line (`off` points from
/// the crossing line to `edge`, so `face`'s inward binormal at `edge`'s midpoint must dot
/// negatively with `off`).
fn faces_inward<O: ClassObject>(
    k: &Kernel,
    brep: &mut impl IntersectorBrepP2<O>,
    edge: O,
    face: O,
    off: Vec3,
) -> Result<bool> {
    let Some(eu) = brep.edge_edgeuse_of_face(edge, face)? else {
        return Ok(false);
    };
    let Some(ivl) = brep.edge_interval(edge) else {
        return Ok(false);
    };
    let Some(binorm) = ignore_soft(brep.edgeuse_evaluate_binormal(k, eu, ivl.mid()))? else {
        return Ok(false);
    };
    Ok(binorm.is_initialized() && binorm.dot(off) < 0.0)
}

/// Maximum zone tolerance of `edge`'s start and end vertices.
fn edge_end_tol<O: ClassObject>(
    k: &Kernel,
    brep: &impl IntersectorBrepP2<O>,
    edge: O,
) -> Result<f64> {
    let v0 = brep.edge_start_vertex(edge)?;
    let v1 = brep.edge_other_vertex(edge, v0)?;
    let t0 = v0
        .and_then(|v| brep.topology_tolerance(v))
        .map_or(0.0, |t| zone_tol3d(k, t));
    let t1 = v1
        .and_then(|v| brep.topology_tolerance(v))
        .map_or(0.0, |t| zone_tol3d(k, t));
    Ok(t0.max(t1))
}

/// The strip sides `face`'s boundary edges give: each edge within intersection tolerance of
/// `other_plane` ([`edge_on_plane`]) that runs parallel to and covers the crossing line
/// `(p0, dir, len)`, with `face`'s interior toward the crossing.
#[allow(clippy::too_many_arguments)]
fn face_edge_sides<O: ClassObject>(
    k: &Kernel,
    brep: &mut impl IntersectorBrepP2<O>,
    face: O,
    other_plane: PlanePos,
    other_face_tol: f64,
    p0: Point3,
    dir: Vec3,
    len: f64,
    crossing_tol: f64,
) -> Result<Vec<Side>> {
    let mut sides = Vec::new();
    for edge in brep.face_edges(face)? {
        k.check_cancelled(OP_STRIP_CONTACTS)?;
        let Some(ivl) = brep.edge_interval(edge) else {
            continue;
        };
        let (ends, hull) = {
            let Some(curve) = brep.edge_curve(edge).flatten().and_then(|c| brep.curve(c)) else {
                continue;
            };
            let Some(hull) = curve.hull_points_over(&ivl) else {
                continue;
            };
            (
                [
                    curve.evaluate_point(k, ivl.min())?,
                    curve.evaluate_point(k, ivl.max())?,
                ],
                hull,
            )
        };
        let Some(plane_tol) = edge_on_plane(
            k,
            brep,
            edge,
            &hull,
            other_plane,
            other_face_tol,
            crossing_tol,
        ) else {
            continue;
        };
        let end_tol = plane_tol + edge_end_tol(k, brep, edge)?;
        let Some((off, slack)) = band_offset(p0, dir, len, ends, &hull, crossing_tol, end_tol)
        else {
            continue;
        };
        if faces_inward(k, brep, edge, face, off)? {
            sides.push(Side {
                off,
                end_tol,
                slack,
            });
        }
    }
    Ok(sides)
}

/// The tolerance within which `edge`, enclosed by its hull points `hull`, lies on
/// `other_plane` (that of a face of zone tolerance `other_face_tol`): the intersection
/// tolerance of the edge's and the face's, at least the crossing's, when every hull point
/// is proved within it ([`PlanePos::distance_bound`]); else `None`.
fn edge_on_plane<O: ClassObject>(
    k: &Kernel,
    brep: &impl IntersectorBrepP2<O>,
    edge: O,
    hull: &[(Point3, f64)],
    other_plane: PlanePos,
    other_face_tol: f64,
    crossing_tol: f64,
) -> Option<f64> {
    let edge_tol = zone_tol3d(k, brep.topology_tolerance(edge).unwrap_or(0.0));
    let plane_tol = xsect_tol3d(k, edge_tol + other_face_tol).max(crossing_tol);
    hull.iter()
        .all(|&(q, e)| other_plane.distance_bound(q, e) <= plane_tol)
        .then_some(plane_tol)
}

/// The strip about `crossing`, a face/face edge definition of two planes (module docs): the
/// sides given by edge-on-face definitions in `defs` (an edge of either face within
/// tolerance of the other plane, parallel to and covering the crossing, the face's interior
/// toward it), and the two sides that close it when edges of the two faces bound it on both
/// sides; `None` when there is no such side.
fn in_coincident_strip<O: ClassObject, I: PartialEq>(
    k: &Kernel,
    brep: &mut impl IntersectorBrepP2<O>,
    crossing: &Def<O, I>,
    defs: &[Def<O, I>],
) -> Result<Option<Strip>> {
    let [(PointClassType::Face, Some(fa)), (PointClassType::Face, Some(fb))] = crossing.src else {
        return Ok(None);
    };
    let (Some(pa), Some(pb)) = (plane_pos(brep, fa), plane_pos(brep, fb)) else {
        return Ok(None);
    };
    let [p0, p1] = crossing.ends;
    let axis = p1 - p0;
    let len = axis.length();
    if len <= crossing.tol {
        return Ok(None);
    }
    let dir = axis / len;
    // the crossing itself runs within its tolerance of its chord over its whole interval
    let Some(crossing_hull) = crossing.hull.as_deref() else {
        return Ok(None);
    };
    if !crossing_hull
        .iter()
        .all(|&(q, e)| offset_bound(p0, dir, Vec3::ZERO, q, e) <= crossing.tol)
    {
        return Ok(None);
    }
    let fa_tol = zone_tol3d(k, brep.topology_tolerance(fa).unwrap_or(0.0));
    let fb_tol = zone_tol3d(k, brep.topology_tolerance(fb).unwrap_or(0.0));
    let mut def_on_fb: Vec<Side> = Vec::new();
    let mut def_on_fa: Vec<Side> = Vec::new();
    for def in defs.iter().filter(|d| d.id != crossing.id) {
        let edge_side = match def.src {
            [(PointClassType::Edge, Some(e)), (PointClassType::Face, Some(f))]
                if f == fb && brep.edge_is_connected_to_face(e, fa)? =>
            {
                Some((true, e, fa))
            }
            [(PointClassType::Face, Some(f)), (PointClassType::Edge, Some(e))]
                if f == fa && brep.edge_is_connected_to_face(e, fb)? =>
            {
                Some((false, e, fb))
            }
            _ => None,
        };
        let Some((is_a_on_fb, edge, owner_face)) = edge_side else {
            continue;
        };
        let Some(hull) = def.hull.as_deref() else {
            continue;
        };
        // the edge lies on the other face's plane over the whole interval, by its hull, as
        // a face edge must to bound the strip ([`face_edge_sides`])
        let (other_plane, other_face_tol) = if is_a_on_fb {
            (pb, fb_tol)
        } else {
            (pa, fa_tol)
        };
        if edge_on_plane(
            k,
            brep,
            edge,
            hull,
            other_plane,
            other_face_tol,
            crossing.tol,
        )
        .is_none()
        {
            continue;
        }
        let end_tol = crossing.tol.max(def.tol) + edge_end_tol(k, brep, edge)?;
        let Some((off, slack)) = band_offset(p0, dir, len, def.ends, hull, crossing.tol, end_tol)
        else {
            continue;
        };
        if !faces_inward(k, brep, edge, owner_face, off)? {
            continue;
        }
        let side = Side {
            off,
            end_tol,
            slack,
        };
        if is_a_on_fb {
            def_on_fb.push(side);
        } else {
            def_on_fa.push(side);
        }
    }
    if def_on_fb.is_empty() && def_on_fa.is_empty() {
        return Ok(None);
    }
    // the half strips: only the innermost sides bound anything beside the crossing
    let all: Vec<Side> = def_on_fa.iter().chain(&def_on_fb).copied().collect();
    let mut strip = Strip {
        sides: all
            .iter()
            .filter(|s| is_innermost(s, &all))
            .copied()
            .collect(),
        closed: closing_pair(&def_on_fb, &def_on_fa, &[]),
    };
    if strip.closed.is_some() {
        return Ok(Some(strip));
    }
    // an edge of fa's own boundary on fb's plane closes it against an fb edge on fa, and
    // an edge of fb's against an fa edge on fb; every definition still counts as between
    for (face, other_plane, other_face_tol, opposite, rest) in [
        (fa, pb, fb_tol, &def_on_fa, &def_on_fb),
        (fb, pa, fa_tol, &def_on_fb, &def_on_fa),
    ] {
        if opposite.is_empty() {
            continue;
        }
        let own = face_edge_sides(
            k,
            brep,
            face,
            other_plane,
            other_face_tol,
            p0,
            dir,
            len,
            crossing.tol,
        )?;
        if let Some(pair) = closing_pair(&own, opposite, rest) {
            strip.closed = Some(pair);
            return Ok(Some(strip));
        }
    }
    Ok(Some(strip))
}

/// The offset from the crossing line (through `p0` along unit `dir`, `len` long) of the
/// curve with ends `[q0, q1]` and certified hull `hull` (points with the error bounds of
/// their coordinates), when every point of the curve lies within `tol` of the offset of the
/// ends' midpoint (an enclosure over `hull`, [`offset_bound`]), the ends' offsets are within
/// `tol` of each other, the curve covers `[0, len]` within `end_tol` and lies farther from
/// the line than `tol`; else `None`. With it, how far the ends may lie beyond what
/// `end_tol` accepts: across the line, their distance from the offset ([`offset_bound`] of
/// each end, its evaluation error a few units in the last place of its coordinates), and
/// along it, the rounding of their positions along the line (`γ_8` of their distance from
/// `p0` and `len`). An end the test accepts at the extreme, `end_tol` along and that far
/// across, lies within `end_tol` plus that slack of the offset at the crossing's end.
fn band_offset(
    p0: Point3,
    dir: Vec3,
    len: f64,
    [q0, q1]: [Point3; 2],
    hull: &[(Point3, f64)],
    tol: f64,
    end_tol: f64,
) -> Option<(Vec3, f64)> {
    let (s0, s1) = ((q0 - p0).dot(dir), (q1 - p0).dot(dir));
    let r0 = (q0 - p0) - dir * s0;
    let r1 = (q1 - p0) - dir * s1;
    let off = (r0 + r1) / 2.0;
    let parallel = (r0 - r1).length() <= tol
        && hull
            .iter()
            .all(|&(q, e)| offset_bound(p0, dir, off, q, e) <= tol);
    let covers = s0.min(s1) <= end_tol && s0.max(s1) >= len - end_tol;
    if !(parallel && covers && off.length() > tol) {
        return None;
    }
    let across = |q: Point3| offset_bound(p0, dir, off, q, gamma(8) * q.length());
    let along = gamma(8) * ((q0 - p0).length().max((q1 - p0).length()) + len);
    let slack = (across(q0).max(across(q1)) + along) * (1.0 + gamma(2));
    (!slack.is_nan()).then_some((off, slack))
}

/// An upper bound of `|r(q) - off|`, with `r(q) = (q - p0) - dir ((q - p0) . dir)` the
/// offset of `q` from the line through `p0` along `dir` (unit within rounding), for the
/// point `q` whose coordinates are within `e` of it. `r` is affine in `q` and the norm is
/// convex, so the bound over the points of a convex hull bounds it over the hull. Rounding:
/// the difference `w` rounds by `γ_1 |w|`, the dot by `γ_3 |w|`, the product and the
/// subtraction by `γ_2 |w|` more; a coordinate error `e` moves `r` by at most `2 √3 e`; the
/// final norm rounds by `γ_4`. `NaN` propagates, so a caller comparing with `<=` refuses it.
fn offset_bound(p0: Point3, dir: Vec3, off: Vec3, q: Point3, e: f64) -> f64 {
    let w = q - p0;
    let r = w - dir * w.dot(dir);
    ((r - off).length() + 4.0 * gamma(8) * w.length() + 4.0 * e) * (1.0 + gamma(4))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;
    use crate::geom::extent1d::Extent1d;
    use crate::nurbs::b_spline_curve::{BSplineCurve, BSplineCurveForm, CanonicalData, KnotType};

    const TOL: f64 = 1e-5;
    const LEN: f64 = 10.0;
    const OFF: f64 = 5e-6;

    fn cubic(points: &[Point3; 4]) -> Curve {
        Curve::from(
            BSplineCurve::create_canonical(&CanonicalData {
                dim: 3,
                degree: 3,
                control_points: points,
                form: BSplineCurveForm::Unspecified,
                knot_multiplicities: &[4, 4],
                knots: &[0.0, 1.0],
                knot_type: KnotType::Unspecified,
                weights: None,
                trim: None,
            })
            .unwrap(),
        )
    }

    /// Whether `curve` over `[0, 1]` lies within the band of the plane y = 0 on its side
    /// above (`.0`) and below (`.1`), by its certified hull.
    fn sides_of(curve: &Curve) -> Option<(bool, bool)> {
        let hull = curve.hull_points_over(&Extent1d::from_min_max(0.0, 1.0))?;
        let plane = PlanePos {
            origin: Point3::ZERO,
            unit_normal: Vec3::Y,
        };
        Some((
            hull_within_band_on_side(&hull, plane, 1.0, TOL),
            hull_within_band_on_side(&hull, plane, -1.0, TOL),
        ))
    }

    /// From tangency-labs/solidcraft#16146: a boundary whose start, midpoint and end lie in
    /// the band but which bows far off it in between is no bound (the samples pass, the
    /// enclosure does not), so the crossing is kept.
    #[test]
    fn a_bowed_boundary_is_no_bound() {
        let k = Kernel::default();
        let h = 100.0 * TOL;
        let curve = cubic(&[
            Point3::new(0.0, OFF, 0.0),
            Point3::new(LEN / 3.0, OFF + h, 0.0),
            Point3::new(2.0 * LEN / 3.0, OFF - h, 0.0),
            Point3::new(LEN, OFF, 0.0),
        ]);
        for t in [0.0, 0.5, 1.0] {
            let q = curve.evaluate_point(&k, t).unwrap();
            assert!(q.y.abs() < TOL, "sample {t} is in the band");
        }
        let t = (3.0 - 3.0_f64.sqrt()) / 6.0;
        let bulge = curve.evaluate_point(&k, t).unwrap().y - OFF;
        assert!(bulge > 25.0 * TOL, "bulge {bulge}");
        assert_eq!(sides_of(&curve), Some((false, false)));
    }

    /// From tangency-labs/solidcraft#16146: a B-spline whose control points lie on one line in
    /// the band, and a line segment, bound the strip, each hull point within the band.
    #[test]
    fn a_straight_spline_or_line_bounds_the_strip() {
        let straight = cubic(&[
            Point3::new(0.0, OFF, 0.0),
            Point3::new(LEN / 4.0, OFF, 0.0),
            Point3::new(LEN / 2.0, OFF, 0.0),
            Point3::new(LEN, OFF, 0.0),
        ]);
        let line = Curve::from(
            Line::create_line_segment(
                3,
                Point3::new(0.0, OFF, 0.0),
                Point3::new(LEN, OFF, 0.0),
                None,
            )
            .unwrap(),
        );
        for curve in [straight, line] {
            assert_eq!(sides_of(&curve), Some((true, true)));
        }
    }

    /// A hull point with a NaN coordinate, or a NaN error bound, never lies in the band:
    /// the comparison refuses NaN instead of dropping it as `f64::max` would.
    #[test]
    fn a_nan_hull_point_is_no_bound() {
        let plane = PlanePos {
            origin: Point3::ZERO,
            unit_normal: Vec3::Y,
        };
        let good = (Point3::new(0.0, OFF, 0.0), 0.0);
        for bad in [
            (Point3::new(1.0, f64::NAN, 0.0), 0.0),
            (Point3::new(1.0, OFF, 0.0), f64::NAN),
        ] {
            for sense in [1.0, -1.0] {
                assert!(hull_within_band_on_side(&[good], plane, sense, TOL));
                assert!(!hull_within_band_on_side(&[good, bad], plane, sense, TOL));
            }
        }
    }

    /// The face's boundary is in its own plane, within the edge's tolerance of the edge
    /// curve: a hull point 5e-6 from the other plane is in the band of 1e-5 when the edge
    /// lies on its face's plane with the default tolerance, but not when the edge sits
    /// 1.5e-5 off its face's plane, nor when its tolerance has grown to 1e-4 across a
    /// crossing of sine 0.1. Either may hide a real crossing.
    /// An edge end on the other plane within the edge's own tolerance, as along an edge two
    /// faces share, counts on neither side; past the edge's tolerance (times the planes'
    /// sine) and its offset from the face's own plane, it counts on its side. The rounding
    /// alone, as before, counted the first.
    #[test]
    fn an_edge_end_within_its_tolerance_of_the_other_plane_is_on_neither_side() {
        let other = PlanePos {
            origin: Point3::new(0.0, 0.0, 0.0),
            unit_normal: Vec3::new(0.0, 1.0, 0.0),
        };
        let own = |off: f64| PlanePos {
            origin: Point3::new(0.0, 0.0, off),
            unit_normal: Vec3::new(0.0, 0.0, 1.0),
        };
        let q = |y: f64| Point3::new(1.0, y, 0.0);
        let (sine, zone) = (1.0, 1e-7);
        assert_eq!(beside(own(0.0), other, sine, zone, q(5e-8)), (false, false));
        assert_eq!(
            beside(own(0.0), other, sine, zone, q(-5e-8)),
            (false, false)
        );
        assert_eq!(beside(own(0.0), other, sine, zone, q(2e-7)), (true, false));
        assert_eq!(beside(own(0.0), other, sine, zone, q(-2e-7)), (false, true));
        // the end 2e-7 off the face's own plane: its 2e-7 above no longer counts
        assert_eq!(
            beside(own(2e-7), other, sine, zone, q(2e-7)),
            (false, false)
        );
        assert_eq!(
            beside(own(0.0), other, sine, f64::NAN, q(1.0)),
            (false, false)
        );
    }

    #[test]
    fn an_edge_off_its_plane_or_with_a_grown_tolerance_widens_the_bound() {
        let other = PlanePos {
            origin: Point3::ZERO,
            unit_normal: Vec3::Y,
        };
        let own = |off: f64| PlanePos {
            origin: Point3::new(0.0, 0.0, off),
            unit_normal: Vec3::Z,
        };
        let q = Point3::new(1.0, 5e-6, 0.0);
        let sine = 0.1;
        let slack = |off: f64, edge_zone: f64| boundary_slack(own(off), sine, edge_zone, q, 0.0);
        let inside = |s: f64| hull_within_band_on_side(&[(q, s)], other, 1.0, TOL);
        assert!(inside(slack(0.0, 1e-5)));
        assert!(!inside(slack(1.5e-5, 1e-5)));
        assert!(!inside(slack(0.0, 1e-4)));
        assert!(boundary_slack(own(0.0), sine, f64::NAN, q, 0.0).is_nan());
    }

    /// A strip side ([`band_offset`]) 1e-3 off the crossing along x, `[0, LEN]`.
    const SIDE_OFF: f64 = 1e-3;

    /// The band offset of `curve` over `[0, 1]` from the crossing along x, `[0, LEN]`.
    fn offset_of(k: &Kernel, curve: &Curve) -> Option<Vec3> {
        let ivl = Extent1d::from_min_max(0.0, 1.0);
        let ends = [
            curve.evaluate_point(k, 0.0).unwrap(),
            curve.evaluate_point(k, 1.0).unwrap(),
        ];
        let hull = curve.hull_points_over(&ivl)?;
        band_offset(Point3::ZERO, Vec3::X, LEN, ends, &hull, TOL, TOL).map(|(off, _)| off)
    }

    /// A strip side whose start, midpoint and end lie on the band `y = SIDE_OFF` but which
    /// bows a hundred tolerances off it in between is no side: the samples pass, the
    /// enclosure over its control points does not.
    #[test]
    fn a_bowed_boundary_is_no_strip_side() {
        let k = Kernel::default();
        let h = 100.0 * TOL;
        let curve = cubic(&[
            Point3::new(0.0, SIDE_OFF, 0.0),
            Point3::new(LEN / 3.0, SIDE_OFF + h, 0.0),
            Point3::new(2.0 * LEN / 3.0, SIDE_OFF - h, 0.0),
            Point3::new(LEN, SIDE_OFF, 0.0),
        ]);
        for t in [0.0, 0.5, 1.0] {
            let q = curve.evaluate_point(&k, t).unwrap();
            assert!((q.y - SIDE_OFF).abs() <= TOL, "sample {t} is on the band");
        }
        assert_eq!(offset_of(&k, &curve), None);
    }

    /// A B-spline whose control points lie on the band, and a line segment, are strip sides.
    #[test]
    fn a_straight_spline_or_line_is_a_strip_side() {
        let k = Kernel::default();
        let straight = cubic(&[
            Point3::new(0.0, SIDE_OFF, 0.0),
            Point3::new(LEN / 4.0, SIDE_OFF, 0.0),
            Point3::new(LEN / 2.0, SIDE_OFF, 0.0),
            Point3::new(LEN, SIDE_OFF, 0.0),
        ]);
        let off = offset_of(&k, &straight).unwrap();
        assert!((off.y - SIDE_OFF).abs() <= TOL && off.x.abs() <= TOL);
        let line = Curve::from(
            Line::create_line_segment(
                3,
                Point3::new(0.0, SIDE_OFF, 0.0),
                Point3::new(LEN, SIDE_OFF, 0.0),
                None,
            )
            .unwrap(),
        );
        let off = offset_of(&k, &line).unwrap();
        assert!((off.y - SIDE_OFF).abs() <= TOL);
    }

    fn side(y: f64) -> Side {
        Side {
            off: Vec3::new(0.0, y, 0.0),
            end_tol: TOL,
            slack: 0.0,
        }
    }

    /// Two parallel hole edges on one side of the crossing, the farther listed first: the
    /// strip closes at the nearer one, and a side of either kind between a pair and the
    /// crossing keeps that pair from closing it.
    #[test]
    fn the_strip_closes_at_its_innermost_sides() {
        let (near, far, below) = (side(1e-3), side(3e-3), side(-2e-3));
        let [a, b] = closing_pair(&[far, near], &[below], &[]).unwrap();
        assert_eq!((a.off, b.off), (near.off, below.off));
        // an edge of the other kind nearer the line on the same side
        assert!(closing_pair(&[far], &[below], &[near]).is_none());
        assert!(closing_pair(&[near], &[side(-3e-3)], &[side(-1e-3)]).is_none());
        // nothing on the other side
        assert!(closing_pair(&[near, far], &[], &[]).is_none());
        let only = [near, far, below];
        let inner: Vec<f64> = only
            .iter()
            .filter(|s| is_innermost(s, &only))
            .map(|s| s.off.y)
            .collect();
        assert_eq!(inner, vec![1e-3, -2e-3]);
    }

    /// A strip side whose end the band test accepts at its extreme, `end_tol` short of the
    /// crossing's end along it and nearly the tolerance off the band across it (its ends
    /// 0.9 tolerances apart across): the contact at the crossing's end reaches that edge
    /// end, the half strip's and the closed strip's alike. Within `end_tol` alone it is
    /// not (`hypot(0.99, 0.45) > 1`).
    #[test]
    fn a_contact_reaches_an_edge_end_the_band_accepts_at_its_extreme() {
        let end_tol = TOL;
        let q0 = Point3::new(0.99 * end_tol, SIDE_OFF + 0.45 * TOL, 0.0);
        let q1 = Point3::new(LEN, SIDE_OFF - 0.45 * TOL, 0.0);
        let hull = [(q0, 0.0), (q1, 0.0)];
        let (off, slack) =
            band_offset(Point3::ZERO, Vec3::X, LEN, [q0, q1], &hull, TOL, end_tol).unwrap();
        assert!((off.y - SIDE_OFF).abs() <= 1e-15, "{off:?}");
        let up = Side {
            off,
            end_tol,
            slack,
        };
        let old = DeclaredContact {
            a: Point3::ZERO,
            b: off,
            radius: end_tol,
        };
        assert!(!old.holds(q0));
        let half = Strip {
            sides: vec![up],
            closed: None,
        };
        let closed = Strip {
            sides: vec![up, side(-SIDE_OFF)],
            closed: Some([up, side(-SIDE_OFF)]),
        };
        for strip in [half, closed] {
            let contacts = strip.contacts_at(Point3::ZERO);
            assert_eq!(contacts.len(), 1);
            assert!(contacts[0].holds(q0), "{:?}", contacts[0]);
            assert!(contacts[0].holds(Point3::ZERO));
        }
        // a point a tolerance farther along stays out
        let past = Point3::new(q0.x + 2.0 * TOL, q0.y, 0.0);
        assert!(!Strip {
            sides: vec![up],
            closed: None
        }
        .contacts_at(Point3::ZERO)[0]
            .holds(past));
    }
}
