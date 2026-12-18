//! Healing tolerance-scale defects of a B-rep by exact topology edits whose every decision is a
//! certified bound (not upstream): edges that lie wholly within their tolerance of one of their
//! vertices are squeezed into it, the edges that met the removed vertex are re-ended exactly at
//! the survivor, and the faces this leaves bounded by two coincident edges are collapsed.
//!
//! Upstream: none. SMLib's healer has the same aim in `SmHealData::Fix_DegenEdges`
//! ([`crate::heal::heal_data`]), but it finds degenerate edges by a sampled length against the
//! context's approximation tolerance (so an edge shorter than its own, larger tolerance is not
//! one), always keeps the start vertex, and leaves the neighbour edges' curves ending at the
//! vertex it deletes. The healer's step now decides with [`short_edge_bound`] and squeezes with
//! [`collapse_short_edge`] (`HealData::fix_degen_edges`), each edge into its own midpoint.
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`short_edge_bound`], [`squeeze_targets`], [`collapse_short_edge`], [`collapse_short_edges`] | none (`SmHealData::Fix_DegenEdges` does the squeeze uncertified) |
//! | [`collapse_coincident_two_edge_faces`], [`cut_degenerate_pieces`], [`heal_short_edges_and_slivers`] | none |
//!
//! **Certificates.** Every acceptance is an outward-rounded bound over the whole curve, never a
//! sample (`docs/definitions-and-certificates.md` §7.5, §7.6):
//! - vertices joined by edges shorter than their tolerance form clusters, and each cluster's
//!   point `P` is the centre of the box of its vertices ([`squeeze_targets`]; for one short
//!   edge, the midpoint of its two vertices). An edge is squeezed into `P` only when its whole
//!   curve lies within the edge's tolerance of `P`
//!   ([`crate::heal::stitch::bounds::curve_to_point`]: interval de Boor enclosures of every
//!   knot span). The vertex kept moves to `P`, the other goes, and every edge that met either
//!   vertex has that end moved to `P`;
//! - each such edge gets a new curve whose end is `P`: a line is rebuilt through its other end
//!   and `P`; any other curve with a B-spline form has that form, trimmed to the edge, with its
//!   end control point moved onto `P` (a clamped end is its end control point). The new curve
//!   is accepted only when its whole distance from every face the edge bounds is certified
//!   within half the edge's tolerance ([`crate::query::curve_surface_gap::curve_face_gap_bound`];
//!   half: SMLib holds an edge's tolerance to at least twice its gap to its faces, and raises it
//!   to that when a trim is attached), its end within half the vertex's tolerance of `P`
//!   ([`crate::heal::stitch::bounds::point_at_curve`]), and its other end (which the trimmed
//!   form may have snapped to a knot) within its own vertex's tolerance of that vertex;
//! - a trim on a plane is made exactly: the plane's parameters are an affine map of space, so
//!   the curve's control points mapped into them give the curve's projection onto the plane, on
//!   the curve's own knots and weights. On any other surface SMLib's trim maker makes it
//!   (`CreateUVTrimCurve`), which raises the edge's tolerance when it needs to: the heal's
//!   caller refuses a result where any tolerance grew;
//! - a face bounded by two edges between the same two vertices is collapsed only when the two
//!   curves are within the kept edge's tolerance of each other everywhere
//!   ([`crate::heal::stitch::bounds::curves`], under their endpoint correspondence), the kept
//!   edge's curve is within half its tolerance of the face across the removed edge (the face
//!   that will use it), and the kept edge's tolerance is the larger;
//! - a piece of no length is cut out of a B-spline (a Bézier piece between two C0 joints whose
//!   control points the check calls one point) only when the cut moves the curve no farther
//!   than the edge's tolerance and the new curve is within half of it from its faces. Several
//!   cuts on one edge are bounded by the sum of their bounds, from the curve as read.
//!
//! No tolerance is grown: what cannot be certified is left as it is and reported with why
//! ([`Refusal`]).
//!
//! Deviations: no recursion. One squeeze removes an edge, so the passes are bounded by the
//! edge count, each at most [`MAX_EDGES`] edges; cancellation is polled per edge (in the
//! squeeze's clusters too) and per cut.

use std::collections::{BTreeMap, BTreeSet};
use std::panic::{catch_unwind, resume_unwind, AssertUnwindSafe};

use crate::blend::fillet_section::interval::Ivl;
use crate::blend::fillet_section::series::V3;
use crate::blend::fillet_section::station::{as_b_spline, Nurbs as SurfaceNet};
use crate::curve::curve::{Curve, CurveKind};
use crate::curve::ellipse::p2::foot_angle;
use crate::curve::ellipse::Ellipse;
use crate::curve::line::Line;
use crate::error::EntityRef;
use crate::error::{ignored, Result, SolidError};
use crate::geom::assert_array::ObjectKey;
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::certified::next_up;
use crate::geom::context::Context;
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::geom::nurbs_enclosure::nurbs_partials_over_box;
use crate::geom::tol::{is_zero_to_tol, ZONE_TOL_3D};
use crate::geom::vector2d::Point2;
use crate::heal::stitch::bounds;
use crate::kernel::Kernel;
use crate::math::{det, Point3, Vec3, EFF_ZERO};
use crate::nurbs::b_spline_curve::p2::ControlPointForm;
use crate::nurbs::b_spline_curve::p3::{is_zero_speed_tangent_end, EdgeEnds, COSINE_TOL};
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::b_spline_surface::SurfParamType;
use crate::nurbs::crv_basic::Curve as Nurbs;
use crate::nurbs::geom::Interval as NurbsInterval;
use crate::nurbs::math::{CPoint, NOW, NOZ};
use crate::nurbs::nurbs_crv::to_euclid;
use crate::query::curve_surface_gap::{curve_face_gap_bound, curve_face_gap_bound_within};
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::p5::DropPointOptions;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::brep::p1;
use crate::topology::brep::validation::{
    check_local_indexed, edge_ends, BrepCheck, CheckLevel, LocalIndex,
};
use crate::topology::edge::{self, NotifyEnv};
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::edgeuse::p3 as eu3;
use crate::topology::face::p2 as face2;
use crate::topology::loopuse as lu1;
use crate::topology::{
    vertex, vertexuse, Brep, EdgeId, EdgeuseId, FaceId, NamingScheme, VertexId, VertexuseId,
};

const OP: &str = "heal::tolerance_defects";

/// The most edges one pass looks at.
pub const MAX_EDGES: usize = 1 << 20;

/// How far a curve may lie from a face it bounds, as a share of its edge's tolerance: SMLib
/// holds an edge's tolerance to at least twice that gap (`SmEdgeuse::SetUVTrimCurve` raises it
/// to twice the gap it is given).
pub(super) const GAP_SHARE: f64 = 0.5;

/// Why an edit was not made: the proof it needs was not found.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Refusal {
    /// The edge is closed (one vertex at both ends).
    Closed,
    /// No enclosure of the edge's curve is known (a curve kind the bounds do not cover).
    NotEnclosed,
    /// The edge reaches farther than its tolerance from the midpoint of its vertices, where it
    /// would be squeezed: the certified bound.
    TooLong(f64),
    /// Another edge also joins the edge's two vertices: squeezing would close it on itself.
    Parallel(EdgeId),
    /// An edge meeting the edge's vertices is closed there.
    NeighbourClosed(EdgeId),
    /// An edge meeting the edge's vertices has no curve that can be re-ended (no line and no
    /// B-spline form).
    NeighbourKind(EdgeId),
    /// An edge meeting the edge's vertices, re-ended, is not certified within half its
    /// tolerance of one of its faces: the bound, or `None` when none could be found.
    NeighbourOffFace(EdgeId, FaceId, Option<f64>),
    /// An edge meeting the edge's vertices, re-ended, does not end within half the vertex's
    /// tolerance of the new point, or its other end is not within its own vertex's tolerance
    /// of that vertex: the bound.
    NeighbourEnd(EdgeId, f64),
    /// The new point is not certified within half the kept vertex's tolerance of a face
    /// around it (bounded by the gap of a re-ended edge's whole curve to that face plus the
    /// new point's distance from that curve's end): the bound.
    VertexOffFace(FaceId, f64),
    /// The two edges of a two-edge face are not certified within the kept edge's tolerance of
    /// each other: the bound, or infinity when none could be found.
    NotCoincident(f64),
    /// The kept edge of a two-edge face is not certified within half its tolerance of the
    /// face across the other edge: the bound, or `None`.
    KeptOffFace(FaceId, Option<f64>),
    /// A two-edge face proved coincident was left by the collapse, whose loop area test did
    /// not find it of zero area.
    NotZeroArea,
    /// The kept edge's tolerance is smaller than the other's: collapsing would grow it.
    WouldGrow,
    /// A piece of no length in the edge's curve could not be cut out within the edge's
    /// tolerance: the certified bound of how far that cut, with the edge's cuts before it,
    /// would move the curve as read.
    PieceTooLong(f64),
    /// The edge's curve, a piece of no length cut out, is not certified within half its
    /// tolerance of one of its faces: the bound, or `None`.
    CutOffFace(FaceId, Option<f64>),
    /// The edge's curve, a piece of no length cut out, does not end within its vertex's
    /// tolerance of the vertex: the bound.
    CutEnd(f64),
    /// Remaking a trim after the edit failed (`cut` distinguishes a curve cut from a squeeze or
    /// collapse).
    TrimFailed {
        /// Whether the refusal is from [`cut_degenerate_pieces`].
        cut: bool,
    },
    /// Remaking a trim after the edit would grow an edge or vertex tolerance (`cut` distinguishes
    /// a curve cut from a squeeze or collapse).
    TrimWouldGrow {
        /// Whether the refusal is from [`cut_degenerate_pieces`].
        cut: bool,
    },
    /// The edit would introduce a new local validity check failure (`cut` distinguishes a curve
    /// cut from a squeeze or collapse).
    CheckRegressed {
        /// Whether the refusal is from [`cut_degenerate_pieces`].
        cut: bool,
    },
}

/// An edge squeezed into a vertex.
#[derive(Clone, Debug, PartialEq)]
pub struct Squeezed {
    /// The edge removed.
    pub edge: EdgeId,
    /// The vertex kept, moved to the midpoint of the two.
    pub survivor: VertexId,
    /// The vertex removed.
    pub removed: VertexId,
    /// The certified bound of the edge's distance from the midpoint (at most its tolerance).
    pub bound: f64,
    /// How far the vertex kept moved (half the distance between the two vertices).
    pub moved: f64,
    /// The edges re-ended at the midpoint, each with the largest certified gap of its new
    /// curve to its faces.
    pub re_ended: Vec<(EdgeId, f64)>,
}

/// What [`collapse_short_edges`] and [`collapse_coincident_two_edge_faces`] did, and what they
/// would have done but could not prove.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Healed {
    /// Over-wide edge and vertex tolerances tightened to certified bounds without moving geometry.
    pub tightened_edges: usize,
    /// Vertices of the tightened edges whose tolerances could also be tightened.
    pub tightened_vertices: usize,
    /// The edges squeezed, in order.
    pub squeezed: Vec<Squeezed>,
    /// The two-edge faces collapsed, each with the certified bound of its edges' distance.
    pub collapsed: Vec<(FaceId, f64)>,
    /// Coincident consecutive edge hairpins folded out of a face, with their certified bound.
    pub folded_hairpins: Vec<(FaceId, f64)>,
    /// Valid-length edges whose degenerate UV trims were rebuilt cleanly.
    pub rebuilt_trims: Vec<EdgeId>,
    /// Pieces of no length cut out of edge curves: the edge and the certified bound of how far
    /// its cuts, together, moved the curve.
    pub cut_pieces: Vec<(EdgeId, f64)>,
    /// Edges shorter than their tolerance by their vertices that were left, with why, and
    /// edges whose pieces of no length were left uncut, with why ([`Refusal::is_cut`]).
    pub refused_edges: Vec<(EdgeId, Refusal)>,
    /// Two-edge faces that were left, with why.
    pub refused_faces: Vec<(FaceId, Refusal)>,
    /// Partially coincident or equal-endpoint hairpin edge pairs folded on multi-edge faces.
    pub partial_folded_hairpins: usize,
    /// Pinched sliver vertices merged or snapped to close partially coincident loops.
    pub collapsed_sliver_vertices: usize,
    /// Degenerate 2D trim curves rebuilt cleanly without growing edge tolerances.
    pub partial_rebuilt_trims: usize,
    /// Largest certified curve or gap bound accepted by partial-coincidence healing, mm.
    pub largest_partial_bound: f64,
    /// Whether oversized imported tolerances were tightened using certified gap bounds.
    pub tightened_tolerances: bool,
}

impl Healed {
    /// Whether any certified heal edit was applied.
    #[must_use]
    pub fn any_edit(&self) -> bool {
        self.tightened_edges > 0
            || self.tightened_vertices > 0
            || !self.squeezed.is_empty()
            || !self.collapsed.is_empty()
            || !self.folded_hairpins.is_empty()
            || !self.rebuilt_trims.is_empty()
            || !self.cut_pieces.is_empty()
            || self.partial_folded_hairpins > 0
            || self.collapsed_sliver_vertices > 0
            || self.partial_rebuilt_trims > 0
            || self.tightened_tolerances
    }
}

impl Refusal {
    /// Whether this is a refusal of [`cut_degenerate_pieces`] (which runs once, before the
    /// squeezes) rather than of a squeeze or collapse.
    pub fn is_cut(&self) -> bool {
        matches!(
            self,
            Refusal::PieceTooLong(_)
                | Refusal::CutOffFace(..)
                | Refusal::CutEnd(_)
                | Refusal::TrimFailed { cut: true }
                | Refusal::TrimWouldGrow { cut: true }
                | Refusal::CheckRegressed { cut: true }
        )
    }
}

pub(super) fn invalid(what: &'static str) -> SolidError {
    SolidError::invalid_input(OP, what)
}

pub(super) fn curve_of(b: &Brep, e: EdgeId) -> Result<&Curve> {
    edge::curve(b, e)?.ok_or_else(|| invalid("an edge without a curve"))
}

/// The vertex an edge's squeeze keeps (the end with the larger tolerance; the start on a tie)
/// and the other, or `None` for a closed edge.
fn ends(b: &Brep, e: EdgeId) -> Result<Option<(VertexId, VertexId)>> {
    let (s, t) = edge::start_end_vertices(b, e)?;
    let (Some(s), Some(t)) = (s, t) else {
        return Err(invalid("an edge without its vertices"));
    };
    if s == t {
        return Ok(None);
    }
    Ok(Some(
        if vertex::tolerance(b, t)? > vertex::tolerance(b, s)? {
            (t, s)
        } else {
            (s, t)
        },
    ))
}

/// `x <= bound`, false for a NaN.
pub(super) fn within(x: f64, bound: f64) -> bool {
    x <= bound
}

/// `x > 0`, false for a NaN.
pub(super) fn positive(x: f64) -> bool {
    x > 0.0
}

/// The midpoint of two points.
pub(super) fn midpoint(a: Point3, c: Point3) -> Point3 {
    Point3::new(0.5 * (a.x + c.x), 0.5 * (a.y + c.y), 0.5 * (a.z + c.z))
}

/// A certified bound of how far edge `e`'s curve, over its whole interval, lies from `p`, the
/// point a squeeze would put its two vertices at (by default the midpoint of the two):
/// `Err(Refusal)` for a closed edge or one whose curve has no enclosure. The edge is short (lies
/// within its tolerance of the point) when the bound is at most [`edge::tolerance`].
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling edge; `InvalidInput` for an edge without a curve
/// or vertices.
pub fn short_edge_bound(
    b: &Brep,
    e: EdgeId,
    p: Option<Point3>,
) -> Result<std::result::Result<f64, Refusal>> {
    let Some((v, w)) = ends(b, e)? else {
        return Ok(Err(Refusal::Closed));
    };
    let p = match p {
        Some(p) => p,
        None => midpoint(vertex::point(b, v)?, vertex::point(b, w)?),
    };
    let c = curve_of(b, e)?;
    Ok(match bounds::curve_to_point(c, &edge::interval(b, e)?, p) {
        Ok(r) if r.is_finite() => Ok(r),
        _ => Err(Refusal::NotEnclosed),
    })
}

/// The root of `i`'s cluster in the disjoint-set forest `parent` ([`squeeze_targets`]): its
/// smallest vertex index, as a parent is always a smaller index (so the walk ends). Every
/// vertex on the walk is pointed at the root afterwards (path compression), so a cluster
/// joined as a chain is walked in full once, not once per vertex; the roots stay the same.
fn root(parent: &mut [usize], i: usize) -> usize {
    let mut r = i;
    while let Some(&q) = parent.get(r) {
        if q == r {
            break;
        }
        r = q;
    }
    let mut x = i;
    while x != r {
        let Some(slot) = parent.get_mut(x) else {
            break;
        };
        let next = *slot;
        *slot = r;
        x = next;
    }
    r
}

/// The point each vertex goes to when the short edges around it are squeezed: vertices joined
/// by edges whose ends lie within the edge's tolerance of each other (the candidates) form
/// clusters, and a cluster goes to the centre of the box of its points, which no point of it is
/// farther from than half the box's diagonal. One point per cluster, fixed before any squeeze,
/// so a cluster of several short edges (a sliver triangle) ends at one place however its
/// squeezes are ordered; vertices of no cluster are not listed.
///
/// Cancellation is polled per edge.
///
/// # Errors
///
/// Those of the topology reads; `Cancelled` when `k`'s token is.
pub fn squeeze_targets(k: &Kernel, b: &Brep) -> Result<Vec<(VertexId, Point3)>> {
    let vertices = p1::vertices(b, None)?;
    let positions: BTreeMap<VertexId, usize> =
        vertices.iter().enumerate().map(|(i, &v)| (v, i)).collect();
    let index = |v: VertexId| positions.get(&v).copied();
    let mut parent: Vec<usize> = (0..vertices.len()).collect();
    let mut joined = vec![false; vertices.len()];
    for e in p1::edges(b, None)? {
        k.check_cancelled(OP)?;
        let Some((v, w)) = ends(b, e)? else {
            continue;
        };
        let d = bounds::points(vertex::point(b, v)?, vertex::point(b, w)?)?;
        if !within(d, edge::tolerance(b, e)?) {
            continue;
        }
        let (Some(i), Some(j)) = (index(v), index(w)) else {
            continue;
        };
        let (ri, rj) = (root(&mut parent, i), root(&mut parent, j));
        let (lo, hi) = (ri.min(rj), ri.max(rj));
        if let Some(slot) = parent.get_mut(hi) {
            *slot = lo;
        }
        for x in [i, j] {
            if let Some(slot) = joined.get_mut(x) {
                *slot = true;
            }
        }
    }
    let mut boxes: BTreeMap<usize, (Point3, Point3)> = BTreeMap::new();
    for (i, &v) in vertices.iter().enumerate() {
        if !joined.get(i).copied().unwrap_or(false) {
            continue;
        }
        let r = root(&mut parent, i);
        let p = vertex::point(b, v)?;
        boxes
            .entry(r)
            .and_modify(|(lo, hi)| {
                *lo = Point3::new(lo.x.min(p.x), lo.y.min(p.y), lo.z.min(p.z));
                *hi = Point3::new(hi.x.max(p.x), hi.y.max(p.y), hi.z.max(p.z));
            })
            .or_insert((p, p));
    }
    let mut out = Vec::new();
    for (i, &v) in vertices.iter().enumerate() {
        if !joined.get(i).copied().unwrap_or(false) {
            continue;
        }
        let r = root(&mut parent, i);
        if let Some((lo, hi)) = boxes.get(&r) {
            out.push((v, midpoint(*lo, *hi)));
        }
    }
    Ok(out)
}

/// The B-spline that [`curve_face_gap_bound`] encloses for `c`: a line's own B-spline part, an
/// ellipse's NURB when present, or a B-spline curve itself.
pub(super) fn b_spline_of(c: &Curve) -> Option<&BSplineCurve> {
    match c.kind() {
        CurveKind::BSpline(s) => Some(s),
        CurveKind::Line(l) => Some(&l.base),
        CurveKind::Ellipse(e) if e.base().gw_nurb().is_some() => Some(e.base()),
        _ => None,
    }
}

/// Re-ends `c` (over `ivl`) at `p` at its start (`at_start`) or its end: a line rebuilt
/// through its other end, any other curve's trimmed B-spline form with that end's control
/// point moved onto `p`. `None` for a curve with neither.
fn re_ended(k: &Kernel, b: &Brep, n: EdgeId, at_start: bool, p: Point3) -> Result<Option<Curve>> {
    re_ended_ends(k, b, n, at_start.then_some(p), (!at_start).then_some(p))
}

/// Edge `n`'s curve with its start and/or end re-ended at the given 3D points: a line rebuilt
/// through its endpoints, or any other curve's trimmed B-spline form with its end control
/// points moved. `None` when the curve has no supported form or fewer than two control points.
pub(super) fn re_ended_ends(
    k: &Kernel,
    b: &Brep,
    n: EdgeId,
    start_pt: Option<Point3>,
    end_pt: Option<Point3>,
) -> Result<Option<Curve>> {
    re_end_curve_ends(k, curve_of(b, n)?, edge::interval(b, n)?, start_pt, end_pt)
}

/// Curve `c` (over `ivl`) re-ended at `p` at its start (`at_start`) or its end.
pub(super) fn re_end_curve(
    k: &Kernel,
    c: &Curve,
    ivl: Extent1d,
    at_start: bool,
    p: Point3,
) -> Result<Option<Curve>> {
    re_end_curve_ends(k, c, ivl, at_start.then_some(p), (!at_start).then_some(p))
}

fn re_end_curve_ends(
    k: &Kernel,
    c: &Curve,
    ivl: Extent1d,
    start_pt: Option<Point3>,
    end_pt: Option<Point3>,
) -> Result<Option<Curve>> {
    if let CurveKind::Line(_) = c.kind() {
        let start = match start_pt {
            Some(p) => p,
            None => c.evaluate_point(k, ivl.min())?,
        };
        let end = match end_pt {
            Some(p) => p,
            None => c.evaluate_point(k, ivl.max())?,
        };
        return Ok(Line::create_line_segment(3, start, end, None)
            .ok()
            .map(Curve::from));
    }
    let Some(mut t) = edge::create_trimmed_nurbs_curve_in_interval(k, c, ivl)? else {
        return Ok(None);
    };
    let CurveKind::BSpline(s) = t.kind_mut() else {
        return Ok(None);
    };
    let count = s.control_points()?.len();
    if count < 2 {
        return Ok(None);
    }
    let last = count - 1;
    for (index, pt) in [(0, start_pt), (last, end_pt)] {
        let Some(p) = pt else {
            continue;
        };
        let (_, w) = s.control_point(ControlPointForm::EuclideanRational, index)?;
        if !positive(w) {
            return Ok(None);
        }
        s.set_control_point(ControlPointForm::EuclideanRational, index, p, w)?;
    }
    Ok(Some(t))
}

/// Locates a periodic UV seam crossing of `s` on a closed `surface` over `[a, b]` by sampling
/// and binary search, returning a parameter strictly inside `(a, b)` where consecutive
/// unguided drops jump across the period in U or V.
fn find_periodic_seam(
    k: &Kernel,
    s: &BSplineCurve,
    surface: &Surface,
    domain: &Extent2d,
    closed_u: bool,
    closed_v: bool,
    a: f64,
    b: f64,
) -> Result<Option<f64>> {
    const SAMPLES: usize = 8;
    if !positive(b - a) || (!closed_u && !closed_v) {
        return Ok(None);
    }
    let u_span = domain.u_max() - domain.u_min();
    let v_span = domain.v_max() - domain.v_min();
    let jumped = |u0: Point2, u1: Point2| -> bool {
        (closed_u && positive(u_span) && (u1.x - u0.x).abs() > 0.5 * u_span)
            || (closed_v && positive(v_span) && (u1.y - u0.y).abs() > 0.5 * v_span)
    };
    let drop_at = |t: f64| -> Result<Option<Point2>> {
        let Some(pt) = ignored(s.evaluate_point(t))? else {
            return Ok(None);
        };
        let opts = DropPointOptions::default();
        Ok(
            ignored(surface.drop_point::<NoObject>(k, pt, domain, &opts))?
                .filter(|d| d.success)
                .map(|d| d.result_uv),
        )
    };

    let mut prev: Option<(f64, Point2)> = None;
    let mut bracket: Option<(f64, Point2, f64)> = None;
    for i in 0..=SAMPLES {
        k.check_cancelled(OP)?;
        let t = if i == SAMPLES {
            b
        } else {
            a + (b - a) * (i as f64) / (SAMPLES as f64)
        };
        let Some(uv) = drop_at(t)? else {
            prev = None;
            continue;
        };
        if let Some((t0, uv0)) = prev {
            if jumped(uv0, uv) {
                bracket = Some((t0, uv0, t));
                break;
            }
        }
        prev = Some((t, uv));
    }
    let Some((mut lo, mut uv_lo, mut hi)) = bracket else {
        return Ok(None);
    };
    for _ in 0..54 {
        k.check_cancelled(OP)?;
        let mid = 0.5 * (lo + hi);
        if !(lo < mid && mid < hi) {
            break;
        }
        let Some(uv_mid) = drop_at(mid)? else {
            break;
        };
        if jumped(uv_lo, uv_mid) {
            hi = mid;
        } else {
            lo = mid;
            uv_lo = uv_mid;
        }
    }
    let t_seam = 0.5 * (lo + hi);
    if t_seam > a && t_seam < b {
        Ok(Some(t_seam))
    } else if lo > a && lo < b {
        Ok(Some(lo))
    } else if hi > a && hi < b {
        Ok(Some(hi))
    } else {
        Ok(None)
    }
}

