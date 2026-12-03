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

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use crate::curve::curve::{Curve, CurveKind};
use crate::curve::line::Line;
use crate::error::EntityRef;
use crate::error::{Result, SolidError};
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::geom::tol::ZONE_TOL_3D;
use crate::geom::vector2d::Point2;
use crate::heal::stitch::bounds;
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3, EFF_ZERO};
use crate::nurbs::b_spline_curve::p2::ControlPointForm;
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::nurbs::crv_basic::Curve as Nurbs;
use crate::nurbs::math::{CPoint, NOW, NOZ};
use crate::query::curve_surface_gap::curve_face_gap_bound;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::brep::p1;
use crate::topology::brep::p9::{make_vertex_split_edge_with_curve_identity, CurveIdentity};
use crate::topology::brep::validation::{
    check_brep_local, face_passes_test34, BrepCheck, CheckLevel,
};
use crate::topology::brep::vertex_fans::join_vertex_fans;
use crate::topology::edge::{self, NotifyEnv};
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::edgeuse::p3 as eu3;
use crate::topology::face::p2 as face2;
use crate::topology::loopuse as lu1;
use crate::topology::{
    vertex, vertexuse, Brep, EdgeId, EdgeuseId, FaceId, LoopEdge, LoopId, LoopuseStart,
    NamingScheme, VertexId, VertexuseId,
};

const OP: &str = "heal::tolerance_defects";

/// The most edges one pass looks at.
pub const MAX_EDGES: usize = 1 << 20;

/// How far a curve may lie from a face it bounds, as a share of its edge's tolerance: SMLib
/// holds an edge's tolerance to at least twice that gap (`SmEdgeuse::SetUVTrimCurve` raises it
/// to twice the gap it is given).
const GAP_SHARE: f64 = 0.5;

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
    /// Pieces of no length cut out of edge curves: the edge and the certified bound of how far
    /// its cuts, together, moved the curve.
    pub cut_pieces: Vec<(EdgeId, f64)>,
    /// Short consecutive coincident hairpins folded out of faces (`SmFace::Test #34`): the kept
    /// edge and the certified bound of its coincidence.
    pub folded_hairpins: Vec<(EdgeId, f64)>,
    /// Edges shorter than their tolerance by their vertices that were left, with why, and
    /// edges whose pieces of no length were left uncut, with why ([`Refusal::is_cut`]).
    pub refused_edges: Vec<(EdgeId, Refusal)>,
    /// Two-edge faces that were left, with why.
    pub refused_faces: Vec<(FaceId, Refusal)>,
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

fn invalid(what: &'static str) -> SolidError {
    SolidError::invalid_input(OP, what)
}

fn curve_of(b: &Brep, e: EdgeId) -> Result<&Curve> {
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
fn within(x: f64, bound: f64) -> bool {
    x <= bound
}

/// `x > 0`, false for a NaN.
fn positive(x: f64) -> bool {
    x > 0.0
}

/// The midpoint of two points.
fn midpoint(a: Point3, c: Point3) -> Point3 {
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

/// Extracts a `BSplineCurve` sharing the exact parameterisation of `c`, if supported.
pub(crate) fn curve_as_bspline<'a>(
    k: &Kernel,
    c: &'a Curve,
) -> Result<Option<Cow<'a, BSplineCurve>>> {
    match c.kind() {
        CurveKind::BSpline(bs) => Ok(Some(Cow::Borrowed(bs))),
        CurveKind::Line(l) => Ok(Some(l.base_with_nurb()?)),
        CurveKind::Ellipse(e) => {
            if e.base().nurb.is_some() {
                Ok(Some(Cow::Borrowed(e.base())))
            } else {
                let mut copy = e.clone();
                if let Err(err) = copy.ensure_nurb_for_assert(k) {
                    if err.is_unported_or_cancelled() {
                        return Err(err);
                    }
                    return Ok(None);
                }
                Ok(copy
                    .base()
                    .nurb
                    .is_some()
                    .then(|| Cow::Owned(copy.base().clone())))
            }
        }
        CurveKind::Hyperbola(h) => {
            if h.base().nurb.is_some() {
                Ok(Some(Cow::Borrowed(h.base())))
            } else {
                let mut copy = h.clone();
                if let Err(err) = copy.make_nurb(c.owner()) {
                    if err.is_unported_or_cancelled() {
                        return Err(err);
                    }
                    return Ok(None);
                }
                Ok(copy
                    .base()
                    .nurb
                    .is_some()
                    .then(|| Cow::Owned(copy.base().clone())))
            }
        }
        CurveKind::Parabola(p) => {
            if p.base().nurb.is_some() {
                Ok(Some(Cow::Borrowed(p.base())))
            } else {
                let mut copy = p.clone();
                if let Err(err) = copy.make_nurb(c.owner()) {
                    if err.is_unported_or_cancelled() {
                        return Err(err);
                    }
                    return Ok(None);
                }
                Ok(copy
                    .base()
                    .nurb
                    .is_some()
                    .then(|| Cow::Owned(copy.base().clone())))
            }
        }
        _ => Ok(None),
    }
}