/// Exact binomial coefficient `C(n, k)` via Pascal recurrence (no integer division).
fn binom(n: usize, k: usize) -> f64 {
    let k = k.min(n.saturating_sub(k));
    let mut row = vec![0_u64; k + 1];
    if let Some(slot) = row.first_mut() {
        *slot = 1;
    }
    for _ in 0..n {
        for j in (1..=k).rev() {
            let add = row.get(j - 1).copied().unwrap_or(0);
            if let Some(slot) = row.get_mut(j) {
                *slot = slot.saturating_add(add);
            }
        }
    }
    row.get(k).copied().unwrap_or(0) as f64
}

/// Extracts the outward-rounded homogeneous Bézier control-point intervals `[x, y, z, w]` of `orig`
/// over `[t_lo, t_hi]` inside knot `span` (`u[span] <= t_lo < t_hi <= u[span + 1]`). Returns
/// `None` if prerequisites fail, a knot denominator is unproved, or any interval overflows.
fn extract_span_bezier_ivl(
    orig: &Nurbs,
    span: usize,
    t_lo: f64,
    t_hi: f64,
) -> Option<Vec<[Ivl; 4]>> {
    let p = orig.degree();
    let u = orig.knots();
    let pw = orig.cpts();
    if p == 0 || p > 8 {
        return None;
    }
    let first = span.checked_sub(p)?;
    let (&ka, &kb) = (u.get(span)?, u.get(span + 1)?);
    if !(ka.is_finite()
        && kb.is_finite()
        && t_lo.is_finite()
        && t_hi.is_finite()
        && ka <= t_lo
        && t_lo < t_hi
        && t_hi <= kb)
    {
        return None;
    }
    let slice = pw.get(first..=span)?;
    if slice.len() != p + 1 {
        return None;
    }
    let mut min_weight = f64::INFINITY;
    let mut d: Vec<[Ivl; 4]> = Vec::new();
    for cp in slice {
        let w = if cp.w == NOW { 1.0 } else { cp.w };
        if !cp.x.is_finite()
            || !cp.y.is_finite()
            || !cp.z.is_finite()
            || !w.is_finite()
            || !positive(w)
        {
            return None;
        }
        min_weight = min_weight.min(w);
        d.push([
            Ivl::from(cp.x),
            Ivl::from(cp.y),
            Ivl::from(cp.z),
            Ivl::from(w),
        ]);
    }
    let is_c0_left = u
        .get(first + 1..=span)
        .is_some_and(|sl| sl.iter().all(|&x| x == ka));
    let is_c0_right = u
        .get(span + 1..=span + p)
        .is_some_and(|sl| sl.iter().all(|&x| x == kb));
    if t_lo == ka && t_hi == kb && is_c0_left && is_c0_right {
        return Some(d);
    }

    let u_ivl = Ivl::from(t_lo);
    let v_ivl = Ivl::from(t_hi);
    let mix_ivl = |a: [Ivl; 4], b: [Ivl; 4], alpha: Ivl| -> Option<[Ivl; 4]> {
        let one_minus = Ivl::from(1.0) - alpha;
        let out = [
            one_minus * a[0] + alpha * b[0],
            one_minus * a[1] + alpha * b[1],
            one_minus * a[2] + alpha * b[2],
            one_minus * a[3] + alpha * b[3],
        ];
        let w = Ivl::new(out[3].lo.max(min_weight), out[3].hi);
        let out = [out[0], out[1], out[2], w];
        if !out.into_iter().all(Ivl::is_finite) || !positive(w.lo) {
            return None;
        }
        Some(out)
    };

    // 1. Insert `t_lo` `p` times: right-hand sub-interval [t_lo, u[span+1]] CPs are recorded into `q`.
    let mut q: Vec<[Ivl; 4]> = vec![[Ivl::from(0.0); 4]; p + 1];
    if let (Some(dst), Some(&src)) = (q.get_mut(p), d.get(p)) {
        *dst = src;
    } else {
        return None;
    }
    for r in 1..=p {
        for j in (r..=p).rev() {
            let i = first + j;
            let &k_left = u.get(i)?;
            let &k_right = u.get(i + p + 1 - r)?;
            let denom = Ivl::from(k_right) - Ivl::from(k_left);
            if !denom.is_finite() || !positive(denom.lo) {
                return None;
            }
            let alpha = (u_ivl - Ivl::from(k_left)) / denom;
            let alpha = Ivl::new(alpha.lo.max(0.0), alpha.hi.min(1.0));
            if !alpha.is_finite() {
                return None;
            }
            let left = *d.get(j - 1)?;
            let right = *d.get(j)?;
            let val = mix_ivl(left, right, alpha)?;
            if let Some(slot) = d.get_mut(j) {
                *slot = val;
            }
        }
        if let (Some(dst), Some(&src)) = (q.get_mut(p - r), d.get(p)) {
            *dst = src;
        } else {
            return None;
        }
    }

    // 2. Insert `t_hi` `p` times to isolate Bézier CPs of [t_lo, t_hi].
    let mut bezier: Vec<[Ivl; 4]> = Vec::new();
    bezier.push(*q.first()?);
    for r in 1..=p {
        for j in (r..=p).rev() {
            let &k_right = u.get(span + j - r + 1)?;
            let denom = Ivl::from(k_right) - u_ivl;
            if !denom.is_finite() || !positive(denom.lo) {
                return None;
            }
            let alpha = (v_ivl - u_ivl) / denom;
            let alpha = Ivl::new(alpha.lo.max(0.0), alpha.hi.min(1.0));
            if !alpha.is_finite() {
                return None;
            }
            let left = *q.get(j - 1)?;
            let right = *q.get(j)?;
            let val = mix_ivl(left, right, alpha)?;
            if let Some(slot) = q.get_mut(j) {
                *slot = val;
            }
        }
        bezier.push(*q.get(r)?);
    }
    Some(bezier)
}

/// Certified gap bound from B-spline `s` (over `range`, which must equal `s.natural_interval()`)
/// to an analytic full-turn `SurfaceKind::Cone` (cone or cylinder) face `f` via outward-rounded
/// Bernstein bounds of the quadric `X(u)^2 + Y(u)^2 - R(H(u))^2`. Returns `Ok(None)` when `f` is
/// not a full-turn cone/cylinder or the certificate's prerequisites are not met.
fn cone_face_gap_bound(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    s: &BSplineCurve,
    range: [f64; 2],
) -> Result<Option<f64>> {
    let face_rec = b.face(f)?;
    let Some(surface) = face_rec.surface.as_ref() else {
        return Ok(None);
    };
    let SurfaceKind::Cone(cone) = surface.kind() else {
        return Ok(None);
    };
    let ivl = s.natural_interval();
    if range[0] != ivl.min() || range[1] != ivl.max() {
        return Ok(None);
    }
    let dom = face_rec.uv_domain;
    let nat = cone.rev.base().natural_uv_domain();
    let (dom_u_lo, dom_u_hi, nat_u_lo, nat_u_hi) = if cone.rev.swap_uv {
        (dom.v_min(), dom.v_max(), nat.v_min(), nat.v_max())
    } else {
        (dom.u_min(), dom.u_max(), nat.u_min(), nat.u_max())
    };
    if !(dom_u_lo <= nat_u_lo && dom_u_hi >= nat_u_hi) {
        return Ok(None);
    }
    let corners = [
        Point2::new(dom.u_min(), dom.v_min()),
        Point2::new(dom.u_max(), dom.v_min()),
        Point2::new(dom.u_min(), dom.v_max()),
        Point2::new(dom.u_max(), dom.v_max()),
    ];
    let (mut u_lo, mut u_hi) = (f64::INFINITY, f64::NEG_INFINITY);
    let (mut v_lo, mut v_hi) = (f64::INFINITY, f64::NEG_INFINITY);
    for pt in corners {
        let Some(step_uv) = ignored(cone.convert_uv_from_nurbs_to_step(k, pt))? else {
            return Ok(None);
        };
        if !step_uv.x.is_finite() || !step_uv.y.is_finite() {
            return Ok(None);
        }
        u_lo = u_lo.min(step_uv.x);
        u_hi = u_hi.max(step_uv.x);
        v_lo = v_lo.min(step_uv.y);
        v_hi = v_hi.max(step_uv.y);
    }
    // Exact TwoDiff check for `u_hi - u_lo >= 360.0`: accepts exact `[0.0, 360.0]` sweeps
    // while still rejecting sub-ULP shortfalls such as `[1e-20, 360.0]`.
    let sweep = u_hi - u_lo;
    let v_diff = sweep - u_hi;
    let sweep_err = (u_hi - (sweep - v_diff)) - (u_lo + v_diff);
    let full_turn = sweep.is_finite()
        && sweep_err.is_finite()
        && (sweep > 360.0 || (sweep == 360.0 && sweep_err >= 0.0));
    if !(full_turn && v_lo < v_hi) {
        return Ok(None);
    }

    let (o, rx, ry) = cone.rev.position.canonical();
    let sz = cone.rev.position.z_axis();
    let r0 = cone.base_radius;
    let tan_a = if cone.cylinder {
        0.0
    } else {
        cone.tan_semi_angle()
    };
    if ![
        o.x, o.y, o.z, rx.x, rx.y, rx.z, ry.x, ry.y, ry.z, sz.x, sz.y, sz.z, r0, tan_a,
    ]
    .into_iter()
    .all(f64::is_finite)
    {
        return Ok(None);
    }
    let frame_err = (rx.dot(rx) - 1.0)
        .abs()
        .max((ry.dot(ry) - 1.0).abs())
        .max((sz.dot(sz) - 1.0).abs())
        .max(rx.dot(ry).abs())
        .max(rx.dot(sz).abs())
        .max(ry.dot(sz).abs());
    if frame_err.is_nan() || frame_err > 1e-12 {
        return Ok(None);
    }

    let orig = s.nurb_ref()?;
    let p = orig.degree();
    let orig_u = orig.knots();
    let end = orig.cpts().len();
    if p == 0 || p > 8 || end <= p || orig_u.len() != end + p + 1 {
        return Ok(None);
    }
    let (Some(&t_start), Some(&t_end)) = (orig_u.get(p), orig_u.get(end)) else {
        return Ok(None);
    };
    if !positive(t_end - t_start)
        || !orig_u
            .get(..=p)
            .is_some_and(|sl| sl.iter().all(|&x| x == t_start))
        || !orig_u
            .get(end..)
            .is_some_and(|sl| sl.iter().all(|&x| x == t_end))
    {
        return Ok(None);
    }

    let deg2 = 2 * p;
    let mut worst = 0.0_f64;
    for j in p..end {
        let (Some(&ka), Some(&kb)) = (orig_u.get(j), orig_u.get(j + 1)) else {
            return Ok(None);
        };
        if !positive(kb - ka) {
            continue;
        }
        k.check_cancelled(OP)?;
        let Some(piece) = extract_span_bezier_ivl(orig, j, ka, kb) else {
            return Ok(None);
        };
        let mut xs = Vec::new();
        let mut ys = Vec::new();
        let mut rs = Vec::new();
        let mut h_min = f64::INFINITY;
        let mut h_max = f64::NEG_INFINITY;
        let mut w_min = f64::INFINITY;
        let mut max_d = 0.0_f64;
        for [bx, by, bz, wi] in piece {
            if !positive(wi.lo) {
                return Ok(None);
            }
            let nx = bx - wi * Ivl::from(o.x);
            let ny = by - wi * Ivl::from(o.y);
            let nz = bz - wi * Ivl::from(o.z);
            let xi = nx * Ivl::from(rx.x) + ny * Ivl::from(rx.y) + nz * Ivl::from(rx.z);
            let yi = nx * Ivl::from(ry.x) + ny * Ivl::from(ry.y) + nz * Ivl::from(ry.z);
            let hi = nx * Ivl::from(sz.x) + ny * Ivl::from(sz.y) + nz * Ivl::from(sz.z);
            let ri = Ivl::from(r0) * wi + Ivl::from(tan_a) * hi;
            let h_euclid = hi / wi;
            let dx = nx / wi;
            let dy = ny / wi;
            let dz = nz / wi;
            if !h_euclid.is_finite() || !dx.is_finite() || !dy.is_finite() || !dz.is_finite() {
                return Ok(None);
            }
            h_min = h_min.min(h_euclid.lo);
            h_max = h_max.max(h_euclid.hi);
            w_min = w_min.min(wi.lo);
            let d_bound = dx.mag() + dy.mag() + dz.mag();
            max_d = max_d.max(d_bound);
            xs.push(xi);
            ys.push(yi);
            rs.push(ri);
        }
        let r_min = (Ivl::from(r0) + Ivl::from(tan_a) * Ivl::from(h_min))
            .lo
            .min((Ivl::from(r0) + Ivl::from(tan_a) * Ivl::from(h_max)).lo);
        if !r_min.is_finite() || !positive(r_min) || !positive(w_min) {
            return Ok(None);
        }
        let mut f_coeffs = vec![Ivl::from(0.0); deg2 + 1];
        for (i, (&xi, (&yi, &ri))) in xs.iter().zip(ys.iter().zip(rs.iter())).enumerate() {
            let ci = binom(p, i);
            for (j_idx, (&xj, (&yj, &rj))) in xs.iter().zip(ys.iter().zip(rs.iter())).enumerate() {
                let k_idx = i + j_idx;
                let weight =
                    Ivl::from(ci) * Ivl::from(binom(p, j_idx)) / Ivl::from(binom(deg2, k_idx));
                let term = (xi * xj + yi * yj - ri * rj) * weight;
                if let Some(slot) = f_coeffs.get_mut(k_idx) {
                    *slot = *slot + term;
                }
            }
        }
        let m = f_coeffs.iter().fold(0.0_f64, |acc, c| acc.max(c.mag()));
        let q_bound = (Ivl::from(m) / (Ivl::from(w_min) * Ivl::from(w_min))).hi;
        let rad_gap = (Ivl::from(q_bound) / Ivl::from(r_min)).hi;
        let h_out = (Ivl::from(v_lo) - Ivl::from(h_min))
            .hi
            .max((Ivl::from(h_max) - Ivl::from(v_hi)).hi)
            .max(0.0);
        let h_term = (Ivl::from(1.0) + Ivl::from(tan_a.abs())) * Ivl::from(h_out);
        let frame_slack = Ivl::from(3.0) * Ivl::from(frame_err) * Ivl::from(max_d);
        let span_bound = (Ivl::from(rad_gap) + h_term + frame_slack).hi;
        if !span_bound.is_finite() {
            return Ok(None);
        }
        worst = worst.max(span_bound);
    }
    Ok(Some(worst))
}

/// Certifies that `s` over `range` lies within `GAP_SHARE * tol` of face `f`, first trying an
/// analytic cone/cylinder certificate when applicable, then `curve_face_gap_bound_within` over the
/// whole range, then partitioned at interior knots and (on closed surfaces) across any periodic
/// seam crossing. Returns `Some(bound)` when certified within the limit (the max across pieces),
/// or the failing bound / `None` otherwise.
fn face_gap_certified(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    s: &BSplineCurve,
    range: [f64; 2],
    tol: f64,
) -> Result<Option<f64>> {
    let limit = GAP_SHARE * tol;
    let floor = tol / 100.0;
    if let Some(g) = cone_face_gap_bound(k, b, f, s, range)? {
        if g <= limit {
            return Ok(Some(g));
        }
    }
    if let Some(g) = curve_face_gap_bound_within(k, b, f, s, range, floor, [limit, limit])? {
        if g <= limit {
            return Ok(Some(g));
        }
    }

    let mut splits = Vec::new();
    splits.push(range[0]);
    if let Ok(nurb) = s.nurb_ref() {
        for &t in nurb.knots() {
            if t > range[0] && t < range[1] && splits.last().is_none_or(|&prev| t > prev) {
                splits.push(t);
            }
        }
    }
    splits.push(range[1]);

    let face_rec = b.face(f)?;
    let closed_surface = match face_rec.surface.as_ref() {
        Some(surf) => {
            let dom = face_rec.uv_domain;
            let cu = surf
                .is_closed(k, &dom, SurfParamType::U, Some(tol), false)?
                .0;
            let cv = surf
                .is_closed(k, &dom, SurfParamType::V, Some(tol), false)?
                .0;
            if cu || cv {
                Some((surf.clone_for_evaluation()?, dom, cu, cv))
            } else {
                None
            }
        }
        None => None,
    };

    let mut worst = 0.0_f64;
    for pair in splits.windows(2) {
        let (Some(&a), Some(&b_)) = (pair.first(), pair.get(1)) else {
            return Ok(None);
        };
        if !positive(b_ - a) {
            continue;
        }
        k.check_cancelled(OP)?;
        let g = curve_face_gap_bound_within(k, b, f, s, [a, b_], floor, [limit, limit])?;
        if let Some(v) = g {
            if v <= limit {
                worst = worst.max(v);
                continue;
            }
        }
        if let Some((ref surf, ref dom, cu, cv)) = closed_surface {
            if let Some(t_seam) = find_periodic_seam(k, s, surf, dom, cu, cv, a, b_)? {
                let g1 =
                    curve_face_gap_bound_within(k, b, f, s, [a, t_seam], floor, [limit, limit])?;
                let g2 =
                    curve_face_gap_bound_within(k, b, f, s, [t_seam, b_], floor, [limit, limit])?;
                if let (Some(v1), Some(v2)) = (g1, g2) {
                    if v1 <= limit && v2 <= limit {
                        worst = worst.max(v1).max(v2);
                        continue;
                    }
                    return Ok(Some(v1.max(v2)));
                }
                return Ok(None);
            }
        }
        return Ok(g);
    }
    Ok(Some(worst))
}

/// The certified gap of curve `c` (over its natural interval) to each face edge `n` bounds,
/// each within [`GAP_SHARE`] of the edge's tolerance: `Err(face, bound)` for the first that is
/// not.
pub(super) fn face_gaps(
    k: &Kernel,
    b: &Brep,
    n: EdgeId,
    c: &Curve,
) -> Result<std::result::Result<Gaps, (FaceId, Option<f64>)>> {
    face_gaps_in_interval(k, b, n, c, c.natural_interval())
}

/// The certified gap of edge `n`'s current curve over `edge::interval(b, n)` to each face it
/// bounds.
pub(super) fn face_gaps_on_edge(
    k: &Kernel,
    b: &Brep,
    n: EdgeId,
) -> Result<std::result::Result<Gaps, (FaceId, Option<f64>)>> {
    face_gaps_in_interval(k, b, n, curve_of(b, n)?, edge::interval(b, n)?)
}

fn face_gaps_in_interval(
    k: &Kernel,
    b: &Brep,
    n: EdgeId,
    c: &Curve,
    range: Extent1d,
) -> Result<std::result::Result<Gaps, (FaceId, Option<f64>)>> {
    let tol = edge::tolerance(b, n)?;
    let mut gaps = Vec::new();
    for f in edge::faces(b, n, None)? {
        let gap = match b_spline_of(c) {
            Some(s) => face_gap_certified(k, b, f, s, [range.min(), range.max()], tol)?,
            None => None,
        };
        match gap {
            Some(g) if g <= GAP_SHARE * tol => gaps.push((f, g)),
            other => return Ok(Err((f, other))),
        }
    }
    Ok(Ok(gaps))
}

/// A curve's certified gap to each face its edge bounds.
type Gaps = Vec<(FaceId, f64)>;

/// An edge re-ended for a squeeze: the edge, its new curve and its certified face gaps.
type ReEnded = (EdgeId, Curve, Vec<(FaceId, f64)>);

/// Whether curve `c` at parameter `t` is certified within vertex `x`'s tolerance of its point:
/// `Err(bound)` when it is not (infinite when no bound was found).
pub(super) fn end_on_vertex(
    b: &Brep,
    x: Option<VertexId>,
    c: &Curve,
    t: f64,
) -> Result<std::result::Result<(), f64>> {
    let Some(x) = x else {
        return Err(invalid("an edge without its vertices"));
    };
    Ok(match bounds::point_at_curve(vertex::point(b, x)?, c, t) {
        Ok(d) if within(d, vertex::tolerance(b, x)?) => Ok(()),
        Ok(d) => Err(d),
        Err(_) => Err(f64::INFINITY),
    })
}

/// The new curve of each edge meeting `v` or `w` (but `e`), re-ended at `p` and certified
/// (module docs); `Err(Refusal)` for the first that is not.
fn certified_neighbours(
    k: &Kernel,
    b: &Brep,
    e: EdgeId,
    v: VertexId,
    w: VertexId,
    p: Point3,
) -> Result<std::result::Result<Vec<ReEnded>, Refusal>> {
    let vertex_tol = vertex::tolerance(b, v)?;
    let survivor_unmoved = vertex::point(b, v)? == p;
    let mut out: Vec<ReEnded> = Vec::new();
    let mut seen: Vec<EdgeId> = Vec::new();
    for n in vertex::edges(b, v, None)?
        .into_iter()
        .chain(vertex::edges(b, w, None)?)
    {
        if n == e || seen.contains(&n) {
            continue;
        }
        seen.push(n);
        let (s, t) = edge::start_end_vertices(b, n)?;
        let at = |x: Option<VertexId>| x == Some(v) || x == Some(w);
        if s == t {
            return Ok(Err(Refusal::NeighbourClosed(n)));
        }
        if at(s) && at(t) {
            return Ok(Err(Refusal::Parallel(n)));
        }
        if survivor_unmoved && s != Some(w) && t != Some(w) {
            continue;
        }
        let at_start = at(s);
        let Some(c) = re_ended(k, b, n, at_start, p)? else {
            return Ok(Err(Refusal::NeighbourKind(n)));
        };
        let range = c.natural_interval();
        let (end, far, far_vertex) = if at_start {
            (range.min(), range.max(), t)
        } else {
            (range.max(), range.min(), s)
        };
        let near = match bounds::point_at_curve(p, &c, end) {
            Ok(d) if d <= GAP_SHARE * vertex_tol => d,
            Ok(d) => return Ok(Err(Refusal::NeighbourEnd(n, d))),
            Err(_) => return Ok(Err(Refusal::NeighbourEnd(n, f64::INFINITY))),
        };
        // the trimmed form may snap its interval to a knot: its far end, unmoved, must still
        // meet its own vertex within that vertex's tolerance
        if let Err(d) = end_on_vertex(b, far_vertex, &c, far)? {
            return Ok(Err(Refusal::NeighbourEnd(n, d)));
        }
        match face_gaps(k, b, n, &c)? {
            Ok(gaps) => {
                // the new point is within `near` of the curve's end, so within `g + near` of
                // each face the curve is within `g` of (the sum rounded up, never below the
                // exact one)
                let off = |g: f64| next_up(g + near);
                if let Some(&(f, g)) = gaps
                    .iter()
                    .find(|(_, g)| !within(off(*g), GAP_SHARE * vertex_tol))
                {
                    return Ok(Err(Refusal::VertexOffFace(f, off(g))));
                }
                out.push((n, c, gaps));
            }
            Err((f, bound)) => return Ok(Err(Refusal::NeighbourOffFace(n, f, bound))),
        }
    }
    Ok(Ok(out))
}

/// The plane of `surface` over `domain` as an affine map: its point at the domain's lower
/// corner and its two parameter derivatives; `None` for a surface that is not a plane, or
/// whose points at the domain's corners are not that map's (to a relative 1e-12).
pub(super) fn plane_map(
    k: &Kernel,
    surface: &Surface,
    domain: &Extent2d,
) -> Result<Option<(Point3, Vec3, Vec3, Point2)>> {
    if !matches!(surface.kind(), SurfaceKind::Plane(_)) {
        return Ok(None);
    }
    let (u0, u1, v0, v1) = (
        domain.u_min(),
        domain.u_max(),
        domain.v_min(),
        domain.v_max(),
    );
    if !(u0 < u1 && v0 < v1) {
        return Ok(None);
    }
    let o = surface.evaluate_point(k, Point2::new(u0, v0))?;
    let a = surface.evaluate_point(k, Point2::new(u1, v0))?;
    let c = surface.evaluate_point(k, Point2::new(u0, v1))?;
    let d = surface.evaluate_point(k, Point2::new(u1, v1))?;
    let su = (a - o) * (1.0 / (u1 - u0));
    let sv = (c - o) * (1.0 / (v1 - v0));
    let fourth = o + su * (u1 - u0) + sv * (v1 - v0);
    let size = (a - o).length() + (c - o).length() + o.length();
    if !within((fourth - d).length(), 1e-12 * size) {
        return Ok(None);
    }
    Ok(Some((o, su, sv, Point2::new(u0, v0))))
}

/// The trim of curve `c` on a plane given as an affine map ([`plane_map`]): its control points
/// mapped into the plane's parameters, on its own knots and weights, so the trim's points are
/// the curve's points projected onto the plane.
pub(super) fn planar_trim(c: &Curve, map: &(Point3, Vec3, Vec3, Point2)) -> Result<Option<Curve>> {
    let Some(s) = b_spline_of(c) else {
        return Ok(None);
    };
    planar_trim_bspline(s, map)
}

/// The trim of curve `c` over `ivl` on a plane given as an affine map ([`plane_map`]): its
/// trimmed B-spline control points mapped into the plane's parameters, on its own knots and
/// weights, so the trim's points are the curve's points projected onto the plane.
pub(super) fn planar_trim_over(
    k: &Kernel,
    c: &Curve,
    ivl: Extent1d,
    map: &(Point3, Vec3, Vec3, Point2),
) -> Result<Option<Curve>> {
    let owned;
    let s = match c.kind() {
        CurveKind::BSpline(bs)
            if c.natural_interval().min() == ivl.min()
                && c.natural_interval().max() == ivl.max() =>
        {
            bs
        }
        _ => {
            let Some(trimmed) = edge::create_trimmed_nurbs_curve_in_interval(k, c, ivl)? else {
                return Ok(None);
            };
            let t_ivl = trimmed.natural_interval();
            if t_ivl.min() != ivl.min() || t_ivl.max() != ivl.max() {
                return Ok(None);
            }
            owned = trimmed;
            let Some(bs) = b_spline_of(&owned) else {
                return Ok(None);
            };
            bs
        }
    };
    planar_trim_bspline(s, map)
}

fn planar_trim_bspline(
    s: &BSplineCurve,
    map: &(Point3, Vec3, Vec3, Point2),
) -> Result<Option<Curve>> {
    let (o, su, sv, base) = *map;
    let nurb = s.nurb_ref()?;
    // the normal equations of [su sv] x = q - o
    let (a11, a12, a22) = (su.dot(su), su.dot(sv), sv.dot(sv));
    let det = a11 * a22 - a12 * a12;
    if !positive(det) {
        return Ok(None);
    }
    let mut cpts = Vec::new();
    for q in nurb.cpts() {
        let w = if q.w == NOW { 1.0 } else { q.w };
        if !positive(w) {
            return Ok(None);
        }
        let p = Point3::new(q.x / w, q.y / w, q.z / w);
        let r = p - o;
        let (b1, b2) = (su.dot(r), sv.dot(r));
        let u = base.x + (a22 * b1 - a12 * b2) / det;
        let v = base.y + (a11 * b2 - a12 * b1) / det;
        cpts.push(CPoint {
            x: if q.w == NOW { u } else { u * w },
            y: if q.w == NOW { v } else { v * w },
            z: NOZ,
            w: q.w,
        });
    }
    let trim = Nurbs::new(cpts, nurb.degree(), nurb.knots().to_vec())?;
    Ok(Some(Curve::from(BSplineCurve::from_nurb(trim, 2, false))))
}

/// RAII guard restoring `Kernel::caches.refit_raising_trims` on drop.
struct RefitGuard<'a>(&'a Kernel, bool);

impl Drop for RefitGuard<'_> {
    fn drop(&mut self) {
        self.0.caches.refit_raising_trims.set(self.1);
    }
}

/// Expands a planar face's `uv_domain` and its plane's analytical domain when a rebuilt UV
/// trim's control points lie slightly outside the face's current domain (without altering the
/// plane's origin, axes, or UV scale).
pub(super) fn grow_plane_domain_for_trim(b: &mut Brep, f: FaceId, trim: &Curve) -> Result<()> {
    if !matches!(
        b.face(f)?.surface.as_ref().map(Surface::kind),
        Some(SurfaceKind::Plane(_))
    ) {
        return Ok(());
    }
    let Some(s) = b_spline_of(trim) else {
        return Ok(());
    };
    let nurb = s.nurb_ref()?;
    let mut trim_box = Extent2d::new();
    for q in nurb.cpts() {
        let w = if q.w == NOW { 1.0 } else { q.w };
        if !positive(w) {
            return Ok(());
        }
        trim_box.add_point(Point2::new(q.x / w, q.y / w));
    }
    if trim_box.is_init() || trim_box.has_negative_area() {
        return Ok(());
    }
    let cur = b.face(f)?.uv_domain;
    if trim_box.is_contained_by(&cur, 0.0) {
        return Ok(());
    }
    let grown = cur.union(&trim_box);
    face2::set_uv_domain(b, f, &grown)?;
    if let Some(surface) = b.face_mut(f)?.surface.as_mut() {
        if let SurfaceKind::Plane(plane) = surface.kind_mut() {
            let basis = plane.natural_uv_domain();
            if !grown.is_contained_by(&basis, 0.0) {
                plane.update_analytical_domain(&grown.union(&basis));
            }
        }
    }
    Ok(())
}

/// Makes the trims of edge `e`'s uses again from its curve, after its old ones are deleted:
/// on a plane exactly ([`planar_trim`]), attached with its certified gap to the plane; on any
/// other surface by SMLib's trim maker with tighter refitting enabled when a coarse drop would
/// raise the edge's tolerance. A use on no face (a wire's) has no trim.
pub(super) fn remake_trims(
    k: &Kernel,
    b: &mut Brep,
    e: EdgeId,
    gaps: &[(FaceId, f64)],
) -> Result<()> {
    for eu in edge::edgeuses(b, e, None, None)? {
        eu1::delete_uv_trim_curve(b, eu)?;
    }
    let _refit = RefitGuard(k, k.caches.refit_raising_trims.replace(true));
    for eu in edge::edgeuses(b, e, None, None)? {
        if eu1::uv_trim_curve(b, eu)?.0.is_some() {
            continue;
        }
        let Some(f) = eu1::face(b, eu)? else {
            continue;
        };
        let rec = b.face(f)?;
        let exact = match rec.surface.as_ref() {
            Some(surface) => match plane_map(k, surface, &rec.uv_domain)? {
                Some(map) => planar_trim_over(k, curve_of(b, e)?, edge::interval(b, e)?, &map)?
                    .map(|t| (f, t)),
                None => None,
            },
            None => None,
        };
        if let Some((f, trim)) = exact {
            let gap = gaps
                .iter()
                .find(|(g, _)| *g == f)
                .map(|(_, d)| *d)
                .ok_or_else(|| invalid("a trim on a face whose gap was not certified"))?;
            grow_plane_domain_for_trim(b, f, &trim)?;
            eu1::set_uv_trim_curve(
                b,
                eu,
                eu1::UvTrimCurveArg::New(Box::new(trim)),
                gap,
                true,
                None,
            )?;
        } else {
            eu3::get_or_create_uv_trim_curve(k, b, eu, false, false, true)?.status?;
            if let Some(trim) = eu1::uv_trim_curve(b, eu)?.0.cloned() {
                grow_plane_domain_for_trim(b, f, &trim)?;
            }
        }
    }
    Ok(())
}

/// Runs `remake_trims`, turning non-fatal trim-creation failures into `Refusal::TrimFailed`.
pub(super) fn try_remake_trims(
    k: &Kernel,
    b: &mut Brep,
    e: EdgeId,
    gaps: &[(FaceId, f64)],
    cut: bool,
) -> Result<std::result::Result<(), Refusal>> {
    match remake_trims(k, b, e, gaps) {
        Ok(()) => Ok(Ok(())),
        Err(err) if is_fatal_error(&err) => Err(err),
        Err(_) => Ok(Err(Refusal::TrimFailed { cut })),
    }
}

/// Errors that must propagate rather than trigger a per-edit rollback.
pub(super) fn is_fatal_error(err: &SolidError) -> bool {
    err.is_unported_or_cancelled() || matches!(err, SolidError::PortInvariant { .. })
}