/// The B-spline that [`curve_face_gap_bound`] encloses for `c`: a line's own B-spline part, a
/// B-spline curve itself.
fn b_spline_of(c: &Curve) -> Option<&BSplineCurve> {
    match c.kind() {
        CurveKind::BSpline(s) => Some(s),
        CurveKind::Line(l) => Some(&l.base),
        _ => None,
    }
}

/// Edge `n`'s curve re-ended at `p` at its start (`at_start`) or its end: a line rebuilt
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
    let c = curve_of(b, n)?;
    let ivl = edge::interval(b, n)?;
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
    let Some(mut t) = edge::create_trimmed_nurbs_curve(k, b, n)? else {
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

/// The certified gap of curve `c` (over its natural interval) to each face edge `n` bounds,
/// each within [`GAP_SHARE`] of the edge's tolerance: `Err(face, bound)` for the first that is
/// not.
fn face_gaps(
    k: &Kernel,
    b: &Brep,
    n: EdgeId,
    c: &Curve,
) -> Result<std::result::Result<Gaps, (FaceId, Option<f64>)>> {
    let tol = edge::tolerance(b, n)?;
    let range = c.natural_interval();
    let mut gaps = Vec::new();
    for f in edge::faces(b, n, None)? {
        let gap = match b_spline_of(c) {
            Some(s) => curve_face_gap_bound(k, b, f, s, [range.min(), range.max()], tol / 100.0)?,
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
fn end_on_vertex(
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
                let off = |g: f64| crate::geom::certified::next_up(g + near);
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

/// Makes the trims of edge `e`'s uses again from its curve, after its old ones are deleted:
/// on a plane exactly ([`planar_trim`]), attached with its certified gap to the plane; on any
/// other surface by SMLib's trim maker with tighter refitting enabled when a coarse drop would
/// raise the edge's tolerance. A use on no face (a wire's) has no trim.
fn remake_trims(k: &Kernel, b: &mut Brep, e: EdgeId, gaps: &[(FaceId, f64)]) -> Result<()> {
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
                Some(map) => planar_trim(curve_of(b, e)?, &map)?.map(|t| (f, t)),
                None => None,
            },
            None => None,
        };
        match exact {
            Some((f, trim)) => {
                let gap = gaps
                    .iter()
                    .find(|(g, _)| *g == f)
                    .map(|(_, d)| *d)
                    .ok_or_else(|| invalid("a trim on a face whose gap was not certified"))?;
                eu1::set_uv_trim_curve(
                    b,
                    eu,
                    eu1::UvTrimCurveArg::New(Box::new(trim)),
                    gap,
                    true,
                    None,
                )?;
            }
            None => {
                eu3::get_or_create_uv_trim_curve(k, b, eu, false, false, true)?.status?;
            }
        }
    }
    Ok(())
}

/// Runs `remake_trims`, turning non-fatal trim-creation failures into `Refusal::TrimFailed`.
fn try_remake_trims(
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
fn is_fatal_error(err: &SolidError) -> bool {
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
    let brep = check_brep_local(k, b, CheckLevel::Level2, &live_faces, &live_edges)?;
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

/// Runs `edit` on `b` with per-edit snapshot/rollback checking local check non-regression.
/// Returns `Ok(true)` if kept, `Ok(false)` if rolled back.
pub(super) fn try_non_regressing_local(
    k: &mut Kernel,
    b: &mut Brep,
    faces: &[FaceId],
    edges: &[EdgeId],
    edit: impl FnOnce(&mut Brep) -> Result<()>,
) -> Result<bool> {
    b.with_rollback(
        |b| {
            let before = local_check(k, b, faces, edges)?;
            match edit(b) {
                Ok(()) => {}
                Err(e) if is_fatal_error(&e) => return Err(e),
                Err(_) => return Ok(false),
            }
            let after = match local_check(k, b, faces, edges) {
                Ok(c) => c,
                Err(e) if is_fatal_error(&e) => return Err(e),
                Err(_) => return Ok(false),
            };
            let regressed = match (before.as_ref(), after.as_ref()) {
                (Some(before), Some(after)) => after.regressed_from(before),
                _ => false,
            };
            Ok(!regressed)
        },
        |r| matches!(r, Ok(true)),
    )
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
    let Some((v, w)) = ends(b, e)? else {
        return Ok(Err(Refusal::Closed));
    };
    let (pv, pw) = (vertex::point(b, v)?, vertex::point(b, w)?);
    let p = target.unwrap_or_else(|| midpoint(pv, pw));
    collapse_short_edge_into(k, b, env, e, v, w, p)
}

fn collapse_short_edge_into(
    k: &mut Kernel,
    b: &mut Brep,
    env: &mut NotifyEnv<'_>,
    e: EdgeId,
    survivor: VertexId,
    removed: VertexId,
    p: Point3,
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
    let mut deferred = Vec::new();
    for &f in &check_faces {
        if becomes_two_edge_face(b, e, f)? {
            deferred.push(f);
        }
    }
    if !deferred.is_empty() {
        check_faces.retain(|f| !deferred.contains(f));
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
            match collapse_short_edge(k, b, env, e, target)? {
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
    for f in p1::faces(b, None)? {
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
        let (ik, ig) = (edge::interval(b, keep)?, edge::interval(b, gone)?);
        let d = bounds::curves(
            curve_of(b, keep)?,
            [ik.min(), ik.max()],
            curve_of(b, gone)?,
            if reversed {
                [ig.max(), ig.min()]
            } else {
                [ig.min(), ig.max()]
            },
        );
        let d = match d {
            Ok(d) if d <= tol => d,
            Ok(d) => {
                healed.refused_faces.push((f, Refusal::NotCoincident(d)));
                continue;
            }
            Err(_) => {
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
            match face_gaps(k, b, gone, curve_of(b, gone)?)? {
                Ok(g) => Some((gone, g)),
                Err((g, gap)) => {
                    healed.refused_faces.push((f, Refusal::KeptOffFace(g, gap)));
                    continue;
                }
            }
        } else {
            None
        };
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
                crate::topology::brep::p3::collapse_zero_area_two_edge_faces_among(
                    k,
                    b,
                    env,
                    &[f],
                )?;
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

/// The curve `nurb` (a clamped B-spline of degree `p`, one positive weight for every control
/// point) with one interior Bézier piece of no length cut out, and the certified bound of how
/// far the cut moves it: the piece lies in the convex hull of its control points, and the next
/// piece's first control point moves from the piece's last to its first, so no point moves
/// farther than the largest distance of the piece's control points from its first. It is the
/// first such piece whose control points are within [`PIECE_POLE_TOL`] of its first, both of its knots interior and of multiplicity `p` (a C0 joint at each end). The
/// piece's first control point stays, so the next piece starts there; the knots after it move
/// down by its length, so the parameter stays continuous. `None` when there is no such piece.
fn cut_one_piece(nurb: &Nurbs, rational: bool) -> Result<Option<(Curve, f64)>> {
    let (p, u, pw) = (nurb.degree(), nurb.knots(), nurb.cpts());
    // one weight for every control point (a polynomial curve stored rational): the curve is
    // the Euclidean points' polynomial combination, which the bound below reads
    let w0 = pw
        .first()
        .map_or(1.0, |q| if q.w == NOW { 1.0 } else { q.w });
    if p == 0 || !positive(w0) || (rational && pw.iter().any(|q| q.w != w0)) {
        return Ok(None);
    }
    let point = |q: &CPoint| {
        if q.w == NOW {
            Point3::new(q.x, q.y, q.z)
        } else {
            Point3::new(q.x / q.w, q.y / q.w, q.z / q.w)
        }
    };
    let end = u.len().saturating_sub(p + 1);
    let table = multiplicities(u);
    // knot runs: a piece runs from the last copy of one knot value to the next value
    let mut i = p;
    while i < end {
        let (_, last_a) = multiplicity_in(&table, i);
        let Some(next) = last_a.checked_add(1) else {
            break;
        };
        if next > end {
            break;
        }
        let (mult_b, last_b) = multiplicity_in(&table, next);
        let (mult_a, _) = multiplicity_in(&table, i);
        let interior = i > p && last_b < end;
        // a Bézier piece between two C0 joints: CPs last_a - p ..= last_a
        if interior && mult_a == p && mult_b == p {
            let first = last_a - p;
            let piece = pw.get(first..=last_a).unwrap_or(&[]);
            let q0 = piece.first().map(point);
            let mut tiny = q0.is_some();
            if let Some(q0) = q0 {
                for q in piece {
                    tiny &= bounds::points(q0, point(q))? <= PIECE_POLE_TOL;
                }
            }
            if let (true, Some(q0)) = (tiny, q0) {
                let (Some(&a), Some(&b_)) = (u.get(last_a), u.get(next)) else {
                    break;
                };
                // with one positive weight the piece lies in the convex hull of its control
                // points, all within the largest of their distances from the first
                let mut bound = 0.0_f64;
                let mut size = 0.0_f64;
                for q in piece {
                    bound = bound.max(bounds::points(q0, point(q))?);
                    let e = point(q);
                    size = size.max(e.x.abs() + e.y.abs() + e.z.abs());
                }
                // a rational point is its homogeneous one divided by its weight, each
                // coordinate rounded once (at most half an ulp of it): two such points are
                // farther apart than their rounded copies by at most 2 eps of their sizes,
                // which outward-rounding 4 eps covers
                if rational {
                    bound += 4.0 * f64::EPSILON * size;
                }
                let len = b_ - a;
                let mut cpts: Vec<CPoint> = Vec::new();
                for (j, q) in pw.iter().enumerate() {
                    if j <= first || j > last_a {
                        cpts.push(*q);
                    }
                }
                let mut knots: Vec<f64> = Vec::new();
                for (j, &t) in u.iter().enumerate() {
                    if j >= next && j <= last_b {
                        continue;
                    }
                    knots.push(if j > last_b { t - len } else { t });
                }
                let cut = Nurbs::new(cpts, p, knots)?;
                let curve = Curve::from(BSplineCurve::from_nurb(cut, 3, false));
                return Ok(Some((curve, bound)));
            }
        }
        i = next;
    }
    Ok(None)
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
) -> Result<std::result::Result<Option<CertifiedCut>, Refusal>> {
    k.check_cancelled(OP)?;
    let Some(t) = edge::create_trimmed_nurbs_curve(k, b, e)? else {
        return Ok(Ok(None));
    };
    let CurveKind::BSpline(s) = t.kind() else {
        return Ok(Ok(None));
    };
    let Some((c, bound)) = cut_one_piece(s.nurb_ref()?, s.is_rational()?)? else {
        return Ok(Ok(None));
    };
    let total = crate::geom::certified::next_up(moved + bound);
    if !within(total, tol) {
        return Ok(Err(Refusal::PieceTooLong(total)));
    }
    let cut_gaps = match face_gaps(k, b, e, &c)? {
        Ok(g) => g,
        Err((f, gap)) => return Ok(Err(Refusal::CutOffFace(f, gap))),
    };
    // the trimmed form may snap its interval to a knot: both ends must still meet
    // their vertices within the vertices' tolerances
    let (s, t) = edge::start_end_vertices(b, e)?;
    let range = c.natural_interval();
    for (x, at) in [(s, range.min()), (t, range.max())] {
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

/// Cuts the pieces of no length out of each edge's B-spline curve ([`cut_one_piece`]) when
/// the certified bound of what the cut moves is within the edge's tolerance, then makes the
/// edge's trims again from the new curve. Run inside an edit.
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
    let mut any = false;
    for e in p1::edges(b, None)? {
        k.check_cancelled(OP)?;
        let tol = edge::tolerance(b, e)?;
        // each cut removes a piece: at most as many cuts as the curve has knots
        let knots = match curve_of(b, e)?.kind() {
            CurveKind::BSpline(s) => s.nurb_ref()?.knots().len(),
            _ => continue,
        };
        if knots == 0 {
            continue;
        }
        let first = match next_certified_cut(k, b, e, tol, 0.0)? {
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
                    match next_certified_cut(k, b, e, tol, moved)? {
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
    cut_degenerate_pieces(k, b, env, &mut healed)?;
    let targets = squeeze_targets(k, b)?;
    let rounds = p1::faces(b, None)?.len().saturating_add(1);
    for _ in 0..rounds {
        let squeezed = collapse_short_edges(k, b, env, &targets, &mut healed)?;
        healed.refused_faces.clear();
        let collapsed = collapse_coincident_two_edge_faces(k, b, env, &mut healed)?;
        if !squeezed && !collapsed {
            break;
        }
    }
    fold_short_coincident_hairpins(k, b, env, &mut healed)?;
    (healed.tightened_edges, healed.tightened_vertices) =
        super::bad_gaps::tighten_wide_tolerances(k, b)?;
    Ok(healed)
}

/// Finds the two uses of `e` that are not on `f` when `e` has four edgeuses (two on `f` and
/// two on one other face).
fn other_face_uses(b: &Brep, e: EdgeId, f: FaceId) -> Result<Option<(FaceId, [EdgeuseId; 2])>> {
    let list = &b.edge(e)?.edgeuses;
    if list.len() != 4 {
        return Ok(None);
    }
    let mut rest = Vec::with_capacity(2);
    for &eu in list {
        if eu1::face(b, eu)? != Some(f) {
            rest.push(eu);
        }
    }
    let [first, second] = rest.as_slice() else {
        return Ok(None);
    };
    let Some(other) = eu1::face(b, *first)? else {
        return Ok(None);
    };
    if other == f || eu1::face(b, *second)? != Some(other) {
        return Ok(None);
    }
    Ok(Some((other, [*first, *second])))
}

/// Oriented `(start_vertex, end_vertex)` of edgeuse `eu`.
fn edgeuse_endpoints(b: &Brep, eu: EdgeuseId) -> Result<Option<(VertexId, VertexId)>> {
    let Some(e) = eu1::edge(b, eu)? else {
        return Ok(None);
    };
    let (Some(sv), Some(ev)) = edge::start_end_vertices(b, e)? else {
        return Ok(None);
    };
    Ok(Some(match b.edgeuse(eu)?.orientation {
        OrientType::Same => (sv, ev),
        OrientType::Opposite => (ev, sv),
        OrientType::Unknown => return Ok(None),
    }))
}

/// `[t_tip, t_other]` parameters on `e`'s curve corresponding to `v_tip` and `v_other`.
fn params_for_vertices(
    b: &Brep,
    e: EdgeId,
    v_tip: VertexId,
    v_other: VertexId,
) -> Result<Option<[f64; 2]>> {
    let (Some(sv), Some(ev)) = edge::start_end_vertices(b, e)? else {
        return Ok(None);
    };
    let ivl = edge::interval(b, e)?;
    if sv == v_tip && ev == v_other {
        Ok(Some([ivl.min(), ivl.max()]))
    } else if ev == v_tip && sv == v_other {
        Ok(Some([ivl.max(), ivl.min()]))
    } else {
        Ok(None)
    }
}

/// Closest parameter strictly inside `ivl` when `c` is a line.
fn line_interior_param(
    k: &Kernel,
    c: &Curve,
    ivl: &Extent1d,
    p_mid: Point3,
) -> Result<Option<f64>> {
    if !matches!(c.kind(), CurveKind::Line(_)) {
        return Ok(None);
    }
    let t0 = ivl.min();
    let t1 = ivl.max();
    let dt = t1 - t0;
    if !(dt.is_finite() && dt > 0.0) {
        return Ok(None);
    }
    let a = c.evaluate_point(k, t0)?;
    let d = c.evaluate_point(k, t1)? - a;
    let len_sq = d.dot(d);
    if !(len_sq.is_finite() && len_sq > 0.0) {
        return Ok(None);
    }
    let s = (p_mid - a).dot(d) / len_sq;
    if !(s.is_finite() && s > 0.0 && s < 1.0) {
        return Ok(None);
    }
    let t = t0 + s * dt;
    Ok((t > t0 && t < t1).then_some(t))
}

struct HairpinFoldPlan {
    e_long: EdgeId,
    e_short: EdgeId,
    other_long: FaceId,
    v_tip: VertexId,
    v_mid: VertexId,
    t_split: f64,
    c_far: Curve,
    far_gaps: Vec<(FaceId, f64)>,
    other_long_trim: Curve,
    other_long_gap: f64,
    bound: f64,
}

fn plan_line_hairpin(
    k: &Kernel,
    b: &Brep,
    face: FaceId,
    e_long: EdgeId,
    e_short: EdgeId,
    other_long: FaceId,
    other_short: FaceId,
    v_tip: VertexId,
    v_far: VertexId,
    v_mid: VertexId,
) -> Result<Option<HairpinFoldPlan>> {
    if v_far == v_mid || v_far == v_tip || v_mid == v_tip {
        return Ok(None);
    }
    let tol_long = edge::tolerance(b, e_long)?;
    let tol_short = edge::tolerance(b, e_short)?;
    let tol_mid = vertex::tolerance(b, v_mid)?;
    let tol_keep = tol_long.max(tol_short);
    if !(tol_keep.is_finite() && tol_mid.is_finite()) {
        return Ok(None);
    }
    // `join_vertex_fans(b, v_mid, v_split)` requires `v_mid` not to share any edge with `v_split`.
    let mid_edges = vertex::edges(b, v_mid, None)?;
    if mid_edges.contains(&e_long) {
        return Ok(None);
    }
    let Some([t_long_tip, t_long_far]) = params_for_vertices(b, e_long, v_tip, v_far)? else {
        return Ok(None);
    };
    let Some([t_short_tip, t_short_mid]) = params_for_vertices(b, e_short, v_tip, v_mid)? else {
        return Ok(None);
    };
    let ivl_long = edge::interval(b, e_long)?;
    let c_long = curve_of(b, e_long)?;
    let c_short = curve_of(b, e_short)?;
    let p_mid = vertex::point(b, v_mid)?;
    let p_tip = vertex::point(b, v_tip)?;
    let p_far = vertex::point(b, v_far)?;
    let Some(t_split) = line_interior_param(k, c_long, &ivl_long, p_mid)? else {
        return Ok(None);
    };
    let p_split = c_long.evaluate_point(k, t_split)?;
    if !within(bounds::points(p_mid, p_split)?, tol_mid) {
        return Ok(None);
    }
    let Ok(dist_mid) = bounds::point_at_curve(p_mid, c_long, t_split) else {
        return Ok(None);
    };
    if !within(dist_mid, tol_mid) {
        return Ok(None);
    }
    let dist_tip = bounds::points(p_mid, p_tip)?;
    let dist_far = bounds::points(p_mid, p_far)?;
    if !dist_tip.is_finite()
        || !dist_far.is_finite()
        || dist_tip <= tol_keep
        || dist_far <= tol_long
    {
        return Ok(None);
    }
    let Some(short_bs) = curve_as_bspline(k, c_short)? else {
        return Ok(None);
    };
    let short_ivl = edge::interval(b, e_short)?;
    let Some(short_nurb) = short_bs.gw_nurb() else {
        return Ok(None);
    };
    let (u_first, u_last) = short_nurb.param_bounds();
    let mut piece = short_nurb.clone();
    if short_ivl.min() > u_first {
        let Ok((_, right)) = crate::nurbs::nurbs_crv::crv_split(&piece, short_ivl.min()) else {
            return Ok(None);
        };
        piece = right;
    }
    if short_ivl.max() < u_last {
        let Ok((left, _)) = crate::nurbs::nurbs_crv::crv_split(&piece, short_ivl.max()) else {
            return Ok(None);
        };
        piece = left;
    }
    let trimmed_bs = BSplineCurve::from_nurb(piece, 3, false);
    let trimmed_short = Curve::from(trimmed_bs.clone());
    let ts_range = trimmed_short.natural_interval();
    let [ts_tip, ts_mid] = if t_short_tip <= t_short_mid {
        [ts_range.min(), ts_range.max()]
    } else {
        [ts_range.max(), ts_range.min()]
    };
    let Ok(coincident_bound) = bounds::curves(
        c_long,
        [t_long_tip, t_split],
        &trimmed_short,
        [ts_tip, ts_mid],
    ) else {
        return Ok(None);
    };
    if !within(coincident_bound, tol_keep) {
        return Ok(None);
    }
    // Check `c_far` line through `v_far` and `v_mid` lies within `GAP_SHARE * tol_long` of
    // `[face, other_long]`, and `e_short` lies within `GAP_SHARE * tol_short` of `other_long`
    // (preserving `e_short`'s existing geometry and trim on `other_short`).
    let (start_pt, end_pt) = if t_long_far < t_long_tip {
        (p_far, p_mid)
    } else {
        (p_mid, p_far)
    };
    let Ok(c_far) = Line::create_line_segment(3, start_pt, end_pt, None).map(Curve::from) else {
        return Ok(None);
    };
    let far_range = c_far.natural_interval();
    let (far_far_t, far_mid_t) = if t_long_far < t_long_tip {
        (far_range.min(), far_range.max())
    } else {
        (far_range.max(), far_range.min())
    };
    if end_on_vertex(b, Some(v_far), &c_far, far_far_t)?.is_err()
        || end_on_vertex(b, Some(v_mid), &c_far, far_mid_t)?.is_err()
    {
        return Ok(None);
    }
    let Some(far_bs) = curve_as_bspline(k, &c_far)? else {
        return Ok(None);
    };
    let mut far_gaps = Vec::with_capacity(2);
    for cf in [face, other_long] {
        let Some(g) = curve_face_gap_bound(
            k,
            b,
            cf,
            &far_bs,
            [far_range.min(), far_range.max()],
            tol_long / 100.0,
        )?
        else {
            return Ok(None);
        };
        if g > GAP_SHARE * tol_long {
            return Ok(None);
        }
        far_gaps.push((cf, g));
    }
    let Some(g_short) = curve_face_gap_bound(
        k,
        b,
        other_long,
        &trimmed_bs,
        [ts_range.min(), ts_range.max()],
        tol_short / 100.0,
    )?
    else {
        return Ok(None);
    };
    if g_short > GAP_SHARE * tol_short {
        return Ok(None);
    }
    // Require `other_long` to be planar so assigning an exact planar trim on `e_short` for
    // `other_long` stays certified without raising any tolerance.
    let rec_other = b.face(other_long)?;
    let Some(surf_other) = rec_other.surface.as_ref() else {
        return Ok(None);
    };
    let Some(map) = plane_map(k, surf_other, &rec_other.uv_domain)? else {
        return Ok(None);
    };
    let Some(other_long_trim) = planar_trim(&trimmed_short, &map)? else {
        return Ok(None);
    };
    let _ = other_short;
    Ok(Some(HairpinFoldPlan {
        e_long,
        e_short,
        other_long,
        v_tip,
        v_mid,
        t_split,
        c_far,
        far_gaps,
        other_long_trim,
        other_long_gap: g_short,
        bound: coincident_bound,
    }))
}

/// Folds `(keep = e_short, gone = e_near)` on `face`, keeping `keep` on `(other_long, other_short)`
/// without altering `keep`'s existing trims on `other_short`.
#[allow(clippy::too_many_arguments)]
fn fold_hairpin_keep_short(
    k: &mut Kernel,
    b: &mut Brep,
    env: &mut NotifyEnv<'_>,
    face: FaceId,
    loop_id: LoopId,
    other_long: FaceId,
    keep: EdgeId,
    gone: EdgeId,
    other_long_trim: Curve,
    other_long_gap: f64,
) -> Result<bool> {
    if keep == gone {
        return Ok(false);
    }
    if edge::start_end_vertices(b, keep)? != edge::start_end_vertices(b, gone)? {
        edge::reverse_orientation(k, b, gone)?;
    }
    let (Some((_, rest_keep)), Some((_, rest_drop))) = (
        other_face_uses(b, keep, face)?,
        other_face_uses(b, gone, face)?,
    ) else {
        return Ok(false);
    };
    let [rk0, rk1] = rest_keep;
    let [rd0, rd1] = rest_drop;
    let rd_ori = eu1::orientation(b, rd0)?;
    let primary = eu1::orientation(b, rk0)?;
    let [dp0, dp1] = if rd_ori == primary {
        [rd0, rd1]
    } else {
        [rd1, rd0]
    };
    let (Some(r_keep), Some(r_drop)) = (eu1::radial(b, rk0)?, eu1::radial(b, dp0)?) else {
        return Ok(false);
    };
    if eu1::orientation(b, dp0)? != primary
        || eu1::orientation(b, rk1)? == primary
        || eu1::orientation(b, dp1)? == primary
        || eu1::face(b, r_keep)? != Some(face)
        || eu1::face(b, r_drop)? != Some(face)
        || eu1::faceuse(b, r_keep)? == eu1::faceuse(b, r_drop)?
    {
        return Ok(false);
    }
    let (lu0, Some(lu1)) = lu1::loop_loopuses(b, loop_id)? else {
        return Ok(false);
    };
    let mut unlink = Vec::with_capacity(4);
    for eu in lu1::edgeuses(b, lu0, None, None)?
        .into_iter()
        .chain(lu1::edgeuses(b, lu1, None, None)?)
    {
        if matches!(eu1::edge(b, eu)?, Some(e) if e == keep || e == gone) {
            unlink.push(eu);
        }
    }
    if unlink.len() != 4 {
        return Ok(false);
    }
    for &eu in &unlink {
        b.edgeuse_mut(eu)?.uv_trim_curve = None;
        let eu_cw = eu1::cw_edgeuse(b, eu)?.ok_or_else(|| invalid("edgeuse without cw"))?;
        let eu_ccw = eu1::ccw_edgeuse(b, eu)?.ok_or_else(|| invalid("edgeuse without ccw"))?;
        let lu = eu1::loopuse(b, eu)?.ok_or_else(|| invalid("edgeuse without loopuse"))?;
        if b.loopuse(lu)?.start == LoopuseStart::Edgeuse(Some(eu)) {
            b.loopuse_mut(lu)?.start = LoopuseStart::Edgeuse(Some(eu_cw));
        }
        b.edgeuse_mut(eu_cw)?.ccw = Some(eu_ccw);
        b.edgeuse_mut(eu_ccw)?.cw = Some(eu_cw);
        let vu = eu1::vertexuse(b, eu)?.ok_or_else(|| invalid("edgeuse without vertexuse"))?;
        let v = vertexuse::vertex(b, vu)?.ok_or_else(|| invalid("vertexuse without vertex"))?;
        let e = eu1::edge(b, eu)?.ok_or_else(|| invalid("edgeuse without edge"))?;
        b.edge_mut(e)?.edgeuses.retain(|&x| x != eu);
        b.vertex_mut(v)?.vertexuses.retain(|&x| x != vu);
        b.remove_edgeuse_record(eu)?;
        b.remove_vertexuse_record(vu)?;
    }
    let mut remaining_edges = Vec::new();
    for eu in lu1::edgeuses(b, lu0, None, None)? {
        let rec = b.edgeuse(eu)?;
        remaining_edges.push(LoopEdge {
            edge: rec
                .edge
                .ok_or_else(|| invalid("loop edgeuse without edge"))?,
            forward: rec.orientation == OrientType::Same,
        });
    }
    b.loop_mut(loop_id)?.edges = remaining_edges;

    for eu in [dp0, dp1] {
        b.edgeuse_mut(eu)?.edge = Some(keep);
        eu1::delete_uv_trim_curve(b, eu)?;
    }
    let tolerance = b.edge(keep)?.tolerance.max(b.edge(gone)?.tolerance);
    {
        let kept = b.edge_mut(keep)?;
        kept.edgeuses = [rk0, rk1, dp0, dp1].into_iter().collect();
        kept.tolerance = tolerance;
    }
    b.edge_mut(gone)?.edgeuses.clear();
    for l in face2::loops(b, other_long, false, None)? {
        for used in &mut b.loop_mut(l)?.edges {
            if used.edge == gone {
                used.edge = keep;
            }
        }
    }
    edge::destroy(k, b, gone, env)?;
    eu1::set_uv_trim_curve(
        b,
        dp0,
        eu1::UvTrimCurveArg::New(Box::new(other_long_trim)),
        other_long_gap,
        true,
        None,
    )?;
    Ok(true)
}

fn fold_short_coincident_hairpins(
    k: &mut Kernel,
    b: &mut Brep,
    env: &mut NotifyEnv<'_>,
    healed: &mut Healed,
) -> Result<bool> {
    let mut any = false;
    let max_rounds = p1::faces(b, None)?.len().saturating_add(1);
    for _ in 0..max_rounds {
        let mut folded_this_round = false;
        for f in p1::faces(b, None)? {
            k.check_cancelled(OP)?;
            if b.face(f).is_err() || face_passes_test34(k, b, f)? {
                continue;
            }
            let Some(plan) = find_hairpin_plan_on_face(k, b, f)? else {
                continue;
            };
            let (loop_id, plan) = plan;
            let split = make_vertex_split_edge_with_curve_identity(
                k,
                b,
                plan.e_long,
                plan.t_split,
                env,
                CurveIdentity::Actual(&crate::topology::brep::p9::issue_curve_identity),
            )?;
            let (true, Some(v_split), Some([e1, e2])) = (split.split, split.vertex, split.edges)
            else {
                continue;
            };
            let e1_verts = edge::start_end_vertices(b, e1)?;
            let (e_near, e_far) =
                if e1_verts.0 == Some(plan.v_tip) || e1_verts.1 == Some(plan.v_tip) {
                    (e1, e2)
                } else {
                    (e2, e1)
                };
            join_vertex_fans(b, plan.v_mid, v_split)?;
            edge::replace_3d_curve(b, e_far, Some(plan.c_far), env)?;
            remake_trims(k, b, e_far, &plan.far_gaps)?;
            if !fold_hairpin_keep_short(
                k,
                b,
                env,
                f,
                loop_id,
                plan.other_long,
                plan.e_short,
                e_near,
                plan.other_long_trim,
                plan.other_long_gap,
            )? {
                return Err(invalid("certified hairpin fold failed radial unlink"));
            }
            healed.folded_hairpins.push((plan.e_short, plan.bound));
            folded_this_round = true;
            any = true;
        }
        if !folded_this_round {
            break;
        }
    }
    Ok(any)
}

fn find_hairpin_plan_on_face(
    k: &Kernel,
    b: &Brep,
    face: FaceId,
) -> Result<Option<(LoopId, HairpinFoldPlan)>> {
    for loop_id in face2::loops(b, face, false, None)? {
        let lu0 = lu1::loop_loopuses(b, loop_id)?.0;
        let eus = lu1::edgeuses(b, lu0, None, None)?;
        if eus.len() < 4 {
            continue;
        }
        for (i, &eu_a) in eus.iter().enumerate() {
            let next_i = i.checked_add(1).filter(|&n| n < eus.len()).unwrap_or(0);
            let Some(&eu_b) = eus.get(next_i) else {
                continue;
            };
            let (Some(e_a), Some(e_b)) = (eu1::edge(b, eu_a)?, eu1::edge(b, eu_b)?) else {
                continue;
            };
            if e_a == e_b {
                continue;
            }
            let (Some((v_a, v_tip_a)), Some((v_tip_b, v_b))) =
                (edgeuse_endpoints(b, eu_a)?, edgeuse_endpoints(b, eu_b)?)
            else {
                continue;
            };
            if v_tip_a != v_tip_b || v_a == v_tip_a || v_b == v_tip_a || v_a == v_b {
                continue;
            }
            let (Some((other_a, _)), Some((other_b, _))) = (
                other_face_uses(b, e_a, face)?,
                other_face_uses(b, e_b, face)?,
            ) else {
                continue;
            };
            if other_a == other_b {
                continue;
            }
            let v_tip = v_tip_a;
            if let Some(plan) =
                plan_line_hairpin(k, b, face, e_a, e_b, other_a, other_b, v_tip, v_a, v_b)?
            {
                return Ok(Some((loop_id, plan)));
            }
            if let Some(plan) =
                plan_line_hairpin(k, b, face, e_b, e_a, other_b, other_a, v_tip, v_b, v_a)?
            {
                return Ok(Some((loop_id, plan)));
            }
        }
    }
    Ok(None)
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
            collapse_short_edge_into(k, b, scope.env, e0, v, w, pv)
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
}