/// Whether `f` is bounded by a single 3-edge loop that includes `e`: squeezing `e` turns `f`
/// into a two-edge face for [`collapse_coincident_two_edge_faces`] to collapse, so its expected
/// zero-area / coincident-edge state is deferred until that collapse runs.
fn becomes_two_edge_face(b: &Brep, e: EdgeId, f: FaceId) -> Result<bool> {
    let loops = face2::loops(b, f, false, None)?;
    let [l] = loops[..] else {
        return Ok(false);
    };
    let Some(lu) = b.loop_(l)?.loopuse else {
        return Ok(false);
    };
    let uses = lu1::edgeuses(b, lu, None, None)?;
    if uses.len() != 3 {
        return Ok(false);
    }
    for eu in uses {
        if eu1::edge(b, eu)? == Some(e) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Deduplicated faces touching any of `edges` or `extra_vertices`.
pub(super) fn affected_faces(
    b: &Brep,
    edges: &[EdgeId],
    extra_vertices: &[VertexId],
) -> Result<Vec<FaceId>> {
    let mut faces = BTreeSet::new();
    for &e in edges {
        for f in edge::faces(b, e, None)? {
            faces.insert(f);
        }
    }
    for &v in extra_vertices {
        for vu in vertex::vertexuses(b, v)? {
            if let Some(fu) = vertexuse::faceuse(b, vu)? {
                if let Some(f) = b.faceuse(fu)?.face {
                    faces.insert(f);
                }
            }
        }
    }
    Ok(faces.into_iter().collect())
}

pub(super) fn face_incident_edges(b: &Brep, faces: &[FaceId]) -> Result<Vec<EdgeId>> {
    let mut edges = BTreeSet::new();
    for &f in faces {
        if b.face(f).is_err() {
            continue;
        }
        for l in face2::loops(b, f, false, None)? {
            if let Some(lu) = b.loop_(l)?.loopuse {
                for eu in lu1::edgeuses(b, lu, None, None)? {
                    if let Some(e) = eu1::edge(b, eu)? {
                        edges.insert(e);
                    }
                }
            }
        }
    }
    Ok(edges.into_iter().collect())
}

pub(super) fn reset_vertex_gap_caches(b: &mut Brep, v: VertexId) -> Result<()> {
    for vu in vertex::vertexuses(b, v)? {
        let rec = b.vertexuse_mut(vu)?;
        rec.vertex_face_gap.reset();
        rec.vertex_edge_gap.reset();
    }
    Ok(())
}

struct ToleranceSnapshot {
    edges: Vec<(EdgeId, f64)>,
    vertices: Vec<(VertexId, f64)>,
}

fn snapshot_tolerances(
    b: &Brep,
    edges: &[EdgeId],
    extra_vertices: &[VertexId],
) -> Result<ToleranceSnapshot> {
    let mut e_tols = Vec::new();
    let mut v_ids: BTreeSet<VertexId> = extra_vertices.iter().copied().collect();
    for &e in edges {
        e_tols.push((e, edge::tolerance(b, e)?));
        for v in edge::vertices(b, e, None)?.into_iter().flatten() {
            v_ids.insert(v);
        }
    }
    let mut v_tols = Vec::new();
    for v in v_ids {
        v_tols.push((v, vertex::tolerance(b, v)?));
    }
    Ok(ToleranceSnapshot {
        edges: e_tols,
        vertices: v_tols,
    })
}

fn tolerances_grew(b: &Brep, snap: &ToleranceSnapshot) -> bool {
    for &(e, before) in &snap.edges {
        if let Ok(after) = edge::tolerance(b, e) {
            if after > before || after.is_nan() {
                return true;
            }
        }
    }
    for &(v, before) in &snap.vertices {
        if let Ok(after) = vertex::tolerance(b, v) {
            if after > before || after.is_nan() {
                return true;
            }
        }
    }
    false
}

pub(super) struct LocalCheck {
    brep: BrepCheck,
    trim_domain_failures: [usize; 3],
    domain_bounds_failures: usize,
}

impl LocalCheck {
    pub(super) fn regressed_from(&self, before: &Self) -> bool {
        !self.brep.failures_beyond(&before.brep).is_empty()
            || self
                .trim_domain_failures
                .iter()
                .zip(before.trim_domain_failures)
                .any(|(after, before)| *after > before)
            || self.domain_bounds_failures > before.domain_bounds_failures
    }
}

pub(super) fn local_check(
    k: &mut Kernel,
    b: &mut Brep,
    faces: &[FaceId],
    edges: &[EdgeId],
) -> Result<Option<LocalCheck>> {
    local_check_indexed(k, b, faces, edges, &LocalIndex::default())
}

fn local_check_indexed(
    k: &mut Kernel,
    b: &mut Brep,
    faces: &[FaceId],
    edges: &[EdgeId],
    index: &LocalIndex,
) -> Result<Option<LocalCheck>> {
    if b.naming() == NamingScheme::Unknown {
        return Ok(None);
    }
    let live_faces: Vec<FaceId> = faces
        .iter()
        .copied()
        .filter(|&f| b.face(f).is_ok())
        .collect();
    let mut edge_set: BTreeSet<EdgeId> = edges
        .iter()
        .copied()
        .filter(|&e| b.edge(e).is_ok())
        .collect();
    let mut edgeuses = BTreeSet::<EdgeuseId>::new();
    for &f in &live_faces {
        for l in face2::loops(b, f, false, None)? {
            if let Some(lu) = b.loop_(l)?.loopuse {
                for eu in lu1::edgeuses(b, lu, None, None)? {
                    edgeuses.insert(eu);
                    if let Some(e) = eu1::edge(b, eu)? {
                        edge_set.insert(e);
                    }
                }
            }
        }
    }
    let live_edges: Vec<EdgeId> = edge_set.into_iter().collect();
    for &e in &live_edges {
        for &eu in &b.edge(e)?.edgeuses {
            edgeuses.insert(eu);
        }
    }
    let brep = check_local_indexed(k, b, CheckLevel::Level2, &live_faces, &live_edges, index)?;
    let mut domain_bounds_failures = 0usize;
    for &f in &live_faces {
        let face = b.face(f)?;
        if let Some(surface) = face.surface.as_ref() {
            let natural = surface.natural_uv_domain_with_nurb(k)?;
            if !face.uv_domain.is_contained_by(&natural, EFF_ZERO) {
                domain_bounds_failures += 1;
            }
        }
    }
    let mut trim_domain_failures = [0usize; 3];
    for eu in edgeuses {
        if let Some(trim) = eu1::uv_trim_curve(b, eu)?.0 {
            let (Some(f), Some(e)) = (eu1::face(b, eu)?, eu1::edge(b, eu)?) else {
                continue;
            };
            let domain = b.face(f)?.uv_domain;
            let ivl = b.edge(e)?.interval;
            let mut point = Vec3::UNDEF;
            for (slot, t) in [
                (0, ivl.min()),
                (1, ivl.max()),
                (2, (ivl.min() + ivl.max()) / 2.0),
            ] {
                match trim.evaluate_point(k, t) {
                    Ok(p) => point = p,
                    Err(err) if is_fatal_error(&err) => return Err(err),
                    Err(_) => {}
                }
                if !domain.contains_point(Point2::new(point.x, point.y), 0.0001) {
                    if let Some(count) = trim_domain_failures.get_mut(slot) {
                        *count += 1;
                    }
                }
            }
        }
    }
    Ok(Some(LocalCheck {
        brep,
        trim_domain_failures,
        domain_bounds_failures,
    }))
}

pub(super) fn rebind_affected_edges(
    b: &mut Brep,
    env: &NotifyEnv<'_>,
    edges: &[EdgeId],
) -> Result<()> {
    let naming = b.naming();
    if !matches!(naming, NamingScheme::Notify | NamingScheme::Arena) {
        return Ok(());
    }
    for &e in edges {
        if b.edge(e).is_err() {
            continue;
        }
        let ent = EntityRef::Edge(e);
        let expected = crate::topology::scheme_owner_identity(naming, ent);
        if let Some(curve) = b.edge_mut(e)?.curve.as_mut() {
            if curve.owner() == Some((env.key_of)(ent)) {
                let _ = curve.set_owner(Some(expected), None);
                b.set_geometry_owner_key(ent, Some(expected));
            }
        }
    }
    Ok(())
}

/// Run a topology-preserving tolerance or trim edit, recording writes by both checks too.
/// Returns `Ok(true)` if kept, `Ok(false)` if rolled back.
pub(super) fn try_non_regressing_local(
    k: &mut Kernel,
    b: &mut Brep,
    index: &LocalIndex,
    faces: &[FaceId],
    edges: &[EdgeId],
    edit: impl FnOnce(&mut Brep) -> Result<()>,
) -> Result<bool> {
    b.with_heal_rollback(|b| {
        let before = local_check_indexed(k, b, faces, edges, index)?;
        match edit(b) {
            Ok(()) => {}
            Err(e) if is_fatal_error(&e) => return Err(e),
            Err(_) => return Ok(false),
        }
        let after = match local_check_indexed(k, b, faces, edges, index) {
            Ok(c) => c,
            Err(e) if is_fatal_error(&e) => return Err(e),
            Err(_) => return Ok(false),
        };
        let regressed = match (before.as_ref(), after.as_ref()) {
            (Some(before), Some(after)) => after.regressed_from(before),
            _ => false,
        };
        Ok(!regressed)
    })
}

#[derive(Clone, Copy)]
pub(super) struct EditCheckScope<'a> {
    pub(super) watched_edges: &'a [EdgeId],
    pub(super) extra_vertices: &'a [VertexId],
    pub(super) check_faces: &'a [FaceId],
    pub(super) check_edges: &'a [EdgeId],
    pub(super) cut: bool,
}

/// Runs `edit` inside a `Brep::with_rollback` transaction, also rolling back `env`'s records and
/// attributes on refusal or soft error, and rejecting any edit that grows a watched tolerance or
/// introduces a new local SMLib check failure on the surviving affected faces and edges.
pub(super) fn try_certified_edit<T>(
    k: &mut Kernel,
    b: &mut Brep,
    env: &mut NotifyEnv<'_>,
    scope: EditCheckScope<'_>,
    edit: impl FnOnce(
        &mut Kernel,
        &mut Brep,
        &mut NotifyEnv<'_>,
    ) -> Result<std::result::Result<T, Refusal>>,
) -> Result<std::result::Result<T, Refusal>> {
    let tols = snapshot_tolerances(b, scope.watched_edges, scope.extra_vertices)?;
    let saved_records = env.records.clone();
    let saved_attributes = env.attributes.clone();
    let out = b.with_rollback(
        |b| {
            let before = local_check(k, b, scope.check_faces, scope.check_edges)?;
            let res = match edit(k, b, env)? {
                Ok(v) => v,
                Err(why) => return Ok(Err(why)),
            };
            let mut rebind_edges = scope.check_edges.to_vec();
            rebind_edges.extend(face_incident_edges(b, scope.check_faces)?);
            rebind_affected_edges(b, env, &rebind_edges)?;
            if tolerances_grew(b, &tols) {
                return Ok(Err(Refusal::TrimWouldGrow { cut: scope.cut }));
            }
            let after = match local_check(k, b, scope.check_faces, scope.check_edges) {
                Ok(c) => c,
                Err(e) if is_fatal_error(&e) => return Err(e),
                Err(_) => return Ok(Err(Refusal::CheckRegressed { cut: scope.cut })),
            };
            let regressed = match (before.as_ref(), after.as_ref()) {
                (Some(before), Some(after)) => after.regressed_from(before),
                _ => false,
            };
            if regressed {
                return Ok(Err(Refusal::CheckRegressed { cut: scope.cut }));
            }
            Ok(Ok(res))
        },
        |r| matches!(r, Ok(Ok(_))),
    );
    if !matches!(out, Ok(Ok(_))) {
        *env.records = saved_records;
        *env.attributes = saved_attributes;
    }
    out
}

/// Squeezes edge `e` into `target` (by default the midpoint of its two vertices) when every
/// point of it is certified within the edge's tolerance of that point ([`short_edge_bound`]):
/// the vertex with the larger tolerance stays and moves there, the other goes, and every edge
/// that met either is re-ended exactly at the point and certified on its faces (module docs).
/// `Ok(Err(Refusal))`, with nothing changed, when a proof is missing. Run inside an edit
/// ([`crate::topology::brep::p3::edit_brep`]).
///
/// # Errors
///
/// Those of the bounds' reads, of [`crate::topology::brep::p3::squeeze_edge`], of the curve
/// replacement and of the trims' remaking.
pub fn collapse_short_edge(
    k: &mut Kernel,
    b: &mut Brep,
    env: &mut NotifyEnv<'_>,
    e: EdgeId,
    target: Option<Point3>,
) -> Result<std::result::Result<Squeezed, Refusal>> {
    collapse_short_edge_with_defer(k, b, env, e, target, false)
}

/// [`collapse_short_edge`] into `survivor`, one of edge `e`'s two vertices, where it is: the
/// other vertex goes, and only its edges are re-ended and certified; those at `survivor` keep
/// their curves. `Ok(Err(Refusal))`, with nothing changed, when a proof is missing. The
/// observers of `env`'s context hear of the squeeze only once it is kept: a destruction sent
/// before a refusal would name the vertex and edge the rollback restores.
///
/// # Errors
///
/// As [`collapse_short_edge`]; `InvalidInput` for a `survivor` the edge does not end at.
pub fn collapse_short_edge_onto(
    k: &mut Kernel,
    b: &mut Brep,
    env: &mut NotifyEnv<'_>,
    e: EdgeId,
    survivor: VertexId,
) -> Result<std::result::Result<Squeezed, Refusal>> {
    let Some((v, w)) = ends(b, e)? else {
        return Ok(Err(Refusal::Closed));
    };
    let removed = if survivor == v {
        w
    } else if survivor == w {
        v
    } else {
        return Err(invalid("a vertex the edge does not end at"));
    };
    let p = vertex::point(b, survivor)?;
    let held = env.context.as_deref_mut().map(Context::open_candidate);
    // a squeeze that unwinds is refused too
    let out = catch_unwind(AssertUnwindSafe(|| {
        collapse_short_edge_into(k, b, &mut *env, e, survivor, removed, p, false)
    }));
    if let (Some(held), Some(context)) = (held, env.context.as_deref_mut()) {
        context.close_candidate(held, matches!(out, Ok(Ok(Ok(_)))));
    }
    out.unwrap_or_else(|panic| resume_unwind(panic))
}

pub(crate) fn collapse_short_edge_with_defer(
    k: &mut Kernel,
    b: &mut Brep,
    env: &mut NotifyEnv<'_>,
    e: EdgeId,
    target: Option<Point3>,
    defer_two_edge_faces: bool,
) -> Result<std::result::Result<Squeezed, Refusal>> {
    let Some((v, w)) = ends(b, e)? else {
        return Ok(Err(Refusal::Closed));
    };
    let (pv, pw) = (vertex::point(b, v)?, vertex::point(b, w)?);
    let p = target.unwrap_or_else(|| midpoint(pv, pw));
    collapse_short_edge_into(k, b, env, e, v, w, p, defer_two_edge_faces)
}

fn collapse_short_edge_into(
    k: &mut Kernel,
    b: &mut Brep,
    env: &mut NotifyEnv<'_>,
    e: EdgeId,
    survivor: VertexId,
    removed: VertexId,
    p: Point3,
    defer_two_edge_faces: bool,
) -> Result<std::result::Result<Squeezed, Refusal>> {
    let bound = match short_edge_bound(b, e, Some(p))? {
        Ok(found) => found,
        Err(why) => return Ok(Err(why)),
    };
    if !within(bound, edge::tolerance(b, e)?) {
        return Ok(Err(Refusal::TooLong(bound)));
    }
    let ps = vertex::point(b, survivor)?;
    let survivor_unmoved = ps == p;
    let neighbours = match certified_neighbours(k, b, e, survivor, removed, p)? {
        Ok(n) => n,
        Err(why) => return Ok(Err(why)),
    };
    let surviving_edges: Vec<EdgeId> = neighbours.iter().map(|(n, ..)| *n).collect();
    let mut watched_edges = Vec::new();
    watched_edges.push(e);
    watched_edges.extend_from_slice(&surviving_edges);
    let mut check_faces = affected_faces(b, &watched_edges, &[survivor, removed])?;
    if defer_two_edge_faces {
        let mut deferred = Vec::new();
        for &f in &check_faces {
            if becomes_two_edge_face(b, e, f)? {
                deferred.push(f);
            }
        }
        if !deferred.is_empty() {
            check_faces.retain(|f| !deferred.contains(f));
        }
    }
    let moved = bounds::points(ps, p)?;
    try_certified_edit(
        k,
        b,
        env,
        EditCheckScope {
            watched_edges: &watched_edges,
            extra_vertices: &[survivor, removed],
            check_faces: &check_faces,
            check_edges: &surviving_edges,
            cut: false,
        },
        |k, b, env| {
            crate::topology::brep::p3::squeeze_edge(k, b, env, e, survivor)?;
            if !survivor_unmoved {
                let vref = (env.key_of)(EntityRef::Vertex(survivor));
                let uref = |vu: VertexuseId| (env.key_of)(EntityRef::Vertexuse(vu));
                vertex::set_point(
                    b,
                    survivor,
                    p,
                    &mut *env.records,
                    &mut *env.attributes,
                    env.context.as_deref_mut(),
                    vref,
                    &uref,
                )?;
            }
            reset_vertex_gap_caches(b, survivor)?;
            let mut re_ended = Vec::new();
            for (n, c, gaps) in neighbours {
                edge::replace_3d_curve(b, n, Some(c), env)?;
                if let Err(why) = try_remake_trims(k, b, n, &gaps, false)? {
                    return Ok(Err(why));
                }
                re_ended.push((n, gaps.iter().map(|(_, g)| *g).fold(0.0, f64::max)));
            }
            Ok(Ok(Squeezed {
                edge: e,
                survivor,
                removed,
                bound,
                moved,
                re_ended,
            }))
        },
    )
}

/// [`collapse_short_edge`] on every edge of `b` whose curve is shorter than its tolerance by
/// its vertices' distance or less, pass after pass (a squeeze changes its neighbours) until a
/// pass squeezes nothing: what was squeezed and what was refused (each edge once, the last
/// refusal). Run inside an edit.
///
/// # Errors
///
/// As [`collapse_short_edge`]; `InvalidInput` past [`MAX_EDGES`] edges.
pub fn collapse_short_edges(
    k: &mut Kernel,
    b: &mut Brep,
    env: &mut NotifyEnv<'_>,
    targets: &[(VertexId, Point3)],
    healed: &mut Healed,
) -> Result<bool> {
    let edges = p1::edges(b, None)?;
    if edges.len() > MAX_EDGES {
        return Err(invalid("more edges than a heal pass takes"));
    }
    let mut any = false;
    // After the first pass, only edges at a vertex the previous pass moved or re-ended an edge
    // at are tried again: a refusal reads only the edges at its own two vertices, so any other
    // would be refused the same way.
    let mut dirty: Option<BTreeSet<VertexId>> = None;
    // each pass that continues removes an edge
    for _ in 0..=edges.len() {
        let mut squeezed = false;
        let mut touched: BTreeSet<VertexId> = BTreeSet::new();
        for e in p1::edges(b, None)? {
            k.check_cancelled(OP)?;
            if b.edge(e).is_err() {
                continue;
            }
            // only edges whose vertices are within its tolerance: the candidates
            let Some((v, w)) = ends(b, e)? else {
                continue;
            };
            if dirty
                .as_ref()
                .is_some_and(|d| !d.contains(&v) && !d.contains(&w))
            {
                continue;
            }
            let d = bounds::points(vertex::point(b, v)?, vertex::point(b, w)?)?;
            if !within(d, edge::tolerance(b, e)?) {
                continue;
            }
            let target = targets
                .iter()
                .find(|(x, _)| *x == v || *x == w)
                .map(|(_, p)| *p);
            match collapse_short_edge_with_defer(k, b, env, e, target, true)? {
                Ok(s) => {
                    // the edge is gone: none of its refusals stands
                    healed.refused_edges.retain(|(x, _)| *x != e);
                    touched.insert(s.survivor);
                    for (n, _) in &s.re_ended {
                        if let (Some(a), Some(c)) = edge::start_end_vertices(b, *n)? {
                            touched.insert(a);
                            touched.insert(c);
                        }
                    }
                    healed.squeezed.push(s);
                    squeezed = true;
                }
                Err(why) => {
                    // a refusal of this squeeze replaces the edge's last; one of a cut stays
                    healed
                        .refused_edges
                        .retain(|(x, why)| *x != e || why.is_cut());
                    healed.refused_edges.push((e, why));
                }
            }
        }
        if !squeezed {
            break;
        }
        any = true;
        dirty = Some(touched);
    }
    // edges since squeezed are not refused
    let live = p1::edges(b, None)?;
    healed.refused_edges.retain(|(e, _)| live.contains(e));
    Ok(any)
}

/// The two edges of a face bounded by one loop of two uses of two different edges between the
/// same two vertices: the edge [`crate::topology::brep::p3::collapse_zero_area_two_edge_faces`]
/// keeps (the loop's first use's), the other, and the other's other face.
fn two_edge_face(b: &Brep, f: FaceId) -> Result<Option<TwoEdgeFace>> {
    let loops = face2::loops(b, f, false, None)?;
    let [l] = loops[..] else {
        return Ok(None);
    };
    let Some(lu) = b.loop_(l)?.loopuse else {
        return Ok(None);
    };
    let uses = lu1::edgeuses(b, lu, None, None)?;
    let [use1, use2] = uses[..] else {
        return Ok(None);
    };
    let (Some(keep), Some(gone)) = (eu1::edge(b, use1)?, eu1::edge(b, use2)?) else {
        return Ok(None);
    };
    if keep == gone {
        return Ok(None);
    }
    let ends_keep = edge::start_end_vertices(b, keep)?;
    let ends_gone = edge::start_end_vertices(b, gone)?;
    if ends_keep.0 == ends_keep.1 {
        return Ok(None);
    }
    let reversed = if ends_keep == ends_gone {
        false
    } else if ends_keep == (ends_gone.1, ends_gone.0) {
        true
    } else {
        return Ok(None);
    };
    let other = edge::faces(b, gone, None)?.into_iter().find(|&g| g != f);
    Ok(Some(TwoEdgeFace {
        keep,
        gone,
        other,
        reversed,
    }))
}

/// A face bounded by two edges between the same two vertices ([`two_edge_face`]).
struct TwoEdgeFace {
    /// The edge the collapse keeps: the loop's first use's.
    keep: EdgeId,
    /// The edge it removes.
    gone: EdgeId,
    /// The other face `gone` bounds.
    other: Option<FaceId>,
    /// `gone` runs the other way from `keep`: it is reversed before the collapse, which takes
    /// two edges that run the same way.
    reversed: bool,
}

/// Collapses each face of `b` bounded by two coincident edges between the same two vertices
/// (as [`crate::topology::brep::p3::collapse_zero_area_two_edge_faces_among`] does), once the
/// coincidence is certified (module docs); faces it cannot prove are left and reported. Run
/// inside an edit.
///
/// # Errors
///
/// Those of the bounds' reads and of the collapse.
pub fn collapse_coincident_two_edge_faces(
    k: &mut Kernel,
    b: &mut Brep,
    env: &mut NotifyEnv<'_>,
    healed: &mut Healed,
) -> Result<bool> {
    let mut any = false;
    let faces = p1::faces(b, None)?;
    // Two-edge faces are bounded beside each other when there are enough of them. Each face's
    // answer is the serial loop's: the reads' errors (an edge without a curve, a dangling id)
    // are the collapse's, met when the serial loop reaches the face, and the bound is the
    // whole range's upper bound (`bounds::curves`). Once a collapse changes the B-rep, the faces
    // after it are bounded again on the changed one.
    let mut cand_map: BTreeMap<FaceId, Result<Option<f64>>> = BTreeMap::new();
    let mut cands: Vec<(FaceId, EdgeId, EdgeId, bool)> = Vec::new();
    for &f in &faces {
        k.check_cancelled(OP)?;
        if b.face(f).is_err() {
            continue;
        }
        // a face this pass cannot read is left to the serial loop, which reports it there
        let Ok(Some(TwoEdgeFace {
            keep,
            gone,
            reversed,
            ..
        })) = two_edge_face(b, f)
        else {
            continue;
        };
        let (Ok(tol), Ok(gone_tol)) = (edge::tolerance(b, keep), edge::tolerance(b, gone)) else {
            continue;
        };
        if !within(gone_tol, tol) {
            continue;
        }
        cands.push((f, keep, gone, reversed));
    }
    // The upper bound of how far apart the face's two edges are, `None` where it is not
    // enclosed.
    let eval_pair =
        |b_ref: &Brep, keep: EdgeId, gone: EdgeId, reversed: bool| -> Result<Option<f64>> {
            let (ik, ig) = (edge::interval(b_ref, keep)?, edge::interval(b_ref, gone)?);
            let ck = curve_of(b_ref, keep)?;
            let cg = curve_of(b_ref, gone)?;
            let rg = if reversed {
                [ig.max(), ig.min()]
            } else {
                [ig.min(), ig.max()]
            };
            Ok(bounds::curves(ck, [ik.min(), ik.max()], cg, rg).ok())
        };
    if cands.len() >= 4 && !crate::beside::declines(k) {
        let b_ref: &Brep = b;
        if let Some(made) = crate::beside::work_beside(k, cands.len(), |wk, idx| {
            let &(f, keep, gone, reversed) = cands.get(idx)?;
            let bounded = wk
                .check_cancelled(OP)
                .and_then(|()| eval_pair(b_ref, keep, gone, reversed));
            Some((f, bounded))
        }) {
            for (item, counted) in made {
                k.work_counters.add_counted(&counted);
                if let Some((f, res)) = item {
                    cand_map.insert(f, res);
                }
            }
        }
    }
    for f in faces {
        k.check_cancelled(OP)?;
        if b.face(f).is_err() {
            continue;
        }
        let Some(TwoEdgeFace {
            keep,
            gone,
            other,
            reversed,
        }) = two_edge_face(b, f)?
        else {
            continue;
        };
        let tol = edge::tolerance(b, keep)?;
        // a NaN tolerance on either edge refuses too
        if !within(edge::tolerance(b, gone)?, tol) {
            healed.refused_faces.push((f, Refusal::WouldGrow));
            continue;
        }
        let (ik, _ig) = (edge::interval(b, keep)?, edge::interval(b, gone)?);
        let d = match cand_map.remove(&f) {
            Some(bounded) if !any => bounded?,
            _ => eval_pair(b, keep, gone, reversed)?,
        };
        let d = match d {
            Some(d) if d <= tol => d,
            Some(d) => {
                healed.refused_faces.push((f, Refusal::NotCoincident(d)));
                continue;
            }
            None => {
                healed
                    .refused_faces
                    .push((f, Refusal::NotCoincident(f64::INFINITY)));
                continue;
            }
        };
        // the kept edge's curve on its own faces and on the face across the other edge
        let c = curve_of(b, keep)?;
        let mut gaps = Vec::new();
        let mut off = None;
        for g in edge::faces(b, keep, None)?.into_iter().chain(other) {
            if g == f {
                continue;
            }
            let gap = match b_spline_of(c) {
                Some(s) => curve_face_gap_bound(k, b, g, s, [ik.min(), ik.max()], tol / 100.0)?,
                None => None,
            };
            match gap {
                Some(x) if x <= GAP_SHARE * tol => gaps.push((g, x)),
                other => {
                    off = Some((g, other));
                    break;
                }
            }
        }
        if let Some((g, gap)) = off {
            healed.refused_faces.push((f, Refusal::KeptOffFace(g, gap)));
            continue;
        }
        // a reversed other edge gets exact trims again before the collapse: its gaps
        let gone_gaps = if reversed {
            match face_gaps_on_edge(k, b, gone)? {
                Ok(g) => Some((gone, g)),
                Err((g, gap)) => {
                    healed.refused_faces.push((f, Refusal::KeptOffFace(g, gap)));
                    continue;
                }
            }
        } else {
            None
        };
        let is_plane = b
            .face(f)?
            .surface
            .as_ref()
            .is_some_and(|s| matches!(s.kind(), SurfaceKind::Plane(_)));
        let mut surviving_faces: Vec<FaceId> = gaps.iter().map(|(g, _)| *g).collect();
        surviving_faces.sort_unstable();
        surviving_faces.dedup();
        match try_certified_edit(
            k,
            b,
            env,
            EditCheckScope {
                watched_edges: &[keep, gone],
                extra_vertices: &[],
                check_faces: &surviving_faces,
                check_edges: &[keep],
                cut: false,
            },
            |k, b, env| {
                // a reversed edge runs the same way as the one kept, exactly (its curve's parameter
                // reversed), its trims made again (the collapse's zero-area test reads them)
                if let Some((gone, gone_gaps)) = &gone_gaps {
                    edge::reverse_orientation(k, b, *gone)?;
                    if let Err(why) = try_remake_trims(k, b, *gone, gone_gaps, false)? {
                        return Ok(Err(why));
                    }
                }
                if is_plane {
                    crate::topology::brep::p3::collapse_certified_two_edge_faces_among(
                        k,
                        b,
                        env,
                        &[f],
                    )?;
                } else {
                    crate::topology::brep::p3::collapse_zero_area_two_edge_faces_among(
                        k,
                        b,
                        env,
                        &[f],
                    )?;
                }
                if b.face(f).is_ok() {
                    return Ok(Err(Refusal::NotZeroArea));
                }
                // the uses the kept edge took over carried the other edge's trims: all made
                // again from the kept edge's curve
                if let Err(why) = try_remake_trims(k, b, keep, &gaps, false)? {
                    return Ok(Err(why));
                }
                Ok(Ok(()))
            },
        )? {
            Ok(()) => {
                healed.collapsed.push((f, d));
                any = true;
            }
            Err(why) => {
                healed.refused_faces.push((f, why));
            }
        }
    }
    Ok(any)
}

/// How close the control points of a piece are for the check to call them one point
/// (`SmBSplineCurve` test 15's pole tolerance).
const PIECE_POLE_TOL: f64 = ZONE_TOL_3D / 10.0;

/// The multiplicity of the knot at `index` in `u`, and the index of its last copy: the
/// number of knots equal to it, and the index of the first of them plus that number less one.
#[cfg(test)]
fn multiplicity(u: &[f64], index: usize) -> (usize, usize) {
    let Some(&v) = u.get(index) else {
        return (0, index);
    };
    let first = u.iter().position(|&x| x == v).unwrap_or(index);
    let count = u.iter().filter(|&&x| x == v).count();
    (count, first + count.saturating_sub(1))
}

/// [`multiplicity`] of every knot of `u`, in one sort rather than a scan of `u` per knot: the
/// knots grouped by value (`==`: `-0.0` and `0.0` one value, a NaN equal to none, so its count
/// is 0 and its last copy its own index), each one's count and the first index of its group
/// plus that count less one. Read with [`multiplicity_in`].
fn multiplicities(u: &[f64]) -> Vec<(usize, usize)> {
    let mut sorted: Vec<(f64, usize)> = u.iter().copied().zip(0..).collect();
    // `total_cmp` puts the values `==` takes as one next to each other (-0.0 just before 0.0)
    sorted.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    let mut out: Vec<(usize, usize)> = (0..u.len()).map(|i| (0, i)).collect();
    let mut start = 0;
    while let Some(&(v, _)) = sorted.get(start) {
        let len = sorted
            .get(start..)
            .map_or(0, |rest| rest.iter().take_while(|(x, _)| *x == v).count());
        let group = sorted.get(start..start + len).unwrap_or(&[]);
        let first = group.iter().map(|&(_, i)| i).min().unwrap_or(0);
        for &(_, i) in group {
            if let Some(slot) = out.get_mut(i) {
                *slot = (len, first + len.saturating_sub(1));
            }
        }
        start += len.max(1);
    }
    out
}

/// [`multiplicity`] of the knot at `index`, read from `table` ([`multiplicities`]).
fn multiplicity_in(table: &[(usize, usize)], index: usize) -> (usize, usize) {
    table.get(index).copied().unwrap_or((0, index))
}

/// Euclidean point of a homogeneous control point (`w > 0`), mapping 2D `z == NOZ` to `0.0`.
fn cpoint_euclid(q: &CPoint) -> Point3 {
    to_euclid(*q)
}

/// Maps `e` into surface-length coordinates using the first-fundamental-form factor `metric`
/// when given, or returns `e` unchanged.
fn apply_metric(e: Point3, metric: Option<[f64; 3]>) -> Point3 {
    if let Some(l) = metric {
        Point3::new(l[0] * e.x + l[1] * e.y, l[2] * e.y, 0.0)
    } else {
        e
    }
}

/// Certified convex-hull deviation bound of `piece` from `q_keep`, adding the homogeneous
/// division rounding term when `rational` is true.
fn piece_deviation_bound(piece: &[CPoint], q_keep: Point3, rational: bool) -> Result<f64> {
    let mut bound = 0.0_f64;
    let mut size = 0.0_f64;
    for q in piece {
        let e = cpoint_euclid(q);
        bound = bound.max(bounds::points(q_keep, e)?);
        size = size.max(e.x.abs() + e.y.abs() + e.z.abs());
    }
    // a rational point is its homogeneous one divided by its weight, each coordinate rounded
    // once (at most half an ulp of it): two such points are farther apart than their rounded
    // copies by at most 2 eps of their sizes, which outward-rounding 4 eps covers
    if rational {
        bound += 4.0 * f64::EPSILON * size;
    }
    Ok(bound)
}

/// Whether every control point in `piece` lies within [`PIECE_POLE_TOL`] of `anchor` (mapped by
/// `metric` when provided for 2D UV trims).
fn piece_is_tiny(piece: &[CPoint], metric: Option<[f64; 3]>) -> Result<bool> {
    let Some(first) = piece.first() else {
        return Ok(false);
    };
    let anchor = apply_metric(cpoint_euclid(first), metric);
    for q in piece {
        let pt = apply_metric(cpoint_euclid(q), metric);
        if bounds::points(anchor, pt)? > PIECE_POLE_TOL {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The curve `nurb` (a clamped B-spline of degree `p >= 1` with positive finite weights) with one
/// degenerate Bézier piece of no length cut out, and the certified bound of how far the cut moves
/// it (in the curve's own coordinate space: 3D mm for `dim == 3`, 2D UV for `dim == 2`).
///
/// Handles interior C0 spans (`mult_a == p && mult_b == p`, including rational curves by rescaling
/// the tail weight to match the kept join weight) as well as clamped first (`i == p`,
/// `mult_a == p + 1`, `mult_b == p`) and last (`last_b == end`, `mult_b == p + 1`, `mult_a == p`)
/// C0 spans. For 2D trims, `metric` measures control-point collapse on the surface while the
/// returned bound remains in UV space. `None` when there is no such piece.
fn cut_one_piece_in(
    nurb: &Nurbs,
    rational: bool,
    dim: u64,
    metric: Option<[f64; 3]>,
) -> Result<Option<(Curve, f64)>> {
    let (p, u, pw) = (nurb.degree(), nurb.knots(), nurb.cpts());
    if p == 0
        || u.len() <= 2 * (p + 1)
        || pw.iter().any(|q| {
            let w = if q.w == NOW { 1.0 } else { q.w };
            !w.is_finite() || !positive(w)
        })
    {
        return Ok(None);
    }
    let end = u.len().saturating_sub(p + 1);
    let table = multiplicities(u);
    let mut i = p;
    while i < end {
        let (mult_a, last_a) = multiplicity_in(&table, i);
        let Some(next) = last_a.checked_add(1) else {
            break;
        };
        if next > end {
            break;
        }
        let (mult_b, last_b) = multiplicity_in(&table, next);
        let Some(first) = last_a.checked_sub(p) else {
            break;
        };
        let piece = pw.get(first..=last_a).unwrap_or(&[]);
        if piece.len() == p + 1 && piece_is_tiny(piece, metric)? {
            let (Some(&a), Some(&b_)) = (u.get(last_a), u.get(next)) else {
                break;
            };
            let is_interior = i > p && last_b < end && mult_a == p && mult_b == p;
            let is_first = i == p && mult_a == p + 1 && mult_b == p && last_b < end;
            let is_last = next == end && mult_b == p + 1 && mult_a == p && i > p;
            if is_interior {
                let (Some(q_keep_cp), Some(q_drop_cp)) = (pw.get(first), pw.get(last_a)) else {
                    break;
                };
                let w_keep = if q_keep_cp.w == NOW { 1.0 } else { q_keep_cp.w };
                let w_drop = if q_drop_cp.w == NOW { 1.0 } else { q_drop_cp.w };
                let scale = if rational && w_keep != w_drop {
                    let s = w_keep / w_drop;
                    if !s.is_finite() || !(1e-6..=1e6).contains(&s) {
                        i = next;
                        continue;
                    }
                    Some(s)
                } else {
                    None
                };
                let mut bound = piece_deviation_bound(piece, cpoint_euclid(q_keep_cp), rational)?;
                let len = b_ - a;
                let mut cpts: Vec<CPoint> = Vec::new();
                let mut tail_size = 0.0_f64;
                for (j, q) in pw.iter().enumerate() {
                    if j <= first {
                        cpts.push(*q);
                    } else if j > last_a {
                        if let Some(s) = scale {
                            let e = cpoint_euclid(q);
                            tail_size = tail_size.max(e.x.abs() + e.y.abs() + e.z.abs());
                            cpts.push(CPoint {
                                x: q.x * s,
                                y: q.y * s,
                                z: if dim == 2 { NOZ } else { q.z * s },
                                w: q.w * s,
                            });
                        } else {
                            cpts.push(*q);
                        }
                    }
                }
                if scale.is_some() {
                    bound += 4.0 * f64::EPSILON * tail_size;
                }
                let mut knots: Vec<f64> = Vec::new();
                for (j, &t) in u.iter().enumerate() {
                    if j >= next && j <= last_b {
                        continue;
                    }
                    knots.push(if j > last_b { t - len } else { t });
                }
                if cpts.len() > p && knots.len() == cpts.len() + p + 1 {
                    let cut = Nurbs::new(cpts, p, knots)?;
                    let curve = Curve::from(BSplineCurve::from_nurb(cut, dim, false));
                    return Ok(Some((curve, bound)));
                }
            } else if is_first {
                let Some(q_keep_cp) = pw.get(last_a) else {
                    break;
                };
                let bound = piece_deviation_bound(piece, cpoint_euclid(q_keep_cp), rational)?;
                let cpts: Vec<CPoint> = pw.get(last_a..).unwrap_or(&[]).to_vec();
                let mut knots = vec![b_; p + 1];
                knots.extend(u.get(last_b + 1..).unwrap_or(&[]).iter().copied());
                if cpts.len() > p && knots.len() == cpts.len() + p + 1 {
                    let cut = Nurbs::new(cpts, p, knots)?;
                    let curve = Curve::from(BSplineCurve::from_nurb(cut, dim, false));
                    return Ok(Some((curve, bound)));
                }
            } else if is_last {
                let Some(q_keep_cp) = pw.get(first) else {
                    break;
                };
                let bound = piece_deviation_bound(piece, cpoint_euclid(q_keep_cp), rational)?;
                let cpts: Vec<CPoint> = pw.get(..=first).unwrap_or(&[]).to_vec();
                let mut knots: Vec<f64> = u.get(..=last_a).unwrap_or(&[]).to_vec();
                knots.push(a);
                if cpts.len() > p && knots.len() == cpts.len() + p + 1 {
                    let cut = Nurbs::new(cpts, p, knots)?;
                    let curve = Curve::from(BSplineCurve::from_nurb(cut, dim, false));
                    return Ok(Some((curve, bound)));
                }
            }
        }
        i = next;
    }
    Ok(None)
}

/// [`cut_one_piece_in`] for 3D B-spline curves.
fn cut_one_piece(nurb: &Nurbs, rational: bool) -> Result<Option<(Curve, f64)>> {
    cut_one_piece_in(nurb, rational, 3, None)
}

struct CertifiedCut {
    curve: Curve,
    gaps: Gaps,
    moved: f64,
}

fn next_certified_cut(
    k: &Kernel,
    b: &Brep,
    e: EdgeId,
    tol: f64,
    moved: f64,
    orig_ends: &EdgeEnds,
    orig_end_pts: Option<(Point3, Point3)>,
) -> Result<std::result::Result<Option<CertifiedCut>, Refusal>> {
    k.check_cancelled(OP)?;
    let Some(t) = edge::create_trimmed_nurbs_curve(k, b, e)? else {
        return Ok(Ok(None));
    };
    let CurveKind::BSpline(s) = t.kind() else {
        return Ok(Ok(None));
    };
    let rational = s.is_rational()?;
    let budget = (tol - moved).max(0.0);
    let step = if let Some(res) = cut_one_piece(s.nurb_ref()?, rational)? {
        Some(res)
    } else if s.has_internal_pole(k, PIECE_POLE_TOL)? {
        clean_non_c0_internal_pole(k, s, budget, 3, None, None)?
    } else {
        let (bad_s, bad_e) = has_coincident_end_cpts(s);
        if bad_s || bad_e {
            let cur_pw = s.nurb_ref()?.cpts();
            let cur_s = cur_pw.first().copied().map(to_euclid);
            let cur_e = cur_pw.last().copied().map(to_euclid);
            let kept_s = matches!((orig_end_pts, cur_s), (Some((os, _)), Some(cs)) if cs == os);
            let kept_e = matches!((orig_end_pts, cur_e), (Some((_, oe)), Some(ce)) if ce == oe);
            let copy_tangent = |r: &Result<bool>| -> Result<bool> {
                match r {
                    Ok(v) => Ok(*v),
                    Err(err) if err.is_unported_or_cancelled() => Err(SolidError::invalid_input(
                        OP,
                        "tangent check unported or cancelled",
                    )),
                    Err(_) => Ok(false),
                }
            };
            let ends = EdgeEnds {
                interval: b.edge(e)?.interval,
                // A cut keeps the edge's faces, so whether it bounds a plane does not change.
                bounds_plane: orig_ends.bounds_plane,
                faces_tangent: [
                    if kept_s {
                        copy_tangent(&orig_ends.faces_tangent[0])
                    } else {
                        Ok(false)
                    },
                    if kept_e {
                        copy_tangent(&orig_ends.faces_tangent[1])
                    } else {
                        Ok(false)
                    },
                ],
            };
            let skip_s = if bad_s {
                let p0 = s
                    .nurb_ref()?
                    .cpts()
                    .first()
                    .copied()
                    .map(to_euclid)
                    .unwrap_or_default();
                is_zero_speed_tangent_end(s, 0, EFF_ZERO * (1.0 + p0.max_dimension()), Some(&ends))?
            } else {
                false
            };
            let skip_e = if bad_e {
                let pn = s
                    .nurb_ref()?
                    .cpts()
                    .last()
                    .copied()
                    .map(to_euclid)
                    .unwrap_or_default();
                is_zero_speed_tangent_end(s, 1, EFF_ZERO * (1.0 + pn.max_dimension()), Some(&ends))?
            } else {
                false
            };
            if (bad_s && !skip_s) || (bad_e && !skip_e) {
                match trim_coincident_end_pair(
                    k,
                    s,
                    budget,
                    3,
                    None,
                    bad_s && !skip_s,
                    bad_e && !skip_e,
                )? {
                    EndTrimOutcome::Trimmed(c, bound) => Some((*c, bound)),
                    EndTrimOutcome::OverBudget(bound) => {
                        return Ok(Err(Refusal::PieceTooLong(next_up(moved + bound))));
                    }
                    EndTrimOutcome::None => None,
                }
            } else {
                None
            }
        } else {
            None
        }
    };
    let Some((c, bound)) = step else {
        return Ok(Ok(None));
    };
    let total = next_up(moved + bound);
    if !within(total, tol) {
        return Ok(Err(Refusal::PieceTooLong(total)));
    }
    let cut_gaps = match face_gaps(k, b, e, &c)? {
        Ok(g) => g,
        Err((f, gap)) => return Ok(Err(Refusal::CutOffFace(f, gap))),
    };
    // the trimmed form may snap its interval to a knot: both ends must still meet
    // their vertices within the vertices' tolerances
    let (s_v, t_v) = edge::start_end_vertices(b, e)?;
    let range = c.natural_interval();
    for (x, at) in [(s_v, range.min()), (t_v, range.max())] {
        if let Err(d) = end_on_vertex(b, x, &c, at)? {
            return Ok(Err(Refusal::CutEnd(d)));
        }
    }
    Ok(Ok(Some(CertifiedCut {
        curve: c,
        gaps: cut_gaps,
        moved: total,
    })))
}

/// Whether `s`'s start or end control point pair coincides within `SmBSplineCurve::Test #3 / #4`'s
/// tolerance (`EFF_ZERO * (1 + max_dim)`).
fn has_coincident_end_cpts(s: &BSplineCurve) -> (bool, bool) {
    let Some(cur) = s.nurb.as_ref() else {
        return (false, false);
    };
    let pw = cur.cpts();
    if pw.len() < 3 || cur.degree() < 2 {
        return (false, false);
    }
    let (Some(&p0), Some(&p1)) = (pw.first(), pw.get(1)) else {
        return (false, false);
    };
    let e0 = to_euclid(p0);
    let start_zero = EFF_ZERO * (1.0 + e0.max_dimension());
    let bad_start = is_zero_to_tol(e0.distance(to_euclid(p1)), start_zero);
    let last = pw.len() - 1;
    let (Some(&pm), Some(&pn)) = (pw.get(last - 1), pw.get(last)) else {
        return (false, false);
    };
    let en = to_euclid(pn);
    let end_zero = EFF_ZERO * (1.0 + en.max_dimension());
    let bad_end = is_zero_to_tol(to_euclid(pm).distance(en), end_zero);
    (bad_start, bad_end)
}

/// Whether `s` has an internal pole under `PIECE_POLE_TOL` (3D Euclidean for `dim == 3`, surface
/// first-fundamental-form metric for `dim == 2`).
fn curve_has_pole(
    k: &Kernel,
    s: &BSplineCurve,
    dim: u64,
    trim_surface: Option<&Surface>,
) -> Result<bool> {
    if dim == 2 {
        s.trim_has_internal_pole(k, trim_surface, PIECE_POLE_TOL)
    } else {
        s.has_internal_pole(k, PIECE_POLE_TOL)
    }
}

/// Cleans a non-C0 internal pole (`has_internal_pole` where `cut_one_piece_in` found no C0 span)
/// within `budget`:
/// 1. For polynomial curves, tries `remove_knot_certified` on an interior bounding knot of the
///    collapsed span.
/// 2. Otherwise elevates the span's interior bounding knot(s) to multiplicity `p` (exact) and cuts
///    it with `cut_one_piece_in`, accepting only if it strictly eliminates or reduces the pole
///    without creating a C0 kink at the join.
fn clean_non_c0_internal_pole(
    k: &Kernel,
    s: &BSplineCurve,
    budget: f64,
    dim: u64,
    metric: Option<[f64; 3]>,
    trim_surface: Option<&Surface>,
) -> Result<Option<(Curve, f64)>> {
    if !positive(budget) || !curve_has_pole(k, s, dim, trim_surface)? {
        return Ok(None);
    }
    let nurb = s.nurb_ref()?;
    let (p, u, pw) = (nurb.degree(), nurb.knots(), nurb.cpts());
    if p == 0 || u.len() <= 2 * (p + 1) {
        return Ok(None);
    }
    let dom = s.natural_interval();
    let rational = s.is_rational()?;
    let end = u.len().saturating_sub(p + 1);
    let table = multiplicities(u);

    // Find the first span whose active control points all collapse under `PIECE_POLE_TOL`.
    let mut target: Option<(f64, usize, f64, usize)> = None;
    let mut i = p;
    while i < end {
        let (mult_a, last_a) = multiplicity_in(&table, i);
        let Some(next) = last_a.checked_add(1) else {
            break;
        };
        if next > end {
            break;
        }
        let (mult_b, _) = multiplicity_in(&table, next);
        let Some(first) = last_a.checked_sub(p) else {
            break;
        };
        let piece = pw.get(first..=last_a).unwrap_or(&[]);
        if piece.len() == p + 1 && piece_is_tiny(piece, metric)? {
            if let (Some(&a), Some(&b_)) = (u.get(last_a), u.get(next)) {
                target = Some((a, mult_a, b_, mult_b));
                break;
            }
        }
        i = next;
    }
    let Some((a, mult_a, b_, mult_b)) = target else {
        return Ok(None);
    };

    // Strategy 1: certified knot removal on polynomial curves using tight-to-loose tolerances
    // so clean removals do not claim the whole remaining budget.
    if !rational {
        let quarter_budget = 0.25 * budget;
        let ladder = [
            1e-12_f64.min(quarter_budget),
            1e-9_f64.min(quarter_budget),
            1e-6_f64.min(quarter_budget),
            quarter_budget,
            0.5 * budget,
        ];
        let mut prev_tol = 0.0_f64;
        for rm_tol in ladder {
            if !positive(rm_tol) || rm_tol <= prev_tol {
                continue;
            }
            prev_tol = rm_tol;
            for (knot, ok_interior) in [(a, a > dom.min()), (b_, b_ < dom.max())] {
                if !ok_interior {
                    continue;
                }
                let mut copy = s.clone();
                if copy.remove_knot_certified(knot, 1, rm_tol)? > 0 {
                    let bound = match bounds::curves(
                        &Curve::from(s.clone()),
                        [dom.min(), dom.max()],
                        &Curve::from(copy.clone()),
                        [dom.min(), dom.max()],
                    ) {
                        Ok(d) if d.is_finite() => d.min(rm_tol),
                        _ => rm_tol,
                    };
                    if within(bound, budget) {
                        return Ok(Some((Curve::from(copy), bound)));
                    }
                }
            }
        }
    }

    // Strategy 2: exact knot elevation to C0, cut the collapsed span, and verify smoothness.
    let mut elevated = nurb.clone();
    let mut has_interior_join = false;
    let mut join_knot = a;
    if a > dom.min() && b_ < dom.max() {
        has_interior_join = true;
        join_knot = a;
    }
    if a > dom.min() && mult_a < p {
        let Ok(next) = elevated.insert_knot(a, p - mult_a) else {
            return Ok(None);
        };
        elevated = next;
    }
    if b_ < dom.max() && mult_b < p {
        let Ok(next) = elevated.insert_knot(b_, p - mult_b) else {
            return Ok(None);
        };
        elevated = next;
    }
    let Some((cut_curve, bound)) = cut_one_piece_in(&elevated, rational, dim, metric)? else {
        return Ok(None);
    };
    if !within(bound, budget) {
        return Ok(None);
    }
    let CurveKind::BSpline(cut_bs) = cut_curve.kind() else {
        return Ok(None);
    };
    // Ensure we actually resolved the pole (and do not introduce a kink at an interior C0 join).
    if curve_has_pole(k, cut_bs, dim, trim_surface)? {
        return Ok(None);
    }
    if has_interior_join {
        let Ok(e_left) = cut_bs.evaluate(join_knot, 1, false, false) else {
            return Ok(None);
        };
        let Ok(e_right) = cut_bs.evaluate(join_knot, 1, true, false) else {
            return Ok(None);
        };
        let (Some(d1), Some(d2)) = (e_left.get(1), e_right.get(1)) else {
            return Ok(None);
        };
        let (Ok(u1), Ok(u2)) = (d1.unitize(), d2.unitize()) else {
            return Ok(None);
        };
        if u1.dot(u2) < COSINE_TOL {
            return Ok(None);
        }
    }
    Ok(Some((cut_curve, bound)))
}

enum EndTrimOutcome {
    None,
    Trimmed(Box<Curve>, f64),
    OverBudget(f64),
}

/// Splits off a tiny end fraction of `s`'s first or last span when its end control point pair is
/// coincident (`SmBSplineCurve::Test #3 / #4`) and the convex-hull bound of the dropped piece lies
/// within `budget`.
fn trim_coincident_end_pair(
    k: &Kernel,
    s: &BSplineCurve,
    budget: f64,
    dim: u64,
    trim_surface: Option<&Surface>,
    trim_start: bool,
    trim_end: bool,
) -> Result<EndTrimOutcome> {
    const FRACS: [f64; 9] = [1e-6, 3e-6, 1e-5, 3e-5, 1e-4, 3e-4, 1e-3, 3e-3, 1e-2];
    if !trim_start && !trim_end {
        return Ok(EndTrimOutcome::None);
    }
    if s.is_degenerate(k, 2.0 * ZONE_TOL_3D, None)? {
        return Ok(EndTrimOutcome::None);
    }
    let nurb = s.nurb_ref()?;
    let (p, u, pw) = (nurb.degree(), nurb.knots(), nurb.cpts());
    if p < 2
        || pw.len() < p + 1
        || u.len() != pw.len() + p + 1
        || pw.iter().any(|q| {
            let w = if q.w == NOW { 1.0 } else { q.w };
            !w.is_finite() || !positive(w)
        })
    {
        return Ok(EndTrimOutcome::None);
    }
    let rational = s.is_rational()?;
    let mut work = nurb.clone();
    let mut total_bound = 0.0_f64;
    let mut changed = false;
    let mut over_budget: Option<f64> = None;

    if trim_start {
        let ku = work.knots();
        let kp = work.cpts();
        if let Some(&t0) = ku.get(p) {
            if let Some(t1) = ku
                .get(p + 1..=kp.len())
                .and_then(|slice| slice.iter().find(|&&x| x > t0).copied())
            {
                let span_len = t1 - t0;
                if positive(span_len) {
                    for frac in FRACS {
                        let t_cut = t0 + frac * span_len;
                        if !(t_cut > t0 && t_cut < t1) {
                            continue;
                        }
                        let Ok(split) = work.insert_knot(t_cut, p) else {
                            continue;
                        };
                        let spw = split.cpts();
                        let su = split.knots();
                        let head = spw.get(..=p).unwrap_or(&[]);
                        let Some(q_keep) = spw.get(p) else {
                            continue;
                        };
                        let bound = piece_deviation_bound(head, cpoint_euclid(q_keep), rational)?;
                        let cand_total = next_up(total_bound + bound);
                        if !within(cand_total, budget) {
                            over_budget =
                                Some(over_budget.map_or(cand_total, |prev| prev.min(cand_total)));
                            break;
                        }
                        let cpts: Vec<CPoint> = spw.get(p..).unwrap_or(&[]).to_vec();
                        let mut knots = vec![t_cut; p + 1];
                        knots.extend(su.get(2 * p + 1..).unwrap_or(&[]).iter().copied());
                        if cpts.len() > p && knots.len() == cpts.len() + p + 1 {
                            if let (Some(&c0), Some(&c1)) = (cpts.first(), cpts.get(1)) {
                                let e0 = to_euclid(c0);
                                let scaled_zero = EFF_ZERO * (1.0 + e0.max_dimension());
                                if e0.distance(to_euclid(c1)) > 10.0 * scaled_zero {
                                    if let Ok(cand) = Nurbs::new(cpts, p, knots) {
                                        let cand_bs =
                                            BSplineCurve::from_nurb(cand.clone(), dim, false);
                                        if !curve_has_pole(k, &cand_bs, dim, trim_surface)? {
                                            work = cand;
                                            total_bound = cand_total;
                                            changed = true;
                                            break;
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    if trim_end {
        let ku = work.knots();
        let kp = work.cpts();
        let end_idx = kp.len();
        if let Some(&t1) = ku.get(end_idx) {
            if let Some(t0) = ku
                .get(p..end_idx)
                .and_then(|slice| slice.iter().rev().find(|&&x| x < t1).copied())
            {
                let span_len = t1 - t0;
                if positive(span_len) {
                    for frac in FRACS {
                        let t_cut = t1 - frac * span_len;
                        if !(t_cut > t0 && t_cut < t1) {
                            continue;
                        }
                        let Ok(split) = work.insert_knot(t_cut, p) else {
                            continue;
                        };
                        let spw = split.cpts();
                        let su = split.knots();
                        let keep_end = spw.len().saturating_sub(1 + p);
                        let tail = spw.get(keep_end..).unwrap_or(&[]);
                        let Some(q_keep) = spw.get(keep_end) else {
                            continue;
                        };
                        let bound = piece_deviation_bound(tail, cpoint_euclid(q_keep), rational)?;
                        let cand_total = next_up(total_bound + bound);
                        if !within(cand_total, budget) {
                            over_budget =
                                Some(over_budget.map_or(cand_total, |prev| prev.min(cand_total)));
                            break;
                        }
                        let cpts: Vec<CPoint> = spw.get(..=keep_end).unwrap_or(&[]).to_vec();
                        let mut knots: Vec<f64> = su
                            .get(..su.len().saturating_sub(p + 1))
                            .unwrap_or(&[])
                            .to_vec();
                        knots.push(t_cut);
                        if cpts.len() > p && knots.len() == cpts.len() + p + 1 {
                            let last = cpts.len() - 1;
                            if let (Some(&cm), Some(&cn)) = (cpts.get(last - 1), cpts.get(last)) {
                                let en = to_euclid(cn);
                                let scaled_zero = EFF_ZERO * (1.0 + en.max_dimension());
                                if to_euclid(cm).distance(en) > 10.0 * scaled_zero {
                                    if let Ok(cand) = Nurbs::new(cpts, p, knots) {
                                        let cand_bs =
                                            BSplineCurve::from_nurb(cand.clone(), dim, false);
                                        if !curve_has_pole(k, &cand_bs, dim, trim_surface)? {
                                            work = cand;
                                            total_bound = cand_total;
                                            changed = true;
                                            break;
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    if changed {
        Ok(EndTrimOutcome::Trimmed(
            Box::new(Curve::from(BSplineCurve::from_nurb(work, dim, false))),
            total_bound,
        ))
    } else if let Some(b) = over_budget {
        Ok(EndTrimOutcome::OverBudget(b))
    } else {
        Ok(EndTrimOutcome::None)
    }
}

/// Installs `trim` on `holder` inside a rollback transaction only if neither `e`'s nor its
/// vertices' tolerances grow and local checks do not regress.
fn install_trim_without_growth(
    k: &mut Kernel,
    b: &mut Brep,
    e: EdgeId,
    f: FaceId,
    holder: EdgeuseId,
    trim: Curve,
    gap: f64,
) -> Result<bool> {
    let tols = snapshot_tolerances(b, &[e], &[])?;
    try_non_regressing_local(k, b, &LocalIndex::default(), &[f], &[e], |b| {
        eu1::set_uv_trim_curve(
            b,
            holder,
            eu1::UvTrimCurveArg::New(Box::new(trim)),
            gap,
            true,
            None,
        )?;
        if tolerances_grew(b, &tols) {
            return Err(invalid("trim would grow tolerance"));
        }
        Ok(())
    })
}

/// Certifies how far rational/B-spline `nurb` (over `ivl`) lies from the exact ellipse `(o, x, y,
/// rx, ry)` and encloses its total signed angular sweep `total_sweep` (radians). Returns
/// `Some((max_dist, total_sweep, max_r))` on success, or `None` if frame/weights/quadric prerequisites
/// fail or angle enclosure cannot stay strictly inside open half-planes with positive step `dot`.
#[allow(clippy::too_many_arguments)]
fn ellipse_curve_to_analytic_bound(
    k: &Kernel,
    nurb: &Nurbs,
    ivl: [f64; 2],
    o: Point3,
    x: Vec3,
    y: Vec3,
    rx: f64,
    ry: f64,
) -> Result<Option<(f64, Ivl, f64)>> {
    let p = nurb.degree();
    let knots = nurb.knots();
    let end = nurb.cpts().len();
    if p == 0
        || p > 8
        || end <= p
        || knots.len() != end + p + 1
        || !(ivl[0].is_finite() && ivl[1].is_finite() && positive(ivl[1] - ivl[0]))
    {
        return Ok(None);
    }
    let z = x.cross(y);
    let max_r = rx.abs().max(ry.abs());
    if ![
        o.x, o.y, o.z, x.x, x.y, x.z, y.x, y.y, y.z, z.x, z.y, z.z, rx, ry, max_r,
    ]
    .into_iter()
    .all(f64::is_finite)
        || !positive(rx)
        || !positive(ry)
    {
        return Ok(None);
    }
    let frame_err = (x.dot(x) - 1.0)
        .abs()
        .max((y.dot(y) - 1.0).abs())
        .max((z.dot(z) - 1.0).abs())
        .max(x.dot(y).abs())
        .max(x.dot(z).abs())
        .max(y.dot(z).abs());
    if frame_err.is_nan() || frame_err > 1e-12 {
        return Ok(None);
    }

    let deg2 = 2 * p;
    let mut worst_dist = 0.0_f64;
    let mut total_sweep = Ivl::from(0.0);

    // Sub-span stack `(span_idx, t_lo, t_hi, depth)` processed left-to-right so sweep adds cleanly.
    let mut stack: Vec<(usize, f64, f64, u8)> = Vec::new();
    for j in (p..end).rev() {
        let (Some(&ka), Some(&kb)) = (knots.get(j), knots.get(j + 1)) else {
            return Ok(None);
        };
        let a = ka.max(ivl[0]);
        let b_end = kb.min(ivl[1]);
        if positive(b_end - a) {
            stack.push((j, a, b_end, 0));
        }
    }

    while let Some((j, a, b_end, depth)) = stack.pop() {
        k.check_cancelled(OP)?;
        let Some(piece) = extract_span_bezier_ivl(nurb, j, a, b_end) else {
            return Ok(None);
        };
        let mut xs = Vec::new();
        let mut ys = Vec::new();
        let mut ws = Vec::new();
        let mut z_gap = 0.0_f64;
        let mut w_min = f64::INFINITY;
        let mut max_d = 0.0_f64;
        let mut u_box: Option<Ivl> = None;
        let mut v_box: Option<Ivl> = None;
        let mut uv_endpoints: Option<(Ivl, Ivl, Ivl, Ivl)> = None;

        for (idx, [bx, by, bz, wi]) in piece.iter().copied().enumerate() {
            if !positive(wi.lo) {
                return Ok(None);
            }
            let nx = bx - wi * Ivl::from(o.x);
            let ny = by - wi * Ivl::from(o.y);
            let nz = bz - wi * Ivl::from(o.z);
            let lx = nx * Ivl::from(x.x) + ny * Ivl::from(x.y) + nz * Ivl::from(x.z);
            let ly = nx * Ivl::from(y.x) + ny * Ivl::from(y.y) + nz * Ivl::from(y.z);
            let lz = nx * Ivl::from(z.x) + ny * Ivl::from(z.y) + nz * Ivl::from(z.z);
            let xi = lx / Ivl::from(rx);
            let yi = ly / Ivl::from(ry);
            let zi_euclid = lz / wi;
            let dx = nx / wi;
            let dy = ny / wi;
            let dz = nz / wi;
            let ux = xi / wi;
            let vy = yi / wi;
            if !xi.is_finite()
                || !yi.is_finite()
                || !zi_euclid.is_finite()
                || !dx.is_finite()
                || !dy.is_finite()
                || !dz.is_finite()
                || !ux.is_finite()
                || !vy.is_finite()
            {
                return Ok(None);
            }
            z_gap = z_gap.max(zi_euclid.mag());
            w_min = w_min.min(wi.lo);
            max_d = max_d.max(dx.mag() + dy.mag() + dz.mag());
            u_box = Some(u_box.map_or(ux, |prev| prev.hull(ux)));
            v_box = Some(v_box.map_or(vy, |prev| prev.hull(vy)));
            if idx == 0 {
                uv_endpoints = Some((ux, vy, ux, vy));
            } else if idx == piece.len() - 1 {
                if let Some((u0, v0, _, _)) = uv_endpoints {
                    uv_endpoints = Some((u0, v0, ux, vy));
                }
            }
            xs.push(xi);
            ys.push(yi);
            ws.push(wi);
        }

        let mut f_coeffs = vec![Ivl::from(0.0); deg2 + 1];
        for (i, (&xi, (&yi, &wi))) in xs.iter().zip(ys.iter().zip(ws.iter())).enumerate() {
            let ci = binom(p, i);
            for (j_idx, (&xj, (&yj, &wj))) in xs.iter().zip(ys.iter().zip(ws.iter())).enumerate() {
                let k_idx = i + j_idx;
                let weight =
                    Ivl::from(ci) * Ivl::from(binom(p, j_idx)) / Ivl::from(binom(deg2, k_idx));
                let term = (xi * xj + yi * yj - wi * wj) * weight;
                if let Some(slot) = f_coeffs.get_mut(k_idx) {
                    *slot = *slot + term;
                }
            }
        }
        let m = f_coeffs.iter().fold(0.0_f64, |acc, c| acc.max(c.mag()));
        let q_bound = (Ivl::from(m) / (Ivl::from(w_min) * Ivl::from(w_min))).hi;
        if !q_bound.is_finite() || q_bound >= 1.0 {
            return Ok(None);
        }
        let rho_min = (Ivl::from(1.0) - Ivl::from(q_bound)).sqrt().lo;
        if !positive(rho_min) {
            return Ok(None);
        }
        let rad_gap =
            (Ivl::from(max_r) * Ivl::from(q_bound) / (Ivl::from(1.0) + Ivl::from(rho_min))).hi;
        let frame_slack = Ivl::from(3.0) * Ivl::from(frame_err) * Ivl::from(max_d);
        let d_to_e = (Ivl::from(rad_gap) + Ivl::from(z_gap) + frame_slack).hi;
        if !d_to_e.is_finite() {
            return Ok(None);
        }
        worst_dist = worst_dist.max(d_to_e);

        let (Some(ub), Some(vb), Some((u0, v0, u1, v1))) = (u_box, v_box, uv_endpoints) else {
            return Ok(None);
        };
        let in_half_plane = ub.lo > 0.0 || ub.hi < 0.0 || vb.lo > 0.0 || vb.hi < 0.0;
        let dot_ends = u0 * u1 + v0 * v1;
        let du0 = (Ivl::from(u0.hi) - Ivl::from(u0.lo)).mag();
        let dv0 = (Ivl::from(v0.hi) - Ivl::from(v0.lo)).mag();
        let du1 = (Ivl::from(u1.hi) - Ivl::from(u1.lo)).mag();
        let dv1 = (Ivl::from(v1.hi) - Ivl::from(v1.lo)).mag();
        let r0_err = next_up(0.5 * (du0 * du0 + dv0 * dv0).sqrt());
        let r1_err = next_up(0.5 * (du1 * du1 + dv1 * dv1).sqrt());
        let small_end_boxes = r0_err < 0.25 * rho_min && r1_err < 0.25 * rho_min;
        if !in_half_plane || dot_ends.lo <= 0.0 || !small_end_boxes {
            if depth >= 8 {
                return Ok(None);
            }
            let mid = 0.5 * (a + b_end);
            if !(mid > a && mid < b_end) {
                return Ok(None);
            }
            // Push right first so left sub-span pops first.
            stack.push((j, mid, b_end, depth + 1));
            stack.push((j, a, mid, depth + 1));
            continue;
        }
        let (uc0, vc0) = (u0.mid(), v0.mid());
        let (uc1, vc1) = (u1.mid(), v1.mid());
        let delta_c = det::atan2(uc0 * vc1 - vc0 * uc1, uc0 * uc1 + vc0 * vc1);
        let ang_err = (Ivl::from(2.0) * (Ivl::from(r0_err) + Ivl::from(r1_err))
            / Ivl::from(rho_min))
        .hi + 1e-14;
        if !delta_c.is_finite() || !ang_err.is_finite() {
            return Ok(None);
        }
        let step_sweep = Ivl::new(
            (delta_c - ang_err).max(-std::f64::consts::PI),
            (delta_c + ang_err).min(std::f64::consts::PI),
        );
        total_sweep = total_sweep + step_sweep;
    }

    Ok(Some((worst_dist, total_sweep, max_r)))
}

/// Rebuilds a `CurveKind::Ellipse` edge whose NURB has an internal pole, coincident end control
/// points, or a stale/non-monotonic `SmPolarConversion` table, using its exact analytic placement
/// and radii and certifying movement from the stored conic, vertex endpoints, face gaps, and
/// non-growing tolerances.
enum EllipsePrep {
    Skip,
    Refused(Refusal),
    Ready {
        new_curve: Box<Curve>,
        cut_gaps: Gaps,
        moved: f64,
    },
}

fn prepare_clean_ellipse_edge(k: &Kernel, b: &Brep, e: EdgeId) -> Result<EllipsePrep> {
    let CurveKind::Ellipse(el) = curve_of(b, e)?.kind() else {
        return Ok(EllipsePrep::Skip);
    };
    let old_ellipse = el.clone();
    if old_ellipse.base().gw_nurb().is_none() {
        return Ok(EllipsePrep::Skip);
    }
    let has_pole = old_ellipse.base().has_internal_pole(k, PIECE_POLE_TOL)?;
    let (bad_start, bad_end) = has_coincident_end_cpts(old_ellipse.base());
    let bad_polar = old_ellipse.polar_converter().has_curve
        && !old_ellipse
            .polar_converter()
            .is_current(k, &old_ellipse, None, ObjectKey(0))?;
    if !has_pole && !bad_start && !bad_end && !bad_polar {
        return Ok(EllipsePrep::Skip);
    }

    let can = old_ellipse.canonical();
    let (o, x, y0) = can.position.canonical();
    let y = if can.inside_out { -y0 } else { y0 };
    let circle = old_ellipse.is_circle_class();
    let rx = can.radius_x;
    let ry = if circle { can.radius_x } else { can.radius_y };
    let max_r = rx.abs().max(ry.abs());
    if !(rx.is_finite() && ry.is_finite() && positive(rx) && positive(ry) && positive(max_r)) {
        return Ok(EllipsePrep::Skip);
    }

    let ivl = edge::interval(b, e)?;
    let tol = edge::tolerance(b, e)?;
    let (sv, ev) = edge::start_end_vertices(b, e)?;
    let p_start = old_ellipse.base().evaluate_point(ivl.min())?;
    let p_mid = old_ellipse.base().evaluate_point(ivl.evaluate(0.5))?;
    let p_end = old_ellipse.base().evaluate_point(ivl.max())?;

    let angle_deg_at = |p: Point3| -> f64 {
        let d = p - o;
        let dx = d.dot(x);
        let dy = d.dot(y);
        let start_rad = det::atan2(dy / ry, dx / rx);
        let deg = foot_angle(dx, dy, rx, ry, start_rad)
            .to_degrees()
            .rem_euclid(360.0);
        if deg >= 360.0 {
            0.0
        } else {
            deg
        }
    };

    let closed_edge = sv.is_some() && sv == ev && p_start.closer_than(tol, p_end);
    let full_turn = closed_edge
        && (old_ellipse.step_interval().length() >= 359.0 || p_mid.distance(p_start) > 0.5 * max_r);

    let (start_deg, end_deg, seam_snap) = if full_turn {
        let orig_deg = angle_deg_at(p_start);
        let v_tol = match sv {
            Some(v) => vertex::tolerance(b, v)?,
            None => tol,
        };
        let snap_dist = PIECE_POLE_TOL.min(0.5 * v_tol).min(tol);
        let snap_deg = (snap_dist / max_r).to_degrees();
        let nearest_q = (orig_deg / 90.0).round() * 90.0;
        let (mut s_deg, seam_snap) = if (orig_deg - nearest_q).abs() <= snap_deg {
            let d = next_up(max_r * (orig_deg - nearest_q).abs().to_radians());
            (nearest_q, d)
        } else {
            (orig_deg, 0.0)
        };
        if s_deg < 0.0 {
            s_deg += 360.0;
        }
        if s_deg >= 360.0 {
            s_deg -= 360.0;
        }
        (s_deg, s_deg + 360.0, seam_snap)
    } else {
        let a0 = angle_deg_at(p_start);
        let a1 = angle_deg_at(p_mid);
        let a2 = angle_deg_at(p_end);
        let d1 = (a1 - a0).rem_euclid(360.0);
        let d2 = (a2 - a1).rem_euclid(360.0);
        if !positive(d1) || !positive(d2) || d1 + d2 > 360.0 + 1e-6 {
            return Ok(EllipsePrep::Skip);
        }
        let span = (d1 + d2).min(360.0 - 1e-9);
        (a0, a0 + span, 0.0)
    };

    if !within(seam_snap, tol) {
        return Ok(EllipsePrep::Refused(Refusal::PieceTooLong(seam_snap)));
    }

    let (placement, deg_ivl) = if full_turn && circle {
        let (rx_axis, ry_axis) = if start_deg == 0.0 {
            (x, y)
        } else if start_deg == 90.0 {
            (y, -x)
        } else if start_deg == 180.0 {
            (-x, -y)
        } else if start_deg == 270.0 {
            (-y, x)
        } else {
            let rad = start_deg.to_radians();
            let (c, s) = (det::cos(rad), det::sin(rad));
            (x * c + y * s, y * c - x * s)
        };
        (
            Axis2Placement::new(o, rx_axis, ry_axis),
            Extent1d::from_min_max(0.0, 360.0),
        )
    } else if full_turn && start_deg == 180.0 {
        (
            Axis2Placement::new(o, -x, -y),
            Extent1d::from_min_max(0.0, 360.0),
        )
    } else {
        (
            Axis2Placement::new(o, x, y),
            Extent1d::from_min_max(start_deg, end_deg),
        )
    };
    let mut rebuilt = if full_turn {
        if circle {
            Ellipse::create_canonical_circle(k, &placement, rx, Some(&deg_ivl), None)?
        } else {
            Ellipse::create_canonical(k, &placement, rx, ry, Some(&deg_ivl), None)?
        }
    } else {
        let mut el_open = if circle {
            Ellipse::new_circle(
                k,
                o,
                x,
                y,
                deg_ivl,
                rx,
                &crate::curve::ellipse::EllipseOptions {
                    dim: 3,
                    nurb: None,
                    inside_out: false,
                },
            )?
        } else {
            Ellipse::new(
                k,
                o,
                x,
                y,
                deg_ivl,
                rx,
                ry,
                &crate::curve::ellipse::EllipseOptions {
                    dim: 3,
                    nurb: None,
                    inside_out: false,
                },
            )?
        };
        el_open.make_open_arc_nurb(k, deg_ivl, 1e-9)?;
        el_open
    };

    if rebuilt.base().gw_nurb().is_none() {
        return Ok(EllipsePrep::Skip);
    }
    let (new_bad_s, new_bad_e) = has_coincident_end_cpts(rebuilt.base());
    if rebuilt.base().has_internal_pole(k, PIECE_POLE_TOL)?
        || new_bad_s
        || new_bad_e
        || (rebuilt.polar_converter().has_curve
            && !rebuilt
                .polar_converter()
                .is_current(k, &rebuilt, None, ObjectKey(0))?)
    {
        return Ok(EllipsePrep::Skip);
    }

    let new_curve = Curve::from(rebuilt.clone());
    let range = new_curve.natural_interval();

    // Certify image movement from the stored conic BEFORE replacing it.
    let old_c = Curve::from(old_ellipse.base().clone());
    let new_c = Curve::from(rebuilt.base().clone());
    let orientations = [[range.min(), range.max()], [range.max(), range.min()]];
    let mut certified_moved: Option<f64> = None;
    // An orientation rejected past the tolerance gives a witness, no bound on the movement.
    let mut rejected = false;
    for new_range in orientations {
        let reject = certified_moved.map_or(tol, |prev| prev.min(tol));
        match bounds::curves_screened(
            &old_c,
            [ivl.min(), ivl.max()],
            &new_c,
            new_range,
            0.0,
            reject,
        ) {
            Ok(bounds::Screened::Upper(d)) if d.is_finite() => {
                certified_moved = Some(certified_moved.map_or(d, |prev| prev.min(d)));
            }
            Ok(bounds::Screened::Beyond(_)) => rejected = true,
            _ => {}
        }
    }
    let mut quadric: Option<f64> = None;
    if full_turn {
        if let (Some(old_nurb), Some(new_nurb)) = (
            old_ellipse.base().nurb.as_ref(),
            rebuilt.base().nurb.as_ref(),
        ) {
            if let (Some((d_old, old_sweep, _)), Some((d_new, new_sweep, _))) = (
                ellipse_curve_to_analytic_bound(
                    k,
                    old_nurb,
                    [ivl.min(), ivl.max()],
                    o,
                    x,
                    y,
                    rx,
                    ry,
                )?,
                ellipse_curve_to_analytic_bound(
                    k,
                    new_nurb,
                    [range.min(), range.max()],
                    o,
                    x,
                    y,
                    rx,
                    ry,
                )?,
            ) {
                let abs_old = old_sweep.lo.max(-old_sweep.hi);
                let abs_new = new_sweep.lo.max(-new_sweep.hi);
                if abs_old > std::f64::consts::PI && abs_new > std::f64::consts::PI {
                    let omitted_rad = (Ivl::from(2.0 * std::f64::consts::PI) - Ivl::from(abs_old))
                        .hi
                        .max((Ivl::from(2.0 * std::f64::consts::PI) - Ivl::from(abs_new)).hi)
                        .max(0.0);
                    let ang_gap = (Ivl::from(max_r) * Ivl::from(0.5) * Ivl::from(omitted_rad)).hi;
                    let b_quadric = (Ivl::from(d_old) + Ivl::from(d_new) + Ivl::from(ang_gap)).hi;
                    if b_quadric.is_finite() {
                        quadric = Some(b_quadric);
                    }
                }
            }
        }
    }
    certified_moved = match (certified_moved, quadric) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    };
    if rejected && !certified_moved.is_some_and(|m| within(next_up(m.max(seam_snap)), tol)) {
        // Refused: the refusal names the upper bound of the movement, both orientations bounded
        // without thresholds, and the full turn's bound.
        certified_moved = quadric;
        for new_range in orientations {
            if let Ok(d) = bounds::curves(&old_c, [ivl.min(), ivl.max()], &new_c, new_range) {
                if d.is_finite() {
                    certified_moved = Some(certified_moved.map_or(d, |prev| prev.min(d)));
                }
            }
        }
    }
    let Some(certified_moved) = certified_moved else {
        return Ok(EllipsePrep::Refused(Refusal::NotEnclosed));
    };
    let moved = next_up(certified_moved.max(seam_snap));
    if !within(moved, tol) {
        return Ok(EllipsePrep::Refused(Refusal::PieceTooLong(moved)));
    }

    // Ensure the rebuilt curve passes end/face certificates.
    let cut_gaps = match face_gaps(k, b, e, &new_curve)? {
        Ok(g) => g,
        Err((f, gap)) => {
            return Ok(EllipsePrep::Refused(Refusal::CutOffFace(f, gap)));
        }
    };
    for (x_v, at) in [(sv, range.min()), (ev, range.max())] {
        if let Err(d) = end_on_vertex(b, x_v, &new_curve, at)? {
            return Ok(EllipsePrep::Refused(Refusal::CutEnd(d)));
        }
    }
    let _ = &mut rebuilt;
    Ok(EllipsePrep::Ready {
        new_curve: Box::new(new_curve),
        cut_gaps,
        moved,
    })
}

fn apply_clean_ellipse_edge(
    k: &mut Kernel,
    b: &mut Brep,
    e: EdgeId,
    prep: EllipsePrep,
    env: &mut NotifyEnv<'_>,
    healed: &mut Healed,
) -> Result<bool> {
    let (new_curve, cut_gaps, moved) = match prep {
        EllipsePrep::Skip => return Ok(false),
        EllipsePrep::Refused(why) => {
            healed.refused_edges.push((e, why));
            return Ok(false);
        }
        EllipsePrep::Ready {
            new_curve,
            cut_gaps,
            moved,
        } => (*new_curve, cut_gaps, moved),
    };
    let check_faces = affected_faces(b, &[e], &[])?;
    match try_certified_edit(
        k,
        b,
        env,
        EditCheckScope {
            watched_edges: &[e],
            extra_vertices: &[],
            check_faces: &check_faces,
            check_edges: &[e],
            cut: true,
        },
        |k, b, env| {
            edge::replace_3d_curve(b, e, Some(new_curve), env)?;
            if let Err(why) = try_remake_trims(k, b, e, &cut_gaps, true)? {
                return Ok(Err(why));
            }
            Ok(Ok(()))
        },
    )? {
        Ok(()) => {
            healed.cut_pieces.push((e, moved));
            Ok(true)
        }
        Err(why) => {
            healed.refused_edges.push((e, why));
            Ok(false)
        }
    }
}

/// Certified 3D Lipschitz bounds `(max |∂S/∂u|, max |∂S/∂v|, net_eps)` of `surface` over the UV
/// bounding box of `curves`, where `net_eps` encloses `|S(uv) - N(uv)|` (positive for certified
/// `ProceduralBlend`, `0.0` for exact surfaces), returning `None` for uncertified surfaces.
fn surface_uv_lipschitz(
    k: &Kernel,
    surface: &Surface,
    domain: &Extent2d,
    curves: &[&BSplineCurve],
) -> Result<Option<(f64, f64, f64)>> {
    if let Some((_, su, sv, _)) = plane_map(k, surface, domain)? {
        return Ok(Some((su.length(), sv.length(), 0.0)));
    }
    let net_eps = match surface.kind() {
        SurfaceKind::ProceduralBlend(pb) => {
            let eps = pb.definition().bound;
            if pb.is_uncertified() || !eps.is_finite() || eps < 0.0 {
                return Ok(None);
            }
            eps
        }
        _ => 0.0,
    };
    let Some(bs) = as_b_spline(k, surface)? else {
        return Ok(None);
    };
    let net = SurfaceNet::of(&bs)?;
    let (net_u0, net_u1) = (
        net.u.get(net.p).copied().unwrap_or(f64::NAN),
        net.u.get(net.nu).copied().unwrap_or(f64::NAN),
    );
    let (net_v0, net_v1) = (
        net.v.get(net.q).copied().unwrap_or(f64::NAN),
        net.v.get(net.nv).copied().unwrap_or(f64::NAN),
    );
    if !(net_u0 < net_u1 && net_v0 < net_v1) {
        return Ok(None);
    }
    let (mut ua, mut ub, mut va, mut vb) = (
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::INFINITY,
        f64::NEG_INFINITY,
    );
    for c in curves {
        let nurb = c.nurb_ref()?;
        for q in nurb.cpts() {
            let w = if q.w == NOW { 1.0 } else { q.w };
            if !positive(w) || !w.is_finite() {
                return Ok(None);
            }
            let e = cpoint_euclid(q);
            ua = ua.min(e.x);
            ub = ub.max(e.x);
            va = va.min(e.y);
            vb = vb.max(e.y);
        }
    }
    if !(ua.is_finite() && ub.is_finite() && va.is_finite() && vb.is_finite()) {
        return Ok(None);
    }
    // Clamp minor floating-point overshoot against the net's domain; refuse boxes genuinely outside.
    let eps_u = 1e-12 * (net_u1 - net_u0);
    let eps_v = 1e-12 * (net_v1 - net_v0);
    if ua < net_u0 - eps_u || ub > net_u1 + eps_u || va < net_v0 - eps_v || vb > net_v1 + eps_v {
        return Ok(None);
    }
    ua = ua.max(net_u0).min(net_u1);
    ub = ub.max(ua).min(net_u1);
    va = va.max(net_v0).min(net_v1);
    vb = vb.max(va).min(net_v1);
    let Ok(partials) = nurbs_partials_over_box(&net, ua, ub, va, vb, 1, 0) else {
        return Ok(None);
    };
    let mag = |v: V3<Ivl>| -> f64 {
        let x = v.x.mag();
        let y = v.y.mag();
        let z = v.z.mag();
        next_up((x * x + y * y + z * z).sqrt())
    };
    let lu = mag(partials.at(1, 0));
    let lv = mag(partials.at(0, 1));
    if lu.is_finite() && lv.is_finite() {
        Ok(Some((lu, lv, net_eps)))
    } else {
        Ok(None)
    }
}

/// Validates that `cand` is a clean 2D UV trim on `face` within `face_domain` without periodic jumps,
/// internal poles, or coincident end control points.
fn trim_is_clean(
    k: &Kernel,
    cand: &BSplineCurve,
    surface: &Surface,
    face_domain: &Extent2d,
    closed_uv: [bool; 2],
    skip_ends: [bool; 2],
) -> Result<bool> {
    if cand.trim_has_internal_pole(k, Some(surface), PIECE_POLE_TOL)? {
        return Ok(false);
    }
    let (bad_s, bad_e) = has_coincident_end_cpts(cand);
    if (bad_s && !skip_ends[0]) || (bad_e && !skip_ends[1]) {
        return Ok(false);
    }
    if !cand.assert_no_periodic_jump(closed_uv[0], closed_uv[1], face_domain)? {
        return Ok(false);
    }
    let nurb = cand.nurb_ref()?;
    let pad_u = 1e-9 * face_domain.x_length().max(1.0);
    let pad_v = 1e-9 * face_domain.y_length().max(1.0);
    for q in nurb.cpts() {
        let w = if q.w == NOW { 1.0 } else { q.w };
        if !positive(w) || !w.is_finite() {
            return Ok(false);
        }
        let e = cpoint_euclid(q);
        if e.x < face_domain.u_min() - pad_u
            || e.x > face_domain.u_max() + pad_u
            || e.y < face_domain.v_min() - pad_v
            || e.y > face_domain.v_max() + pad_v
        {
            return Ok(false);
        }
    }
    Ok(true)
}

/// A direct 2D UV trim cleanup whose pass-1 curve-pair bound stopped early once certified within
/// `target_3d`. Its exact bound is refined only if `coarse_bound_3d` could raise `largest_bound`.
struct EarlyTrimBound {
    cut_piece_idx: usize,
    coarse_bound_3d: f64,
    orig_trim: BSplineCurve,
    reparamed: BSplineCurve,
    lip: Ivl,
    net2: Ivl,
}

type DirectTrimResult = (Curve, f64, Option<(BSplineCurve, BSplineCurve, Ivl, Ivl)>);

/// Cleans 2D UV trim B-splines failing `SmBSplineCurve::Test #15` (measured on their face's
/// surface) or `#3 / #4` (coincident end control points) without growing any edge or vertex
/// tolerance.
enum TrimCleanupPrep {
    Clean,
    Planar { curve: Box<Curve>, gap: f64 },
    Direct(Box<DirectTrimResult>),
    Refused(Option<Refusal>),
}

/// Computes the largest UV-space acceptance bound `accept_uv` such that
/// `(lip * accept_uv + net2).hi <= target_3d` (outward-rounded).
fn uv_accept_threshold(lip: Ivl, net2: Ivl, target_3d: f64) -> f64 {
    let avail_lo = (Ivl::from(target_3d) - net2).lo;
    let mut accept_uv = if positive(avail_lo) && lip.hi.is_finite() && lip.hi > 0.0 {
        (avail_lo / lip.hi) * 0.99
    } else {
        0.0
    };
    while accept_uv > 0.0 && !within((lip * Ivl::from(accept_uv) + net2).hi, target_3d) {
        accept_uv *= 0.5;
        if accept_uv < 1e-30 {
            accept_uv = 0.0;
        }
    }
    accept_uv
}

/// An upper bound on how far `reparamed` is from `orig_trim` in UV, knot window by knot window
/// (each window's bound stops refining once it is `<= accept_uv`).
fn trim_uv_diff_within(
    orig_trim: &BSplineCurve,
    reparamed: &BSplineCurve,
    accept_uv: f64,
) -> Result<f64> {
    let orig_ivl = orig_trim.natural_interval();
    let (orig_t0, orig_t1) = (orig_ivl.min(), orig_ivl.max());
    let orig_c = Curve::from(orig_trim.clone());
    let rep_c = Curve::from(reparamed.clone());
    let mut cuts = vec![orig_t0, orig_t1];
    for &u in orig_trim
        .nurb_ref()?
        .knots()
        .iter()
        .chain(reparamed.nurb_ref()?.knots().iter())
    {
        if orig_t0 < u && u < orig_t1 {
            cuts.push(u);
        }
    }
    cuts.sort_by(f64::total_cmp);
    cuts.dedup();
    let mut max_diff = 0.0_f64;
    for pair in cuts.windows(2) {
        let &[ta, tb] = pair else {
            continue;
        };
        if ta < tb {
            let d = bounds::curves_accepting(&orig_c, [ta, tb], &rep_c, [ta, tb], accept_uv)?;
            max_diff = max_diff.max(d);
        }
    }
    Ok(max_diff)
}

pub(crate) fn prepare_direct_trim_cleanup(
    k: &Kernel,
    orig_trim: &BSplineCurve,
    surface: &Surface,
    face_domain: &Extent2d,
    edge_tol: f64,
    closed: [bool; 2],
    skip: [bool; 2],
) -> Result<(Option<DirectTrimResult>, Option<Refusal>)> {
    let mut refusal: Option<Refusal> = None;
    let orig_ivl = orig_trim.natural_interval();
    let (orig_t0, orig_t1) = (orig_ivl.min(), orig_ivl.max());
    let metric = orig_trim.trim_metric_matrix(k, Some(surface))?;
    if let Some((lu, lv, net_eps)) = surface_uv_lipschitz(k, surface, face_domain, &[orig_trim])? {
        let budget_3d =
            (Ivl::from(GAP_SHARE) * Ivl::from(edge_tol) - Ivl::from(2.0) * Ivl::from(net_eps)).lo;
        if positive(budget_3d) {
            let max_l = lu.max(lv).max(1e-12);
            let uv_budget = budget_3d / (2.0 * max_l);
            let mut work_bs = orig_trim.clone();
            let mut uv_moved = 0.0_f64;
            let mut edited = false;
            let max_rounds = work_bs.nurb_ref()?.knots().len();
            for _ in 0..max_rounds {
                k.check_cancelled(OP)?;
                let cur_nurb = work_bs.nurb_ref()?.clone();
                let rational = work_bs.is_rational()?;
                let step = if let Some(res) = cut_one_piece_in(&cur_nurb, rational, 2, metric)? {
                    Some(res)
                } else if work_bs.trim_has_internal_pole(k, Some(surface), PIECE_POLE_TOL)? {
                    clean_non_c0_internal_pole(k, &work_bs, uv_budget, 2, metric, Some(surface))?
                } else {
                    None
                };
                let Some((next_c, step_uv)) = step else {
                    break;
                };
                let next_uv = next_up(uv_moved + step_uv);
                if !within(next_uv, uv_budget) {
                    refusal = Some(Refusal::PieceTooLong(next_up(
                        (Ivl::from(max_l) * Ivl::from(next_uv)
                            + Ivl::from(2.0) * Ivl::from(net_eps))
                        .hi,
                    )));
                    break;
                }
                if let CurveKind::BSpline(nbs) = next_c.kind() {
                    work_bs = nbs.clone();
                    uv_moved = next_uv;
                    edited = true;
                } else {
                    break;
                }
            }
            let (now_s, now_e) = has_coincident_end_cpts(&work_bs);
            if (now_s && !skip[0]) || (now_e && !skip[1]) {
                match trim_coincident_end_pair(
                    k,
                    &work_bs,
                    (uv_budget - uv_moved).max(0.0),
                    2,
                    Some(surface),
                    now_s && !skip[0],
                    now_e && !skip[1],
                )? {
                    EndTrimOutcome::Trimmed(next_c, step_uv) => {
                        if let CurveKind::BSpline(nbs) = next_c.kind() {
                            work_bs = nbs.clone();
                            edited = true;
                        }
                        let _ = step_uv;
                    }
                    EndTrimOutcome::OverBudget(step_uv) => {
                        refusal = Some(Refusal::PieceTooLong(next_up(
                            (Ivl::from(max_l) * Ivl::from(uv_moved + step_uv)
                                + Ivl::from(2.0) * Ivl::from(net_eps))
                            .hi,
                        )));
                    }
                    EndTrimOutcome::None => {}
                }
            }
            if edited {
                let mut reparamed = work_bs.clone();
                let reparam_ok = reparamed
                    .get_or_create_gw_nurb()
                    .and_then(|rn| rn.reparam_to_interval(NurbsInterval::new(orig_t0, orig_t1)))
                    .is_ok()
                    && reparamed.natural_interval() == orig_ivl;
                if reparam_ok {
                    if let Some((lu2, lv2, net_eps2)) =
                        surface_uv_lipschitz(k, surface, face_domain, &[orig_trim, &reparamed])?
                    {
                        let lip = (Ivl::from(lu2) * Ivl::from(lu2)
                            + Ivl::from(lv2) * Ivl::from(lv2))
                        .sqrt();
                        let target_3d = GAP_SHARE * edge_tol;
                        let net2 = Ivl::from(2.0) * Ivl::from(net_eps2);
                        let accept_uv = uv_accept_threshold(lip, net2, target_3d);
                        // the whole trim's bound, also where it refuses: the refusal names it
                        let uv_diff_res = trim_uv_diff_within(orig_trim, &reparamed, accept_uv);
                        if let Ok(uv_diff) = uv_diff_res {
                            let bound_3d = (lip * Ivl::from(uv_diff) + net2).hi;
                            if bound_3d.is_finite() && within(bound_3d, target_3d) {
                                if trim_is_clean(k, &reparamed, surface, face_domain, closed, skip)?
                                {
                                    let early = (accept_uv > 0.0 && uv_diff > 0.0)
                                        .then(|| (orig_trim.clone(), reparamed.clone(), lip, net2));
                                    return Ok((
                                        Some((Curve::from(reparamed), bound_3d, early)),
                                        refusal,
                                    ));
                                }
                            } else if bound_3d.is_finite() {
                                refusal = Some(Refusal::PieceTooLong(bound_3d));
                            }
                        }
                    }
                }
            }
        } else {
            refusal = Some(Refusal::PieceTooLong(next_up(2.0 * net_eps)));
        }
    }
    Ok((None, refusal))
}

fn prepare_clean_degenerate_trim(
    k: &Kernel,
    b: &Brep,
    e: EdgeId,
    holder: EdgeuseId,
    f: FaceId,
) -> Result<TrimCleanupPrep> {
    k.check_cancelled(OP)?;
    let (trim_opt, _) = eu1::uv_trim_curve(b, holder)?;
    let Some(trim_curve) = trim_opt else {
        return Ok(TrimCleanupPrep::Clean);
    };
    let CurveKind::BSpline(orig_trim_ref) = trim_curve.kind() else {
        return Ok(TrimCleanupPrep::Clean);
    };
    let orig_trim = orig_trim_ref.clone();
    let orig_trim = &orig_trim;
    let face_rec = b.face(f)?;
    let face_domain = face_rec.uv_domain;
    let Some(surface) = face_rec.surface.clone() else {
        return Ok(TrimCleanupPrep::Clean);
    };
    let edge_tol = edge::tolerance(b, e)?;
    let ends = edge_ends(k, b, e)?;

    let has_pole = orig_trim.trim_has_internal_pole(k, Some(&surface), PIECE_POLE_TOL)?;
    let (bad_s, bad_e) = has_coincident_end_cpts(orig_trim);
    let skip_s = if bad_s {
        let p0 = orig_trim
            .nurb_ref()?
            .cpts()
            .first()
            .copied()
            .map(to_euclid)
            .unwrap_or_default();
        is_zero_speed_tangent_end(
            orig_trim,
            0,
            EFF_ZERO * (1.0 + p0.max_dimension()),
            Some(&ends),
        )?
    } else {
        false
    };
    let skip_e = if bad_e {
        let pn = orig_trim
            .nurb_ref()?
            .cpts()
            .last()
            .copied()
            .map(to_euclid)
            .unwrap_or_default();
        is_zero_speed_tangent_end(
            orig_trim,
            1,
            EFF_ZERO * (1.0 + pn.max_dimension()),
            Some(&ends),
        )?
    } else {
        false
    };
    let fix_s = bad_s && !skip_s;
    let fix_e = bad_e && !skip_e;
    if !has_pole && !fix_s && !fix_e {
        return Ok(TrimCleanupPrep::Clean);
    }

    let dom = surface.natural_uv_domain_with_nurb(k)?;
    let closed_u = surface
        .is_closed(k, &dom, SurfParamType::U, Some(edge_tol), false)?
        .0;
    let closed_v = surface
        .is_closed(k, &dom, SurfParamType::V, Some(edge_tol), false)?
        .0;

    let mut refusal: Option<Refusal> = None;

    // 1. Exact planar trim projection when the face is a plane.
    if let Some(map) = plane_map(k, &surface, &face_domain)? {
        if let Some(trimmed) = edge::create_trimmed_nurbs_curve(k, b, e)? {
            if let Some(mut planar_c) = planar_trim(&trimmed, &map)? {
                let orig_ivl = orig_trim.natural_interval();
                if let CurveKind::BSpline(pbs) = planar_c.kind_mut() {
                    if let Ok(pn) = pbs.get_or_create_gw_nurb() {
                        let _ = pn.reparam_to_interval(NurbsInterval::new(
                            orig_ivl.min(),
                            orig_ivl.max(),
                        ));
                    }
                }
                if let CurveKind::BSpline(pbs) = planar_c.kind() {
                    if trim_is_clean(
                        k,
                        pbs,
                        &surface,
                        &face_domain,
                        [closed_u, closed_v],
                        [skip_s, skip_e],
                    )? {
                        match face_gaps(k, b, e, &trimmed)? {
                            Ok(gaps) => {
                                if let Some((_, g)) = gaps.iter().find(|(gf, _)| *gf == f) {
                                    return Ok(TrimCleanupPrep::Planar {
                                        curve: Box::new(planar_c),
                                        gap: *g,
                                    });
                                }
                            }
                            Err((gf, g)) => {
                                refusal = Some(Refusal::CutOffFace(gf, g));
                            }
                        }
                    }
                }
            }
        }
    }

    // 2. Direct certified 2D B-spline cleanup (cuts/knot removal/end trim + reparam).
    let (direct, direct_refusal) = prepare_direct_trim_cleanup(
        k,
        orig_trim,
        &surface,
        &face_domain,
        edge_tol,
        [closed_u, closed_v],
        [skip_s, skip_e],
    )?;
    if let Some(direct) = direct {
        Ok(TrimCleanupPrep::Direct(Box::new(direct)))
    } else {
        Ok(TrimCleanupPrep::Refused(direct_refusal.or(refusal)))
    }
}

fn clean_degenerate_trims(
    k: &mut Kernel,
    b: &mut Brep,
    healed: &mut Healed,
    early_trims: &mut Vec<EarlyTrimBound>,
) -> Result<bool> {
    let mut any = false;
    let mut seen_holders: BTreeSet<EdgeuseId> = BTreeSet::new();
    let mut holders: Vec<(EdgeId, EdgeuseId, FaceId)> = Vec::new();
    for e in p1::edges(b, None)? {
        k.check_cancelled(OP)?;
        for eu in edge::edgeuses(b, e, None, None)? {
            let (trim_opt, holder_opt) = eu1::uv_trim_curve(b, eu)?;
            let Some(holder) = holder_opt else {
                continue;
            };
            if !seen_holders.insert(holder) {
                continue;
            }
            let Some(trim_curve) = trim_opt else {
                continue;
            };
            if !matches!(trim_curve.kind(), CurveKind::BSpline(_)) {
                continue;
            }
            let Some(f) = eu1::face(b, holder)? else {
                continue;
            };
            if b.face(f)?.surface.is_none() {
                continue;
            }
            holders.push((e, holder, f));
        }
    }

    let prepped: Vec<TrimCleanupPrep> = if holders.len() >= 8 && !crate::beside::declines(k) {
        let b_ref: &Brep = b;
        if let Some(made) = crate::beside::work_beside(k, holders.len(), |wk, idx| {
            let Some(&(e, holder, f)) = holders.get(idx) else {
                return Ok(TrimCleanupPrep::Clean);
            };
            prepare_clean_degenerate_trim(wk, b_ref, e, holder, f)
        }) {
            let mut out = Vec::with_capacity(holders.len());
            for (res, counted) in made {
                k.work_counters.add_counted(&counted);
                out.push(res?);
            }
            out
        } else {
            let mut out = Vec::with_capacity(holders.len());
            for &(e, holder, f) in &holders {
                out.push(prepare_clean_degenerate_trim(k, b, e, holder, f)?);
            }
            out
        }
    } else {
        let mut out = Vec::with_capacity(holders.len());
        for &(e, holder, f) in &holders {
            out.push(prepare_clean_degenerate_trim(k, b, e, holder, f)?);
        }
        out
    };

    for ((e, holder, f), prep) in holders.into_iter().zip(prepped) {
        k.check_cancelled(OP)?;
        let (replaced_bound, early_refine, refusal) = match prep {
            TrimCleanupPrep::Clean => continue,
            TrimCleanupPrep::Planar { curve, gap } => {
                if install_trim_without_growth(k, b, e, f, holder, *curve, gap)? {
                    (Some(gap), None, None)
                } else {
                    // Rare fallback: planar trim was refused by `install_trim_without_growth`;
                    // run direct cleanup on the original trim identically to serial.
                    let (trim_opt, _) = eu1::uv_trim_curve(b, holder)?;
                    let Some(trim_curve) = trim_opt else {
                        continue;
                    };
                    let CurveKind::BSpline(orig_trim_ref) = trim_curve.kind() else {
                        continue;
                    };
                    let orig_trim = orig_trim_ref.clone();
                    let face_rec = b.face(f)?;
                    let face_domain = face_rec.uv_domain;
                    let Some(surface) = face_rec.surface.clone() else {
                        continue;
                    };
                    let edge_tol = edge::tolerance(b, e)?;
                    let ends = edge_ends(k, b, e)?;
                    let (bad_s, bad_e) = has_coincident_end_cpts(&orig_trim);
                    let skip_s = if bad_s {
                        let p0 = orig_trim
                            .nurb_ref()?
                            .cpts()
                            .first()
                            .copied()
                            .map(to_euclid)
                            .unwrap_or_default();
                        is_zero_speed_tangent_end(
                            &orig_trim,
                            0,
                            EFF_ZERO * (1.0 + p0.max_dimension()),
                            Some(&ends),
                        )?
                    } else {
                        false
                    };
                    let skip_e = if bad_e {
                        let pn = orig_trim
                            .nurb_ref()?
                            .cpts()
                            .last()
                            .copied()
                            .map(to_euclid)
                            .unwrap_or_default();
                        is_zero_speed_tangent_end(
                            &orig_trim,
                            1,
                            EFF_ZERO * (1.0 + pn.max_dimension()),
                            Some(&ends),
                        )?
                    } else {
                        false
                    };
                    let dom = surface.natural_uv_domain_with_nurb(k)?;
                    let closed_u = surface
                        .is_closed(k, &dom, SurfParamType::U, Some(edge_tol), false)?
                        .0;
                    let closed_v = surface
                        .is_closed(k, &dom, SurfParamType::V, Some(edge_tol), false)?
                        .0;
                    let (direct, dr) = prepare_direct_trim_cleanup(
                        k,
                        &orig_trim,
                        &surface,
                        &face_domain,
                        edge_tol,
                        [closed_u, closed_v],
                        [skip_s, skip_e],
                    )?;
                    if let Some((dc, db, de)) = direct {
                        if install_trim_without_growth(k, b, e, f, holder, dc, 0.0)? {
                            (Some(db), de, None)
                        } else {
                            (None, None, dr)
                        }
                    } else {
                        (None, None, dr)
                    }
                }
            }
            TrimCleanupPrep::Direct(direct) => {
                let (curve, bound_3d, early_refine) = *direct;
                if install_trim_without_growth(k, b, e, f, holder, curve, 0.0)? {
                    (Some(bound_3d), early_refine, None)
                } else {
                    (None, None, None)
                }
            }
            TrimCleanupPrep::Refused(r) => (None, None, r),
        };
        if let Some(bound) = replaced_bound {
            let idx = healed.cut_pieces.len();
            healed.cut_pieces.push((e, bound));
            if let Some((orig_trim, reparamed, lip, net2)) = early_refine {
                early_trims.push(EarlyTrimBound {
                    cut_piece_idx: idx,
                    coarse_bound_3d: bound,
                    orig_trim,
                    reparamed,
                    lip,
                    net2,
                });
            }
            any = true;
        } else if !healed.refused_edges.iter().any(|(re, _)| *re == e) {
            healed
                .refused_edges
                .push((e, refusal.unwrap_or(Refusal::NotEnclosed)));
        }
    }
    Ok(any)
}

/// Refines only those early-accepted direct UV trim bounds whose coarse pass-1 upper bound
/// strictly exceeds the running `floor_bound` of all other certified edits, guaranteeing the
/// exact bit-for-bit same maximum `largest_bound` as full refinement on every trim while
/// avoiding 4,096-cell subdivision on trims proved strictly below the maximum.
fn refine_early_trim_bounds(
    k: &Kernel,
    healed: &mut Healed,
    mut early_trims: Vec<EarlyTrimBound>,
) -> Result<()> {
    if early_trims.is_empty() {
        return Ok(());
    }
    let early_indices: BTreeSet<usize> = early_trims.iter().map(|t| t.cut_piece_idx).collect();
    let mut floor_bound = healed
        .squeezed
        .iter()
        .map(|s| s.bound)
        .chain(healed.collapsed.iter().map(|(_, d)| *d))
        .chain(healed.folded_hairpins.iter().map(|(_, d)| *d))
        .chain(
            healed
                .cut_pieces
                .iter()
                .enumerate()
                .filter(|(i, _)| !early_indices.contains(i))
                .map(|(_, (_, d))| *d),
        )
        .chain(std::iter::once(healed.largest_partial_bound))
        .fold(0.0_f64, f64::max);
    early_trims.sort_by(|a, b| b.coarse_bound_3d.total_cmp(&a.coarse_bound_3d));
    for et in early_trims {
        k.check_cancelled(OP)?;
        if et.coarse_bound_3d <= floor_bound {
            break;
        }
        let accept_uv = uv_accept_threshold(et.lip, et.net2, floor_bound);
        if let Ok(uv_diff) = trim_uv_diff_within(&et.orig_trim, &et.reparamed, accept_uv) {
            let refined_3d = (et.lip * Ivl::from(uv_diff) + et.net2).hi;
            if refined_3d.is_finite() {
                if let Some(slot) = healed.cut_pieces.get_mut(et.cut_piece_idx) {
                    slot.1 = refined_3d;
                }
                floor_bound = floor_bound.max(refined_3d);
            }
        }
    }
    Ok(())
}

/// Cuts the pieces of no length out of each edge's B-spline or ellipse curve ([`cut_one_piece`])
/// and cleans degenerate 2D UV trims when the certified bound of what the edit moves is within
/// the edge's tolerance, then makes the edge's trims again from the new curve. Run inside an edit.
///
/// # Errors
///
/// Those of the bounds, the curve replacement and the trims' remaking.
pub fn cut_degenerate_pieces(
    k: &mut Kernel,
    b: &mut Brep,
    env: &mut NotifyEnv<'_>,
    healed: &mut Healed,
) -> Result<bool> {
    let mut early_trims = Vec::new();
    let any = cut_degenerate_pieces_with_early(k, b, env, healed, &mut early_trims)?;
    refine_early_trim_bounds(k, healed, early_trims)?;
    Ok(any)
}

fn cut_degenerate_pieces_with_early(
    k: &mut Kernel,
    b: &mut Brep,
    env: &mut NotifyEnv<'_>,
    healed: &mut Healed,
    early_trims: &mut Vec<EarlyTrimBound>,
) -> Result<bool> {
    enum EdgeCutPrep {
        Skip,
        Ellipse(EllipsePrep),
        BSpline(Box<BSplineCutPrep>),
    }
    struct BSplineCutPrep {
        tol: f64,
        knots: usize,
        orig_ends: EdgeEnds,
        orig_end_pts: Option<(Point3, Point3)>,
        first: std::result::Result<Option<CertifiedCut>, Refusal>,
    }

    let edges = p1::edges(b, None)?;
    let prep_edge = |wk: &Kernel, b_ref: &Brep, e: EdgeId| -> Result<EdgeCutPrep> {
        wk.check_cancelled(OP)?;
        match curve_of(b_ref, e)?.kind() {
            CurveKind::Ellipse(_) => Ok(EdgeCutPrep::Ellipse(prepare_clean_ellipse_edge(
                wk, b_ref, e,
            )?)),
            CurveKind::BSpline(s) => {
                let knots = s.nurb_ref()?.knots().len();
                if knots == 0 {
                    return Ok(EdgeCutPrep::Skip);
                }
                let tol = edge::tolerance(b_ref, e)?;
                let orig_ends = edge_ends(wk, b_ref, e)?;
                let pw = s.nurb_ref()?.cpts();
                let orig_end_pts = match (pw.first(), pw.last()) {
                    (Some(&a), Some(&z)) => Some((to_euclid(a), to_euclid(z))),
                    _ => None,
                };
                let first = next_certified_cut(wk, b_ref, e, tol, 0.0, &orig_ends, orig_end_pts)?;
                Ok(EdgeCutPrep::BSpline(Box::new(BSplineCutPrep {
                    tol,
                    knots,
                    orig_ends,
                    orig_end_pts,
                    first,
                })))
            }
            _ => Ok(EdgeCutPrep::Skip),
        }
    };

    let prepped: Vec<EdgeCutPrep> = if edges.len() >= 8 && !crate::beside::declines(k) {
        let b_ref: &Brep = b;
        if let Some(made) = crate::beside::work_beside(k, edges.len(), |wk, idx| {
            let Some(&e) = edges.get(idx) else {
                return Ok(EdgeCutPrep::Skip);
            };
            prep_edge(wk, b_ref, e)
        }) {
            let mut out = Vec::with_capacity(edges.len());
            for (res, counted) in made {
                k.work_counters.add_counted(&counted);
                out.push(res?);
            }
            out
        } else {
            let mut out = Vec::with_capacity(edges.len());
            for &e in &edges {
                out.push(prep_edge(k, b, e)?);
            }
            out
        }
    } else {
        let mut out = Vec::with_capacity(edges.len());
        for &e in &edges {
            out.push(prep_edge(k, b, e)?);
        }
        out
    };

    let mut any = false;
    for (e, prep) in edges.into_iter().zip(prepped) {
        k.check_cancelled(OP)?;
        match prep {
            EdgeCutPrep::Skip => {}
            EdgeCutPrep::Ellipse(ep) => {
                if apply_clean_ellipse_edge(k, b, e, ep, env, healed)? {
                    any = true;
                }
            }
            EdgeCutPrep::BSpline(bs) => {
                let BSplineCutPrep {
                    tol,
                    knots,
                    orig_ends,
                    orig_end_pts,
                    first,
                } = *bs;
                let first = match first {
                    Ok(Some(first)) => first,
                    Ok(None) => continue,
                    Err(why) => {
                        healed.refused_edges.push((e, why));
                        continue;
                    }
                };
                let check_faces = affected_faces(b, &[e], &[])?;
                match try_certified_edit(
                    k,
                    b,
                    env,
                    EditCheckScope {
                        watched_edges: &[e],
                        extra_vertices: &[],
                        check_faces: &check_faces,
                        check_edges: &[e],
                        cut: true,
                    },
                    |k, b, env| {
                        let CertifiedCut {
                            curve: first_c,
                            mut gaps,
                            mut moved,
                        } = first;
                        edge::replace_3d_curve(b, e, Some(first_c), env)?;
                        let mut follow_up_refusal = None;
                        for _ in 1..knots {
                            match next_certified_cut(k, b, e, tol, moved, &orig_ends, orig_end_pts)?
                            {
                                Ok(Some(CertifiedCut {
                                    curve: c,
                                    gaps: cut_gaps,
                                    moved: total,
                                })) => {
                                    edge::replace_3d_curve(b, e, Some(c), env)?;
                                    gaps = cut_gaps;
                                    moved = total;
                                }
                                Ok(None) => break,
                                Err(why) => {
                                    follow_up_refusal = Some(why);
                                    break;
                                }
                            }
                        }
                        if let Err(why) = try_remake_trims(k, b, e, &gaps, true)? {
                            return Ok(Err(why));
                        }
                        Ok(Ok((moved, follow_up_refusal)))
                    },
                )? {
                    Ok((moved, follow_up_refusal)) => {
                        healed.cut_pieces.push((e, moved));
                        if let Some(why) = follow_up_refusal {
                            healed.refused_edges.push((e, why));
                        }
                        any = true;
                    }
                    Err(why) => {
                        healed.refused_edges.push((e, why));
                    }
                }
            }
        }
    }
    if clean_degenerate_trims(k, b, healed, early_trims)? {
        any = true;
    }
    Ok(any)
}

/// Both heals, in turn, until neither changes anything: short edges squeezed, then the
/// two-edge faces that leaves collapsed (each collapse can leave another edge short).
/// Finally, tighten over-wide edge and vertex tolerances to certified bounds on the
/// surviving geometry. Run inside an edit.
///
/// # Errors
///
/// As [`collapse_short_edges`] and [`collapse_coincident_two_edge_faces`].
pub fn heal_short_edges_and_slivers(
    k: &mut Kernel,
    b: &mut Brep,
    env: &mut NotifyEnv<'_>,
) -> Result<Healed> {
    let mut healed = Healed::default();
    let mut early_trims = Vec::new();
    cut_degenerate_pieces_with_early(k, b, env, &mut healed, &mut early_trims)?;
    let targets = squeeze_targets(k, b)?;
    let rounds = p1::faces(b, None)?.len().saturating_add(1);
    for _ in 0..rounds {
        let squeezed = collapse_short_edges(k, b, env, &targets, &mut healed)?;
        healed.refused_faces.clear();
        let collapsed = collapse_coincident_two_edge_faces(k, b, env, &mut healed)?;
        let folded_coincident =
            super::coincident_edges::heal_coincident_hairpins(k, b, env, &mut healed)?;
        let folded_partial =
            super::partial_coincidence::heal_partial_coincidence_and_loops(k, b, env, &mut healed)?;
        let folded = folded_coincident || folded_partial;
        if folded {
            healed.refused_faces.retain(|(f, _)| b.face(*f).is_ok());
        }
        if !squeezed && !collapsed && !folded {
            break;
        }
    }
    super::coincident_edges::rebuild_degenerate_trims_on_valid_edges(k, b, env, &mut healed)?;
    refine_early_trim_bounds(k, &mut healed, early_trims)?;
    let edges = b.edge_list().to_vec();
    let tightened = super::bad_gaps::tighten_wide_tolerances(k, b, edges)?;
    (healed.tightened_edges, healed.tightened_vertices) = (tightened.edges, tightened.vertices);
    healed.tightened_tolerances = tightened.body;
    Ok(healed)
}

#[cfg(test)]
mod tests {
    use super::{multiplicities, multiplicity, multiplicity_in, root};

    /// The table gives every knot's multiplicity and last copy as the scan of the whole vector
    /// does: clamped and repeated knots, signed zeros, a NaN, and an unsorted vector.
    #[test]
    fn the_multiplicity_table_reads_as_the_scan() {
        let vectors: [&[f64]; 6] = [
            &[],
            &[0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 2.0, 3.0, 3.0, 3.0, 3.0],
            &[-0.0, 0.0, 0.0, 0.5, 1.0, 1.0, -0.0],
            &[0.0, f64::NAN, 1.0, f64::NAN, 1.0],
            &[2.0, 1.0, 2.0, 0.0, 1.0, 2.0],
            &[5.0],
        ];
        for u in vectors {
            let table = multiplicities(u);
            for i in 0..u.len() + 2 {
                assert_eq!(
                    multiplicity_in(&table, i),
                    multiplicity(u, i),
                    "{u:?} at {i}"
                );
            }
        }
    }

    #[test]
    fn cpoint_euclid_maps_2d_noz_to_zero_and_keeps_bounds_finite() {
        use super::{cpoint_euclid, piece_deviation_bound};
        use crate::nurbs::math::{CPoint, NOW, NOZ};

        let rat_2d = CPoint {
            x: 1.5,
            y: -0.5,
            z: NOZ,
            w: 0.5,
        };
        let p_rat = cpoint_euclid(&rat_2d);
        assert!(p_rat.x.is_finite() && p_rat.y.is_finite());
        assert_eq!(p_rat.z, 0.0);
        assert!((p_rat.x - 3.0).abs() < 1e-12);
        assert!((p_rat.y + 1.0).abs() < 1e-12);

        let poly_2d = CPoint {
            x: 2.0,
            y: 4.0,
            z: NOZ,
            w: NOW,
        };
        let p_poly = cpoint_euclid(&poly_2d);
        assert_eq!(p_poly.z, 0.0);

        let piece = [
            rat_2d,
            CPoint {
                x: 1.5 + 1e-8,
                y: -0.5,
                z: NOZ,
                w: 0.5,
            },
        ];
        let bound = piece_deviation_bound(&piece, p_rat, true).unwrap();
        assert!(bound.is_finite() && bound >= 0.0);
    }

    /// A cluster joined as a chain (each vertex's parent the one before) is walked once: after
    /// one root lookup every vertex on the walk points at the root, which is unchanged.
    #[test]
    fn a_root_lookup_compresses_the_chain_it_walks() {
        let n: usize = 1000;
        let mut parent: Vec<usize> = (0..n).map(|i| i.saturating_sub(1)).collect();
        assert_eq!(root(&mut parent, n - 1), 0);
        assert!(
            parent.iter().all(|&q| q == 0),
            "every vertex walked points at the root"
        );
        // a lookup off the forest is its own root, and changes nothing
        assert_eq!(root(&mut parent, n + 5), n + 5);
        let mut forest = vec![0, 0, 2, 2, 3];
        assert_eq!(root(&mut forest, 4), 2);
        assert_eq!(forest, vec![0, 0, 2, 2, 2]);
    }

    #[test]
    fn local_heal_rejection_restores_the_body_and_keeps_the_index_usable() {
        use super::*;
        use crate::primitive::api_primitives::create_box;

        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Point3::ZERO, 10.0, 10.0, 10.0).unwrap();
        let e = b.edge_list()[0];
        let v = edge::start_end_vertices(&b, e).unwrap().0.unwrap();
        let faces = affected_faces(&b, &[e], &[v]).unwrap();
        let index = LocalIndex::default();
        let value = |b: &Brep| format!("{:?}", b.snapshot().unwrap());
        let before = value(&b);

        // Moving an endpoint off its incident curves must fail the same local tests
        // with a fresh index and with one reused after the rollback.
        for _ in 0..2 {
            let kept = try_non_regressing_local(&mut k, &mut b, &index, &faces, &[e], |b| {
                b.vertex_mut(v)?.point += Vec3::new(1.0, 0.0, 0.0);
                reset_vertex_gap_caches(b, v)
            })
            .unwrap();
            assert!(!kept);
            assert_eq!(value(&b), before);
        }
        assert!(
            try_non_regressing_local(&mut k, &mut b, &index, &faces, &[e], |_| Ok(())).unwrap()
        );
    }

    #[test]
    fn try_certified_edit_rolls_back_tolerance_growth_and_check_regression() {
        use super::*;
        use crate::primitive::api_primitives::create_box;
        use crate::topology::brep::p3::edit_brep;
        use crate::topology::brep::validation::{check_brep, CheckLevel};

        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Point3::ZERO, 10.0, 10.0, 10.0).unwrap();
        let e0 = b.edge_list()[0];
        let v0 = edge::start_end_vertices(&b, e0).unwrap().0.unwrap();
        let orig_tol = edge::tolerance(&b, e0).unwrap();
        let orig_pt = vertex::point(&b, v0).unwrap();
        let faces = affected_faces(&b, &[e0], &[v0]).unwrap();

        edit_brep(&mut k, &mut b, |k, b, scope| {
            // 1. Tolerance growth triggers TrimWouldGrow and rolls back.
            let res = try_certified_edit(
                k,
                b,
                scope.env,
                EditCheckScope {
                    watched_edges: &[e0],
                    extra_vertices: &[v0],
                    check_faces: &faces,
                    check_edges: &[e0],
                    cut: false,
                },
                |_k, b, _env| {
                    b.edge_mut(e0)?.tolerance = orig_tol * 2.0;
                    Ok(Ok(()))
                },
            )?;
            assert_eq!(res, Err(Refusal::TrimWouldGrow { cut: false }));
            assert_eq!(edge::tolerance(b, e0)?, orig_tol);

            // 2. Geometry break triggers CheckRegressed and rolls back.
            let res = try_certified_edit(
                k,
                b,
                scope.env,
                EditCheckScope {
                    watched_edges: &[e0],
                    extra_vertices: &[v0],
                    check_faces: &faces,
                    check_edges: &[e0],
                    cut: false,
                },
                |_k, b, _env| {
                    b.vertex_mut(v0)?.point = orig_pt + Vec3::new(1.0, 0.0, 0.0);
                    Ok(Ok(()))
                },
            )?;
            assert_eq!(res, Err(Refusal::CheckRegressed { cut: false }));
            assert_eq!(vertex::point(b, v0)?, orig_pt);

            // 3. Out-of-domain UV trim (#70/#71/#72) triggers CheckRegressed and rolls back.
            let eu0 = b.edge(e0)?.edgeuses[0];
            let res = try_certified_edit(
                k,
                b,
                scope.env,
                EditCheckScope {
                    watched_edges: &[e0],
                    extra_vertices: &[v0],
                    check_faces: &faces,
                    check_edges: &[e0],
                    cut: false,
                },
                |_k, b, _env| {
                    let bad_nurb = Nurbs::new(
                        vec![
                            CPoint {
                                x: 1000.0,
                                y: 1000.0,
                                z: NOZ,
                                w: NOW,
                            },
                            CPoint {
                                x: 1001.0,
                                y: 1000.0,
                                z: NOZ,
                                w: NOW,
                            },
                        ],
                        1,
                        vec![0.0, 0.0, 1.0, 1.0],
                    )?;
                    let trim = Curve::from(BSplineCurve::from_nurb(bad_nurb, 2, false));
                    eu1::delete_uv_trim_curve(b, eu0)?;
                    eu1::set_uv_trim_curve(
                        b,
                        eu0,
                        eu1::UvTrimCurveArg::New(Box::new(trim)),
                        0.0,
                        true,
                        None,
                    )?;
                    Ok(Ok(()))
                },
            )?;
            assert_eq!(res, Err(Refusal::CheckRegressed { cut: false }));
            Ok(())
        })
        .unwrap();

        let check = check_brep(&mut k, &mut b, CheckLevel::Level2).unwrap();
        assert!(check.is_valid());
    }

    #[test]
    fn collapse_short_edge_into_preserves_unmoved_survivor_neighbours() {
        use super::*;
        use crate::primitive::api_primitives::create_box;
        use crate::topology::brep::p3::edit_brep;
        use crate::topology::brep::validation::{check_brep, CheckLevel};

        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Point3::ZERO, 2e-4, 10.0, 10.0).unwrap();
        let e0 = b
            .edge_list()
            .iter()
            .copied()
            .find(|&e| {
                edge::start_end_vertices(&b, e).is_ok_and(|(s, t)| {
                    if let (Some(vs), Some(vt)) = (s, t) {
                        vs != vt
                            && vertex::point(&b, vs)
                                .unwrap()
                                .distance(vertex::point(&b, vt).unwrap())
                                < 1e-3
                    } else {
                        false
                    }
                })
            })
            .unwrap();
        let (Some(v), Some(w)) = edge::start_end_vertices(&b, e0).unwrap() else {
            panic!("expected open edge");
        };
        let pv = vertex::point(&b, v).unwrap();
        let n_v = vertex::edges(&b, v, None)
            .unwrap()
            .into_iter()
            .find(|&n| n != e0)
            .unwrap();
        let n_v_interval_before = edge::interval(&b, n_v).unwrap();

        for e in b.edge_list().to_vec() {
            b.edge_mut(e).unwrap().tolerance = 1e-3;
        }
        b.vertex_mut(v).unwrap().tolerance = 1e-3;
        b.vertex_mut(w).unwrap().tolerance = 1e-3;
        let check_before = check_brep(&mut k, &mut b, CheckLevel::Level2).unwrap();

        let squeezed = edit_brep(&mut k, &mut b, |k, b, scope| {
            collapse_short_edge_into(k, b, scope.env, e0, v, w, pv, false)
        })
        .unwrap()
        .unwrap();

        assert_eq!(squeezed.survivor, v);
        assert_eq!(squeezed.removed, w);
        assert_eq!(squeezed.moved, 0.0);
        assert!(!squeezed.re_ended.iter().any(|(id, _)| *id == n_v));
        assert_eq!(edge::interval(&b, n_v).unwrap(), n_v_interval_before);
        let check_after = check_brep(&mut k, &mut b, CheckLevel::Level2).unwrap();
        assert_eq!(check_after.failures_beyond(&check_before), vec![]);
    }

    /// solidcraft#31383: the observers hear of a squeeze that is kept, and nothing of one refused
    /// after it ran (here the second short edge of a face, which would leave it two edges), whose
    /// vertex and edge the rollback restores.
    #[test]
    fn a_squeeze_refused_after_it_ran_notifies_no_observer() {
        use super::*;
        use crate::geom::attribute::{AttributeStore, ObjectKey};
        use crate::geom::object::ObjectRef;
        use crate::primitive::api_primitives::create_box;
        use crate::topology::edge::notification_test_support as callbacks;
        use crate::topology::topology::NotifyRecords;

        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Point3::ZERO, 2e-4, 10.0, 10.0).unwrap();
        for e in b.edge_list().to_vec() {
            b.edge_mut(e).unwrap().tolerance = 1e-3;
        }
        for v in b.vertex_list().to_vec() {
            b.vertex_mut(v).unwrap().tolerance = 1e-3;
        }
        let short = |b: &Brep, e: EdgeId| {
            let (Some(v), Some(w)) = edge::start_end_vertices(b, e).unwrap() else {
                return None;
            };
            let (p, q) = (vertex::point(b, v).unwrap(), vertex::point(b, w).unwrap());
            (p.distance(q) < 1e-3).then_some((e, v, w))
        };
        let key_of = |e: EntityRef| {
            let (type_code, index) = match e {
                EntityRef::Brep(v) => (1, v.index()),
                EntityRef::Region(v) => (2, v.index()),
                EntityRef::Shell(v) => (3, v.index()),
                EntityRef::Face(v) => (4, v.index()),
                EntityRef::Faceuse(v) => (5, v.index()),
                EntityRef::Loop(v) => (6, v.index()),
                EntityRef::Loopuse(v) => (7, v.index()),
                EntityRef::Edge(v) => (8, v.index()),
                EntityRef::Edgeuse(v) => (9, v.index()),
                EntityRef::Vertex(v) => (10, v.index()),
                EntityRef::Vertexuse(v) => (11, v.index()),
            };
            ObjectRef {
                type_code,
                key: ObjectKey((type_code as u64) << 32 | u64::from(index)),
            }
        };
        let mut context = Context::default();
        let events = callbacks::install(&mut context);
        let (mut records, mut attributes) = (NotifyRecords::new(), AttributeStore::default());
        let mut env = NotifyEnv {
            records: &mut records,
            attributes: &mut attributes,
            context: Some(&mut context),
            key_of: &key_of,
        };
        b.set_editing_enabled(true);

        let (e, v, w) = b.edge_list().iter().find_map(|&e| short(&b, e)).unwrap();
        let face = affected_faces(&b, &[e], &[]).unwrap()[0];
        let kept = collapse_short_edge_onto(&mut k, &mut b, &mut env, e, v).unwrap();
        assert!(kept.is_ok(), "{kept:?}");
        let told = std::mem::take(&mut *events.lock().unwrap());
        let gone = [EntityRef::Edge(e), EntityRef::Vertex(w)].map(key_of);
        for entity in gone {
            assert!(
                told.iter().any(|t| t.caller == entity),
                "{entity:?} is told"
            );
        }

        let other = b.edge_list().iter().find_map(|&e| {
            short(&b, e).filter(|_| becomes_two_edge_face(&b, e, face).unwrap_or(false))
        });
        let (e, v, w) = other.expect("the face's other short edge");
        let edges = b.edge_list().to_vec();
        for survivor in [v, w] {
            let refused = collapse_short_edge_onto(&mut k, &mut b, &mut env, e, survivor).unwrap();
            assert_eq!(refused.err(), Some(Refusal::CheckRegressed { cut: false }));
            assert_eq!(b.edge_list(), edges, "the edge is back");
            let told = events.lock().unwrap().len();
            assert_eq!(told, 0, "a refused squeeze reached observers");
        }
    }

    #[test]
    fn standalone_collapse_short_edge_does_not_leave_unchecked_two_edge_face() {
        use super::*;
        use crate::primitive::api_primitives::create_box;
        use crate::topology::brep::p3::edit_brep;
        use crate::topology::brep::validation::{check_brep, CheckLevel};

        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Point3::ZERO, 2e-4, 10.0, 10.0).unwrap();
        for e in b.edge_list().to_vec() {
            b.edge_mut(e).unwrap().tolerance = 1e-3;
        }
        for v in b.vertex_list().to_vec() {
            b.vertex_mut(v).unwrap().tolerance = 1e-3;
        }
        let is_short_x = |b: &Brep, e: EdgeId| {
            edge::start_end_vertices(b, e).is_ok_and(|(s, t)| {
                if let (Some(vs), Some(vt)) = (s, t) {
                    let ps = vertex::point(b, vs).unwrap();
                    let pt = vertex::point(b, vt).unwrap();
                    ps.distance(pt) < 1e-3
                } else {
                    false
                }
            })
        };
        let e0 = b
            .edge_list()
            .iter()
            .copied()
            .find(|&e| is_short_x(&b, e))
            .unwrap();
        let face_of_e0 = affected_faces(&b, &[e0], &[]).unwrap()[0];
        // First squeeze turns `face_of_e0` from a 4-edge quad into a 3-edge triangle.
        edit_brep(&mut k, &mut b, |k, b, scope| {
            collapse_short_edge(k, b, scope.env, e0, None)
        })
        .unwrap()
        .unwrap();
        let e1 = affected_faces(&b, b.edge_list(), &[])
            .ok()
            .and_then(|_| {
                b.edge_list().iter().copied().find(|&e| {
                    is_short_x(&b, e) && becomes_two_edge_face(&b, e, face_of_e0).unwrap_or(false)
                })
            })
            .expect("expected opposite short edge on triangle face");
        let check_before = check_brep(&mut k, &mut b, CheckLevel::Level2).unwrap();
        let res = edit_brep(&mut k, &mut b, |k, b, scope| {
            collapse_short_edge(k, b, scope.env, e1, None)
        })
        .unwrap();
        assert!(
            matches!(res, Err(Refusal::CheckRegressed { cut: false })),
            "expected standalone collapse on triangle face to check/refuse zero-area two-edge face, got {res:?}"
        );
        let check_after = check_brep(&mut k, &mut b, CheckLevel::Level2).unwrap();
        assert_eq!(check_after.failures_beyond(&check_before), vec![]);
    }

    #[test]
    fn cone_face_gap_bound_declines_near_full_turn_and_encloses_simple_knots() {
        use super::*;
        use crate::primitive::api_primitives::create_cylinder;

        let mut k = Kernel::default();
        let b_full = create_cylinder(&mut k, Point3::ZERO, 5.0, 4.0).unwrap();
        let cyl_face = b_full
            .face_list()
            .iter()
            .copied()
            .find(|&f| {
                matches!(
                    b_full.face(f).unwrap().surface.as_ref().map(Surface::kind),
                    Some(SurfaceKind::Cone(_))
                )
            })
            .unwrap();
        let face_edge = crate::topology::face::p4::edges(&b_full, cyl_face, None, false, None)
            .unwrap()
            .into_iter()
            .find(|&e| {
                matches!(
                    b_full.edge(e).unwrap().curve.as_ref().map(Curve::kind),
                    Some(CurveKind::Ellipse(_))
                )
            })
            .unwrap();
        let edge_curve = edge::create_trimmed_nurbs_curve(&k, &b_full, face_edge)
            .unwrap()
            .unwrap();
        let CurveKind::BSpline(bs) = edge_curve.kind() else {
            panic!("expected bspline");
        };
        let ivl = bs.natural_interval();
        assert!(
            cone_face_gap_bound(&k, &b_full, cyl_face, bs, [ivl.min(), ivl.max()])
                .unwrap()
                .is_some()
        );

        // Simple interior knot insertion on rational circle must also produce a finite bound.
        let mid_u = 0.5 * (ivl.min() + ivl.max());
        let inserted_nurb = bs.nurb_ref().unwrap().insert_knot(mid_u, 1).unwrap();
        let inserted = BSplineCurve::from_nurb(inserted_nurb, 3, false);
        let bnd = cone_face_gap_bound(&k, &b_full, cyl_face, &inserted, [ivl.min(), ivl.max()])
            .unwrap()
            .expect("simple knot span should certify");
        assert!((0.0..1e-9).contains(&bnd), "got {bnd:e}");

        // A cylinder sweep [0, 359.9999995] deg must decline the full-turn fast path.
        let (mut b_part, map) =
            crate::topology::brep::p3::brep_copy_mapped(&mut k, &b_full).unwrap();
        let Some(EntityRef::Face(part_face)) = map.get_at(Some(EntityRef::Face(cyl_face))).unwrap()
        else {
            panic!("mapped cyl face");
        };
        let cyl_surf = b_part
            .face(part_face)
            .unwrap()
            .surface
            .as_ref()
            .unwrap()
            .clone();
        if let SurfaceKind::Cone(c) = cyl_surf.kind() {
            let p_lo = c
                .convert_uv_from_step_to_nurbs(&k, Point2::new(0.0, 0.0))
                .unwrap();
            let p_hi = c
                .convert_uv_from_step_to_nurbs(&k, Point2::new(359.9999995, 4.0))
                .unwrap();
            let dom = Extent2d::from_bounds(
                p_lo.x.min(p_hi.x),
                p_lo.y.min(p_hi.y),
                p_lo.x.max(p_hi.x),
                p_lo.y.max(p_hi.y),
            );
            b_part.face_mut(part_face).unwrap().uv_domain = dom;
        }
        assert!(
            cone_face_gap_bound(&k, &b_part, part_face, bs, [ivl.min(), ivl.max()])
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn ellipse_quadric_bound_detects_displaced_interior_and_interior_uv_shift() {
        use super::*;
        use crate::curve::ellipse::Ellipse;
        use crate::geom::axis2_placement::Axis2Placement;

        let k = Kernel::default();
        let pl = Axis2Placement::new(Point3::ZERO, Vec3::X, Vec3::Y);
        let deg_ivl = Extent1d::from_min_max(0.0, 360.0);
        let el = Ellipse::create_canonical_circle(&k, &pl, 5.0, Some(&deg_ivl), None).unwrap();
        let nurb = el.base().nurb_ref().unwrap();
        let mut cpts = nurb.cpts().to_vec();
        cpts[1].x += 0.25;
        let displaced = Nurbs::new(cpts, nurb.degree(), nurb.knots().to_vec()).unwrap();
        let ivl = [
            displaced.knots()[displaced.degree()],
            displaced.knots()[displaced.cpts().len()],
        ];
        let (d_out, sweep, _) = ellipse_curve_to_analytic_bound(
            &k,
            &displaced,
            ivl,
            Point3::ZERO,
            Vec3::X,
            Vec3::Y,
            5.0,
            5.0,
        )
        .unwrap()
        .expect("should certify displaced circle distance");
        assert!(
            d_out > 0.1,
            "expected displaced interior > 0.1, got {d_out}"
        );
        assert!(sweep.lo.abs().max(sweep.hi.abs()) > std::f64::consts::PI);

        // Two-span interior UV shift counterexample: [0, 1/8] and [1/4, 3/8] stay constant
        // while the coarse polyline is piecewise linear (`|1.0 - 1.5| = 0.5` at `t = 3/8`).
        let p0 = CPoint {
            x: 0.0,
            y: 0.0,
            z: NOZ,
            w: NOW,
        };
        let p1 = CPoint {
            x: 0.0,
            y: 0.0,
            z: NOZ,
            w: NOW,
        };
        let p2 = CPoint {
            x: 1.0,
            y: 0.0,
            z: NOZ,
            w: NOW,
        };
        let p3 = CPoint {
            x: 1.0,
            y: 0.0,
            z: NOZ,
            w: NOW,
        };
        let p4 = CPoint {
            x: 2.0,
            y: 0.0,
            z: NOZ,
            w: NOW,
        };
        let orig_nurb = Nurbs::new(
            vec![p0, p1, p2, p3, p4],
            1,
            vec![0.0, 0.0, 0.125, 0.25, 0.375, 0.5, 0.5],
        )
        .unwrap();
        let edited_nurb = Nurbs::new(vec![p0, p2, p4], 1, vec![0.0, 0.0, 0.25, 0.5, 0.5]).unwrap();
        let orig_bs = BSplineCurve::from_nurb(orig_nurb, 2, false);
        let edit_bs = BSplineCurve::from_nurb(edited_nurb, 2, false);
        let diff = bounds::curves(
            &Curve::from(orig_bs),
            [0.0, 0.5],
            &Curve::from(edit_bs),
            [0.0, 0.5],
        )
        .unwrap();
        assert!(
            diff >= 0.5 - 1e-12,
            "interior shift at t=3/8 is 0.5: got {diff}"
        );

        // Coincident start CPs with tiny budget must yield OverBudget rather than None.
        let bad_nurb = Nurbs::new(
            vec![
                CPoint {
                    x: 0.0,
                    y: 0.0,
                    z: 0.0,
                    w: NOW,
                },
                CPoint {
                    x: 0.0,
                    y: 0.0,
                    z: 0.0,
                    w: NOW,
                },
                CPoint {
                    x: 5.0,
                    y: 0.0,
                    z: 0.0,
                    w: NOW,
                },
                CPoint {
                    x: 10.0,
                    y: 0.0,
                    z: 0.0,
                    w: NOW,
                },
            ],
            3,
            vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
        )
        .unwrap();
        let bad_bs = BSplineCurve::from_nurb(bad_nurb, 3, false);
        let out = trim_coincident_end_pair(&k, &bad_bs, 1e-14, 3, None, true, false).unwrap();
        assert!(
            matches!(out, EndTrimOutcome::OverBudget(b) if b > 1e-14),
            "expected OverBudget(> 1e-14), got {}",
            match out {
                EndTrimOutcome::OverBudget(b) => format!("OverBudget({b:e})"),
                EndTrimOutcome::Trimmed(_, b) => format!("Trimmed({b:e})"),
                EndTrimOutcome::None => "None".to_string(),
            }
        );
    }

    /// A sphere sector of 90 degrees: its two flat half disks and its lune are each bounded by
    /// two edges between the poles. Every edge gets one tolerance, so no face is refused for
    /// growing a tolerance. The faces with the edges the collapse keeps and removes.
    fn sector_with_two_edge_faces() -> (
        crate::kernel::Kernel,
        crate::topology::Brep,
        Vec<(
            crate::topology::FaceId,
            crate::topology::EdgeId,
            crate::topology::EdgeId,
        )>,
    ) {
        use super::*;
        let mut k = Kernel::default();
        let mut b = crate::primitive::api_primitives::create_partial_sphere(
            &mut k,
            Point3::ZERO,
            5.0,
            0.0,
            90.0,
        )
        .unwrap();
        for e in b.edge_list().to_vec() {
            b.edge_mut(e).unwrap().tolerance = 1.0e-6;
        }
        let faces: Vec<_> = p1::faces(&b, None)
            .unwrap()
            .into_iter()
            .filter_map(|f| two_edge_face(&b, f).unwrap().map(|t| (f, t.keep, t.gone)))
            .collect();
        assert!(!faces.is_empty(), "the sector has no two-edge face");
        (k, b, faces)
    }

    /// [`super::collapse_coincident_two_edge_faces`] on `b`, outside an edit: the tests below
    /// end before any face is collapsed.
    fn collapse_two_edge_faces_of(
        k: &mut crate::kernel::Kernel,
        b: &mut crate::topology::Brep,
    ) -> crate::error::Result<super::Healed> {
        use crate::geom::attribute::AttributeStore;
        use crate::topology::topology::NotifyRecords;
        let key_of = |_: crate::error::EntityRef| crate::geom::object::ObjectRef {
            type_code: crate::topology::edge::TYPE,
            key: crate::geom::attribute::ObjectKey(7),
        };
        let (mut records, mut attributes) = (NotifyRecords::new(), AttributeStore::default());
        let mut env = super::NotifyEnv {
            records: &mut records,
            attributes: &mut attributes,
            context: None,
            key_of: &key_of,
        };
        let mut healed = super::Healed::default();
        super::collapse_coincident_two_edge_faces(k, b, &mut env, &mut healed)?;
        Ok(healed)
    }

    /// An edge of a two-edge face without a curve is an error of the collapse, as it was before
    /// the faces were screened beside each other, not a face refused as infinitely far apart.
    #[test]
    fn a_two_edge_face_whose_edge_has_no_curve_is_an_error_not_a_refusal() {
        let (mut k, mut b, faces) = sector_with_two_edge_faces();
        let (_, _, gone) = faces[0];
        b.edge_mut(gone).unwrap().curve = None;
        let r = collapse_two_edge_faces_of(&mut k, &mut b);
        assert!(r.is_err(), "{r:?}");
    }

    /// A cancelled collapse stops at its first poll, before it reads any face: here the first
    /// face's loop names a loop use the body does not hold.
    #[test]
    fn a_cancelled_collapse_stops_before_it_screens_a_face() {
        use crate::topology::brep::p1;
        use crate::topology::face::p2 as face2;
        let (mut k, mut b, _) = sector_with_two_edge_faces();
        let first = p1::faces(&b, None).unwrap()[0];
        let l = face2::loops(&b, first, false, None).unwrap()[0];
        b.loop_mut(l).unwrap().loopuse = Some(crate::topology::LoopuseId::from_index(1 << 20));
        let token = crate::kernel::CancelToken::new();
        token.cancel();
        k.set_cancel_token(token);
        let r = collapse_two_edge_faces_of(&mut k, &mut b);
        assert!(
            r.as_ref().is_err_and(crate::SolidError::is_cancelled),
            "{r:?}"
        );
    }

    /// A two-edge face refused as not coincident names an upper bound on how far apart its
    /// edges are, not a witness that they are farther apart than the tolerance. The removed
    /// edge is a cubic `9 h s^2 (1 - s)` off the kept straight edge: `4 h / 3` at `s = 2 / 3`,
    /// more than at any of the stations `0.25`, `0.5`, `0.75` a witness is read at.
    #[test]
    fn a_two_edge_face_refused_as_not_coincident_names_an_upper_bound() {
        use super::*;
        let (mut k, mut b, faces) = sector_with_two_edge_faces();
        let (f, keep, gone) = faces[0];
        let h = 0.01;
        let ends = |b: &Brep, e: EdgeId| {
            let (s, t) = edge::start_end_vertices(b, e).unwrap();
            (
                vertex::point(b, s.unwrap()).unwrap(),
                vertex::point(b, t.unwrap()).unwrap(),
            )
        };
        let (p, q) = ends(&b, keep);
        let line = Curve::from(Line::create_line_segment(3, p, q, None).unwrap());
        let (p, q) = ends(&b, gone);
        let d = q - p;
        // the axis the chord leans on least, made square to it
        let axis = if d.x.abs() <= d.y.abs() && d.x.abs() <= d.z.abs() {
            Vec3::new(1.0, 0.0, 0.0)
        } else if d.y.abs() <= d.z.abs() {
            Vec3::new(0.0, 1.0, 0.0)
        } else {
            Vec3::new(0.0, 0.0, 1.0)
        };
        let n = axis - d * (axis.dot(d) / d.dot(d));
        let n = n * (1.0 / n.dot(n).sqrt());
        let cpts = [
            p,
            p + d * (1.0 / 3.0),
            p + d * (2.0 / 3.0) + n * (3.0 * h),
            q,
        ]
        .map(CPoint::from_point)
        .to_vec();
        let nurb = Nurbs::new(cpts, 3, vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0]).unwrap();
        let cubic = Curve::from(BSplineCurve::from_nurb(nurb, 3, false));
        for (e, c) in [(keep, line), (gone, cubic)] {
            let interval = c.natural_interval();
            let edge = b.edge_mut(e).unwrap();
            edge.curve = Some(c);
            edge.interval = interval;
        }
        let healed = collapse_two_edge_faces_of(&mut k, &mut b).unwrap();
        let apart = healed
            .refused_faces
            .iter()
            .find_map(|&(g, why)| match why {
                Refusal::NotCoincident(d) if g == f => Some(d),
                _ => None,
            })
            .unwrap_or_else(|| panic!("the face is refused as not coincident: {healed:?}"));
        assert!(apart >= 4.0 / 3.0 * h * (1.0 - 1.0e-12), "{apart}");
    }
}
