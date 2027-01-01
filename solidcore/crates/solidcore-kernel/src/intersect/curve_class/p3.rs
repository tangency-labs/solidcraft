//! Curve classification, part 3: locating a parameter among the intervals
//! (`FindInterval`, `FindPointClass`, `IsCoincident`), inserting, merging and removing
//! interval-boundary point classifications (`InsertPointClass`, `RemovePointClass`,
//! `MergePointClass`), and the topology-snapping cleanups (`CleanupAndValidate`,
//! `sm_ChangeEdgePointClassToNearVertex`, `sm_FixProblemsBySqueezing`).
//!
//! Upstream: `source/SMLib/src/SmCurveClass.cpp`, `source/SMLib/inc/SmCurveClass.h`.
//!
//! | Rust                                                    | Upstream                                         |
//! |---------------------------------------------------------|--------------------------------------------------|
//! | [`CurveClassification::find_interval`], [`FoundInterval`] | `SmCurveClassification::FindInterval`          |
//! | [`CurveClassification::find_point_class`]               | `SmCurveClassification::FindPointClass`          |
//! | [`CurveClassification::is_coincident`]                  | `SmCurveClassification::IsCoincident`            |
//! | [`CurveClassification::insert_point_class`], [`CurveClassification::insert_point_class_mut`] | `SmCurveClassification::InsertPointClass` |
//! | [`CurveClassification::remove_point_class`]             | `SmCurveClassification::RemovePointClass`        |
//! | [`CurveClassification::merge_point_class`]              | `SmCurveClassification::MergePointClass`         |
//! | [`CurveClassification::cleanup_and_validate`]           | `SmCurveClassification::CleanupAndValidate`      |
//! | [`change_edge_point_class_to_near_vertex`]              | `sm_ChangeEdgePointClassToNearVertex` (static)   |
//! | [`fix_problems_by_squeezing`]                           | `sm_FixProblemsBySqueezing` (static)             |
//! | [`CurveClassification::classify_edge_interval`]         | fork `SmCurveClassification::ClassifyEdgeInterval` (WR-305; both straight or curved pieces certified, not a midpoint sample) |
//! | [`CurveClassification::set_edge_interval`], [`EdgeToleranceRaise`] | not upstream (#18065): an interval on its edge once the edge's tolerance is raised to its certified distance |
//! | `circle_arcs_within`, `radial_deviation`, `coordinate_resolution` (private) | not upstream (#18065): two coplanar circles' NURB arcs within the band in closed form, allowing the coordinates' rounding only |
//!
//! Deviations:
//! - **Object handles.** As in part 1, every `SmObject` pointer is a caller-chosen handle
//!   `O` ([`ClassObject`]) and the geometry behind it comes from a [`ClassGeometry`]; the
//!   kernel is passed explicitly. The topology members the code calls (`SmEdge::GetVertex`,
//!   `GetInterval`, `GetCurve`, `SmVertex::GetPoint`, the zone tolerances of both) go
//!   through [`ClassGeometry::topology_entity`] (and [`ClassGeometry::topology_handle`]
//!   for the vertices of an edge); an adapter without those hooks keeps the
//!   [`SolidError::Unported`] deferral, as in `intersect::point_class`.
//! - **Vertex moves.** The `Combine` of a boundary merge moves the vertex of a vertex
//!   classification to a propagated surf/surf/surf point (`SmVertex::SetPoint`):
//!   [`CurveClassification::insert_point_class_mut`] makes it through a
//!   [`MergeIntervalBrep`]; [`CurveClassification::insert_point_class`] defers there.
//! - **Interval reference.** `InsertPointClass` writes the input classification through
//!   the reference `rPtClass_Interval` to slot `lIndex` it took before an
//!   `EditIntervalMin` / `EditIntervalMax` that may collapse an interval: the port writes
//!   to whatever interval now sits in that slot, and drops the write when the collapse
//!   left the slot past the end (upstream writes a spare slot of the array that `SetSize`
//!   resets before reuse), instead of failing on the index. This copies an upstream defect
//!   on purpose (UB-256,
//!   `UB-256`).
//! - **3D-distinct snaps (solidcore-native).** `FindInterval` snaps a parameter within
//!   `SM_EFF_ZERO_PARAM` of an interval end to that end only when it is not strictly
//!   inside the interval at a 3D distance of at least the pair intersection tolerance
//!   (and more than the curve's scaled zero) from the end's point; such a parameter goes
//!   on to the 3D tests (an interior point). Without a curve, or when that distance,
//!   tolerance or scaled zero cannot be computed, upstream's snap stands (no new error;
//!   unported, cancelled and uncertified still propagate).
//!   Upstream snaps on the parameter alone, which on a fast-parametrised curve (a loop
//!   bisector over an infinite cylinder's ±1234567 axial range) merged two edge
//!   crossings 3.5e-3 apart and lost a loop crossing (#18342).
//! - **Coincident vertices keep the first (solidcore-native).** When `InsertPointClass`
//!   merges a vertex into a boundary held by another vertex, both gaps are zero to the
//!   scaled zero of the boundary's vertex and their pre-snap parameters agree to the
//!   parameter's scaled zero, the boundary keeps the vertex it has. Both `Combine` calls
//!   (the boundary and its neighbour) still run; only their gap comparison is changed:
//!   the input is given the gap of the boundary it merges into, so the two zero gaps
//!   compare as equal and `Combine` keeps the boundary (`This`), copying the input's
//!   surf/surf/surf point and moving the vertex to it as upstream does on a tie. The
//!   neighbour is tied only when it holds the same vertex; any other neighbour (one still
//!   unknown, say) is merged as upstream. Upstream compares the two gaps as they are,
//!   rounding noise: which loop owned a seam crossing then changed with the model's
//!   scale (#18342, `query.face_p4` gen0381).
//! - **A split edge's halves by an interval's ends (solidcore-native, #29150).** When a
//!   vertex splits an edge, `MergePointClass` moves each interval that runs along the old
//!   edge to one of the two halves by dropping its midpoint onto both, for every interval
//!   at every split: a curve along an edge in `n` intervals costs of the order of `n²`
//!   closest-point solves. Here an interval whose two ends are both on one half, and not
//!   both on the other (an end classified to a half is on it; an end at a vertex is on
//!   each half that vertex ends), takes that half with no drop; any other is dropped as
//!   upstream, after a cancellation poll. The two agree wherever the interval
//!   does run along the edge. They differ for an interval whose midpoint is off the edge
//!   by more than the tolerance (a curve that doubles back, classified as along the edge
//!   all the same): upstream then takes the nearer of two missed drops, which can be the
//!   half that neither end is on.
//! - **Out-params.** `FindInterval` returns a [`FoundInterval`]; `InsertPointClass` returns
//!   `rbInsertionMade`; `sm_ChangeEdgePointClassToNearVertex` returns
//!   `rbChangedToVertexFlag`; `MergePointClass`'s optional output arrays are
//!   `Option<&mut Vec<O>>` that are added to, as upstream. `IsCoincident` ignores the
//!   status of its two `FindInterval` calls and uses the outputs they leave, as upstream.
//! - **Circle arcs in closed form (#18065).** A run along an edge
//!   (`curve_runs_along`) also takes a pair of arcs of two circles in one plane (decided
//!   exactly) whose stored NURBs are proved within the band plus the coordinates' resolution
//!   `√3 ulp(m)` (`m` the larger coordinate magnitude): a rounding allowance, not a wider
//!   tolerance. Each NURB's radial deviation from its circle is bounded exactly from its
//!   control points (`radial_deviation`) and counted. A boss overhanging a closed circular
//!   edge by exactly the band is `tol + 2.9e-16` from it (its stored radius's rounding and
//!   its NURB's), within the allowance (`7.7e-16`) but beyond the chord enclosures' own
//!   slack.
//! - **Recursion.** `sm_FixProblemsBySqueezing` ends with a tail call that restarts the
//!   scan after it removed an interval; it is a `loop` here that restarts at the same
//!   point, so the order is unchanged and the depth no longer depends on the input. The
//!   restarts are bounded by the interval count plus one (each squeeze removes an
//!   interval); past it `SM_ERR` is returned where upstream would recurse without end.
//! - **Pointers into the interval array.** `GetPointClassByIndex` /
//!   `GetPointClassMateByIndex` return pointers; the helpers below return a
//!   `PointClassLoc` (interval, end) that `CurveClassification::pc_at` /
//!   `CurveClassification::pc_at_mut` resolve.
//! - **Undefined behaviour upstream** is an error here: a `FindInterval` / `IsCoincident` /
//!   `InsertPointClass` over a classification without intervals (the code reads
//!   `m_pData[0]`), an `IsCoincident` interval whose end classifications walk off the
//!   intervals, intervals of the other classification that do not exist
//!   (`CleanupAndValidate`, `sm_FixProblemsBySqueezing`), and a missing classification
//!   curve.
//! - **Not ported (reporting only).** `SM_ASSERT*`, `SE_MSG` / `SM_DBG_WARN` messages (the
//!   release build ignores `SE`), the `SM_DEBUG_CODE` drawing blocks, the commented-out
//!   closed-curve trial code and `sm_ChangeEdgePointClassToNearVertex`'s unused locals.
//! - **Part-2 callees** (`InsertAt`, `EditIntervalMin`, `EditIntervalMax`,
//!   `ConnectIntervals`, `GetClassifyCrvLoc(ULONG)`) are thin wrappers over the
//!   `intersect::curve_class::p2` members (wired with that unit). The two
//!   uses of `GetClassifyCrvLoc(ULONG)` in `FindInterval` (the first and the last
//!   boundary) are expanded inline through [`CurveClassification::classify_crv_loc`].
//!   `SmTol::IsDegenerate(const SmCurve*, SmExtent1d, SmXSectTol3d*)` (unit `geom.tol`,
//!   whose stub still names `curve.curve_p2`) is [`curve_is_degenerate`] here for the one
//!   case this file needs (an explicit tolerance).

use crate::curve::curve::p2::{Curve, CurveKind, CurvePieces};
use crate::curve::ellipse::Ellipse;
use crate::error::{ignore_status, EntityRef, Result, SolidError};
use crate::geom::certified::{next_down, next_up};
use crate::geom::extent1d::Extent1d;
use crate::geom::geom_utility::p1::line_closest_point;
use crate::geom::global_solver::SolverOperation;
use crate::geom::tol::{
    are_parallel, are_same, are_same_to_tol, eff_zero_param, eff_zero_sq, is_zero_to_tol,
    scaled_zero_of_curve, scaled_zero_sqrt_of, xsect_tol_3d_from_zones, ScaledZero,
};
use crate::intersect::curve_class::p1::{
    object_dimension, src_zone_tol_3d_of, xsect_tol_2d_or_3d_for_classify_pair,
    CurveClassification, CurveInterval, IntervalPosition,
};
use crate::intersect::curve_class::p5::contained_mid;
use crate::intersect::curve_class::p6::{Imprint, MergeIntervalBrep, Mutable, ReadOnly};
use crate::intersect::curve_class::p7::{edge_of, vertex_of, CoincidentMaybe};
use crate::intersect::point_class::{
    object_zone_tol_3d, ClassGeometry, ClassObject, ClassObjectKind, PointClassType,
    PointClassification, Precedence,
};
use crate::kernel::Kernel;
use crate::math::{det, Point3, Vec3, BIG_DOUBLE, EFF_ZERO};
use crate::nurbs::math::gamma;
use crate::nurbs::nurbs_crv::BezierArc;
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::p5::DropPointOptions;
use crate::surface::surface::Surface;
use crate::topology::{edge as topo_edge, vertex as topo_vertex, VertexId};

const OP_FIND: &str = "intersect::curve_class::p3::CurveClassification::find_interval";
const OP_FIND_PC: &str = "intersect::curve_class::p3::CurveClassification::find_point_class";
const OP_COINCIDENT: &str = "intersect::curve_class::p3::CurveClassification::is_coincident";
const OP_INSERT: &str = "intersect::curve_class::p3::CurveClassification::insert_point_class";
const OP_REMOVE: &str = "intersect::curve_class::p3::CurveClassification::remove_point_class";
const OP_MERGE: &str = "intersect::curve_class::p3::CurveClassification::merge_point_class";
const OP_CLEANUP: &str = "intersect::curve_class::p3::CurveClassification::cleanup_and_validate";
const OP_NEAR_VERTEX: &str = "intersect::curve_class::p3::change_edge_point_class_to_near_vertex";
const OP_SQUEEZE: &str = "intersect::curve_class::p3::fix_problems_by_squeezing";
const OP_EDGE_INTERVAL: &str =
    "intersect::curve_class::p3::CurveClassification::classify_edge_interval";

use super::p1::{missing_defect, EDGE_NO_VERTEX, PC_NO_OBJECT};
use crate::error::intersect::IntersectFailure;

/// The index `FindInterval` leaves in `rlIndex` until it finds an interval.
pub const NO_INTERVAL: usize = 999_999;

/// The outputs of [`CurveClassification::find_interval`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FoundInterval {
    /// `rlIndex`: the containing interval ([`NO_INTERVAL`] when none was found).
    pub index: usize,
    /// `rdEndDist3d`: for start and end positions, the distance along the curve to the
    /// interval end point (0 when the parameter is within tolerance of the boundary
    /// parameter).
    pub end_dist_3d: f64,
    /// `rePosition`: start, inside, end, or outside (the error value).
    pub position: IntervalPosition,
}

/// Which point classification of which interval a pointer from `GetPointClassByIndex`
/// would address.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct PointClassLoc {
    /// The interval.
    pub(super) interval: usize,
    /// [`IntervalPosition::Start`], `Inside` (the interior) or `End`.
    pub(super) end: IntervalPosition,
}

/// `SM_FALSE` / `SM_TRUE` / `UNSURE`, the tri-state `AreCoincidentMaybe` returns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Coincident {
    /// `FALSE`.
    No,
    /// `TRUE`.
    Yes,
    /// `UNSURE`.
    Unsure,
}

// ---- topology members, through the adapter's B-rep ------------------------------------

/// `SmEdge::GetVertex` and `SmEdge::GetOtherVertex(GetVertex())`: the edge's two vertices
/// (a `NULL` vertex is dereferenced by the caller).
pub(super) fn edge_vertices<O: ClassObject>(
    geometry: &impl ClassGeometry<O>,
    edge: O,
) -> Result<(O, O)> {
    let (b, e) = edge_of(geometry, edge, "SmEdge::GetVertex")?;
    let v1 = topo_edge::vertex(b, e)?;
    let v2 = topo_edge::other_vertex(b, e, v1)?;
    let handle = |v: Option<VertexId>| {
        let v = v.ok_or_else(|| missing_defect(OP_NEAR_VERTEX, EDGE_NO_VERTEX))?;
        geometry
            .topology_handle_in(b, EntityRef::Vertex(v))
            .ok_or_else(|| SolidError::invalid_input(OP_NEAR_VERTEX, "vertex without handle"))
    };
    Ok((handle(v1)?, handle(v2)?))
}

/// `SmEdge::GetInterval`.
pub(super) fn edge_interval<O: ClassObject>(
    geometry: &impl ClassGeometry<O>,
    edge: O,
) -> Result<Extent1d> {
    let (b, e) = edge_of(geometry, edge, "SmEdge::GetInterval")?;
    topo_edge::interval(b, e)
}

/// `SmEdge::GetCurve`.
pub(super) fn edge_curve<O: ClassObject, G: ClassGeometry<O>>(
    geometry: &G,
    edge: O,
) -> Result<Option<&Curve>> {
    let (b, e) = edge_of(geometry, edge, "SmEdge::GetCurve")?;
    topo_edge::curve(b, e)
}

/// `SmVertex::GetPoint`.
pub(super) fn vertex_point<O: ClassObject>(
    geometry: &impl ClassGeometry<O>,
    vertex: O,
) -> Result<Point3> {
    let (b, v) = vertex_of(geometry, vertex, "SmVertex::GetPoint")?;
    topo_vertex::point(b, v)
}

/// `SmCurveClassification::GetPointClassByIndex(index)`: the location of boundary
/// `index` (`0..=size`).
pub(super) fn point_class_loc_by_index<O: ClassObject>(
    cc: &CurveClassification<O>,
    index: usize,
) -> Result<PointClassLoc> {
    let (interval, is_end) = cc.point_class_by_index_interval(index)?;
    Ok(PointClassLoc {
        interval,
        end: if is_end {
            IntervalPosition::End
        } else {
            IntervalPosition::Start
        },
    })
}

/// `SmCurveClassification::GetPointClassMateByIndex(index)`: the location of the
/// neighbouring interval's classification of the same boundary, if any.
fn point_class_mate_loc_by_index<O: ClassObject>(
    k: &Kernel,
    geometry: &impl ClassGeometry<O>,
    cc: &CurveClassification<O>,
    index: usize,
) -> Result<Option<PointClassLoc>> {
    Ok(cc
        .point_class_mate_interval(k, geometry, index)?
        .map(|interval| PointClassLoc {
            interval,
            end: IntervalPosition::End,
        }))
}

/// `SmCurveClassification::GetClassifyCrvLoc(ULONG)`: the location of boundary `index`.
pub(super) fn classify_crv_loc_by_index<O: ClassObject>(
    k: &Kernel,
    geometry: &impl ClassGeometry<O>,
    cc: &CurveClassification<O>,
    index: usize,
) -> Result<Point3> {
    Ok(cc.classify_crv_loc_by_index(k, geometry, index)?.0)
}

/// `SmCurveClassification::AreCoincidentMaybe(other, index, endOfCoincidentMaybe)`
/// (`bReportProb` at its default `TRUE`), with the seam runs already proved over the same
/// geometry (`proofs`, not upstream, #27212: [`super::p7::SeamProofs`]).
pub(super) fn are_coincident_maybe<O: ClassObject>(
    k: &Kernel,
    geometry: &impl ClassGeometry<O>,
    cc: &CurveClassification<O>,
    other: &CurveClassification<O>,
    index: usize,
    proofs: Option<&mut super::p7::SeamProofs<O>>,
) -> Result<(Coincident, IntervalPosition)> {
    let (coin, position) = cc.are_coincident_maybe_with(k, geometry, other, index, true, proofs)?;
    let coin = match coin {
        CoincidentMaybe::No => Coincident::No,
        CoincidentMaybe::Fixable => Coincident::Yes,
        CoincidentMaybe::Unsure => Coincident::Unsure,
    };
    Ok((coin, position))
}

/// (not upstream) `input`, with the gap of the boundary `kept` when `tie` is set. Two
/// vertices whose gaps are both zero to the scaled zero then compare as equal in
/// `Combine`: the boundary keeps its vertex (`This`), and `Combine` still copies the
/// input's surf/surf/surf point (and moves the vertex there) as upstream does on a tie.
fn tied_to<O: ClassObject>(
    input: &PointClassification<O>,
    kept: &PointClassification<O>,
    tie: bool,
) -> PointClassification<O> {
    let mut tied = *input;
    if tie {
        tied.set_gap_3d(kept.deviation());
    }
    tied
}

/// Whether the boundary `pc` is classified to the vertex `object`.
fn holds_vertex<O: ClassObject>(pc: &PointClassification<O>, object: Option<O>) -> bool {
    pc.point_class() == PointClassType::Vertex && object.is_some() && pc.object() == object
}

/// `SmCurveClassification::InsertAt(index, interval)`.
fn insert_at<O: ClassObject>(
    k: &Kernel,
    cc: &mut CurveClassification<O>,
    index: usize,
    interval: &CurveInterval<O>,
) -> Result<()> {
    cc.insert_at(k, index, *interval)
}

/// Slot `index` of the interval array, as `InsertPointClass` reaches it through the
/// reference `rPtClass_Interval = (*this)[lIndex]` it took before an `EditIntervalMin` /
/// `EditIntervalMax` that may collapse an interval: after a collapse the slot holds the
/// interval that moved down into it, or lies past the end (`None`: the write lands in a
/// spare slot of the array that `SetSize` resets before it is used again). This copies an
/// upstream defect on purpose, for parity (UB-256,
/// `UB-256`): the
/// write can land on the interval that moved into the slot.
fn slot_mut<O: ClassObject>(
    cc: &mut CurveClassification<O>,
    index: usize,
) -> Option<&mut CurveInterval<O>> {
    if index < cc.size() {
        cc.at_mut(index).ok()
    } else {
        None
    }
}

/// `SmCurveClassification::EditIntervalMin(index, param, collapseDegenerateIntervals)`.
fn edit_interval_min<O: ClassObject>(
    k: &Kernel,
    geometry: &impl ClassGeometry<O>,
    cc: &mut CurveClassification<O>,
    index: usize,
    param: f64,
    collapse_degenerate_intervals: bool,
) -> Result<()> {
    cc.edit_interval_min(k, geometry, index, param, collapse_degenerate_intervals)
}

/// `SmCurveClassification::EditIntervalMax(index, param, collapseDegenerateIntervals)`.
fn edit_interval_max<O: ClassObject>(
    k: &Kernel,
    geometry: &impl ClassGeometry<O>,
    cc: &mut CurveClassification<O>,
    index: usize,
    param: f64,
    collapse_degenerate_intervals: bool,
) -> Result<()> {
    cc.edit_interval_max(k, geometry, index, param, collapse_degenerate_intervals)
}

/// `SmCurveClassification::ConnectIntervals(index, end, allowRemovalOfEnds)`.
pub(super) fn connect_intervals<O: ClassObject>(
    cc: &mut CurveClassification<O>,
    index: usize,
    end: IntervalPosition,
    allow_removal_of_ends: bool,
) -> Result<()> {
    cc.connect_intervals(index, end, allow_removal_of_ends)
}

/// `SmTol::IsDegenerate(const SmCurve*, SmExtent1d, SmXSectTol3d*)` with a given
/// tolerance: true for no curve, else `SmCurve::IsDegenerate(tol, &interval)`.
///
/// # Errors
///
/// Those of [`Curve::is_degenerate`].
pub fn curve_is_degenerate(
    k: &Kernel,
    curve: Option<&Curve>,
    interval: &Extent1d,
    xsect_tol_3d: f64,
) -> Result<bool> {
    match curve {
        None => Ok(true),
        Some(c) => c.is_degenerate(k, xsect_tol_3d, Some(interval)),
    }
}

/// Not upstream (tangency-labs/solidcore#3700): the ends of `this`, an interval of a
/// classification of `curve`, and of `mate`, the same interval of the other classification
/// of the curve, are two points: farther apart than the larger of the tolerances they are
/// known to (`zone_tol_3d`, the larger of the two classifications' zone tolerances, and each
/// end's deviation, zone tolerance and object's zone tolerance, in both classifications), the
/// rule of "One point or two" (`docs/booleans.md`). The curve
/// classification and the proto stage treat a piece shorter than the intersection
/// tolerance, the sum of the zone tolerances, as a point, though the proto vertices keep its
/// two ends apart. A wall triangle of a faceted body whose corner lies 1.4e-5 below a cutting
/// plane is crossed over 7e-7 between two of its edges, past the tolerance of 5e-7 and short
/// of the sum: the crossing was removed, on the triangles beside it the piece of the curve
/// past the corner edge gave its range to the crossing, which then ended 7e-7 from the point
/// on the edge it was classified at, and the proto edge between the crossing's two proto
/// vertices was not made. The loop was left open there. A 2D classification curve's piece,
/// and a NaN distance, are not two points.
///
/// Not upstream (#32502): the ends must be farther apart than the reach by more than
/// [`TWO_POINTS_MARGIN`] of it. Ends exactly the reach apart are one point, since either may
/// lie where the other is, and the two lengths are then often one length read twice. Where
/// a block's top corner lies g inside two walls of a box, the line where its top plane
/// crosses one wall has an end piece g long, from the wall's corner edge to the foot of the
/// corner, and that end's deviation, its distance from the corner, is g too. Read sharply,
/// rounding chose at each corner and pose, and where it chose two points at g 1.9e-5 the
/// union was refused. The two lengths differ by rounding alone: 1e-16 near the origin, and
/// far from it, where the boolean moves the operands near the origin, by the rounding of
/// that move (2.8e-11 at 1e5). The margin is far above both and far below a real gap (#3700's
/// ends 7e-7 apart at a reach of 5e-7 are 40% past it).
///
/// # Errors
///
/// Those of the objects' zone tolerances and of evaluating `curve`.
pub(crate) fn interval_ends_are_two_points<O: ClassObject>(
    k: &Kernel,
    geometry: &impl ClassGeometry<O>,
    this: &CurveInterval<O>,
    mate: &CurveInterval<O>,
    curve: &Curve,
    zone_tol_3d: f64,
) -> Result<bool> {
    if curve.dim() == 2 {
        return Ok(false);
    }
    let mut reach = zone_tol_3d;
    for pc in [&this.start, &this.end, &mate.start, &mate.end] {
        reach = reach
            .max(pc.deviation())
            .max(pc.src_zone_tol_3d())
            .max(pc.obj_zone_tol_3d(k, geometry)?);
    }
    let start = curve.evaluate_point(k, this.interval.min())?;
    let end = curve.evaluate_point(k, this.interval.max())?;
    Ok(start.distance(end) > reach * (1.0 + TWO_POINTS_MARGIN))
}

/// How far past their reach two ends of a short piece must lie, as a fraction of the reach,
/// to be two points ([`interval_ends_are_two_points`]): ends at the reach are one point.
const TWO_POINTS_MARGIN: f64 = 1.0e-3;

// ---- helpers ------------------------------------------------------------------------------

fn unresolved(op: &'static str) -> SolidError {
    SolidError::invalid_input(op, "classification object handle does not resolve")
}

/// The classification curve (`m_cpCurve`), an error for none (upstream dereferences it).
fn cc_curve<'g, O: ClassObject, G: ClassGeometry<O>>(
    cc: &CurveClassification<O>,
    geometry: &'g G,
    op: &'static str,
) -> Result<&'g Curve> {
    let c = cc
        .curve()
        .ok_or_else(|| SolidError::invalid_input(op, "no classification curve"))?;
    geometry.curve(c).ok_or_else(|| unresolved(op))
}

/// Not upstream (#29150): the handles of the vertices that end `edge`, one of the two
/// halves of a split edge (`None` for an end the edge or the adapter does not have, which
/// then matches no classification).
fn half_ends<O: ClassObject>(geometry: &impl ClassGeometry<O>, edge: O) -> Result<[Option<O>; 2]> {
    let (b, e) = edge_of(geometry, edge, "SmEdge::GetVertex")?;
    let v1 = topo_edge::vertex(b, e)?;
    let v2 = topo_edge::other_vertex(b, e, v1)?;
    Ok([v1, v2].map(|v| v.and_then(|v| geometry.topology_handle_in(b, EntityRef::Vertex(v)))))
}

/// Not upstream (#29150): the half of a split edge that an interval along the old edge
/// runs along, where its two ends say. An end classified to a half is on it; an end at a
/// vertex is on each half that vertex ends (the split vertex ends both). The interval
/// runs along the one half both its ends are on. `None` where the ends leave it open: an
/// end on neither half (in a face, say), ends on different halves (a curve that doubles
/// back past the split), or any ends when the old edge was closed. The two halves of a
/// closed edge share both their vertices, and an end at the edge's own vertex, where its
/// parameter range starts and ends, is on both halves but is classified to only one of
/// them, by its parameter: it may name the half the interval does not run along (#32351).
fn half_between<O: ClassObject>(
    start: &PointClassification<O>,
    end: &PointClassification<O>,
    halves: &[(O, [Option<O>; 2]); 2],
) -> Option<O> {
    let on =
        |pc: &PointClassification<O>, (half, ends): &(O, [Option<O>; 2])| match pc.point_class() {
            PointClassType::Edge => pc.object() == Some(*half),
            PointClassType::Vertex => pc.object().is_some() && ends.contains(&pc.object()),
            _ => false,
        };
    let [first, second] = halves;
    if second.1.iter().all(|v| v.is_some() && first.1.contains(v)) {
        return None;
    }
    match (
        on(start, first) && on(end, first),
        on(start, second) && on(end, second),
    ) {
        (true, false) => Some(first.0),
        (false, true) => Some(second.0),
        _ => None,
    }
}

/// `MergePointClass`'s drops of an interval's midpoint `mid_pnt` onto the two halves
/// `new_e1` and `new_e2` of a split edge, with progressively larger tolerances until it
/// classifies to one of them: the half, or `None` when no tolerance up to 64 times the
/// intersection tolerance classified it (the interval then keeps the old edge, as
/// upstream).
fn half_by_drops<O: ClassObject, G: ClassGeometry<O>>(
    k: &Kernel,
    geometry: &G,
    mid_pnt: Point3,
    src_zone_tol_3d: f64,
    new_e1: O,
    new_e2: O,
) -> Result<Option<O>> {
    // XSectTol3d(SrcCurve, pNewEdge)
    let mut this_xsect_tol_3d = xsect_tol_3d_from_zones(
        k,
        src_zone_tol_3d,
        object_zone_tol_3d(k, geometry, Some(new_e1))?,
    );
    let drop_onto = |edge: O, tol: f64| {
        edge_curve(geometry, edge)?
            .ok_or_else(|| SolidError::intersect(OP_MERGE, IntersectFailure::EdgeWithoutCurve))?
            .drop_point(
                k,
                &edge_interval(geometry, edge)?,
                mid_pnt,
                None,
                tol,
                None,
                SolverOperation::Normalize,
            )
    };

    // drop interval midPoint to newE1 and newE2 with progressively larger
    // tolerances until it can be classified to one of the new edges
    let mut scale_tol = 1.0;
    while scale_tol < 100.0 {
        // when Ivl MidPt drops to NewE1 to tight tol - using normalize to
        // stop short Ivls classifying to neighbor Ivl EndPts
        let drop1 = drop_onto(new_e1, this_xsect_tol_3d)?;
        if drop1.success && drop1.distance < this_xsect_tol_3d {
            return Ok(Some(new_e1));
        }

        // drop interval midPoint to NewE2
        let drop2 = drop_onto(new_e2, this_xsect_tol_3d)?;
        if drop2.success && drop2.distance < this_xsect_tol_3d {
            return Ok(Some(new_e2));
        }
        // both drops worked but were out of XSectTol3d - use the closest one
        if drop1.success && drop2.success {
            return Ok(Some(if drop1.distance < drop2.distance {
                new_e1
            } else {
                new_e2
            }));
        }

        // arrive here when both Drop attempts failed - increase dropTol and try again
        scale_tol *= 2.0;
        this_xsect_tol_3d *= 2.0;
    } // end while dropping to NewE1 and NewE2
    Ok(None)
}

/// `m_cpSurface1` (`None` for none).
fn cc_surface1<'g, O: ClassObject, G: ClassGeometry<O>>(
    cc: &CurveClassification<O>,
    geometry: &'g G,
    op: &'static str,
) -> Result<Option<&'g Surface>> {
    match cc.surface1() {
        None => Ok(None),
        Some(s) => geometry.surface(s).map(Some).ok_or_else(|| unresolved(op)),
    }
}

/// `sm_GetXSectTol2dOr3d_ForClassifyPair(m_cpCurve, m_cpSurface1, ..)` of a classification.
fn pair_tol<O: ClassObject>(
    k: &Kernel,
    geometry: &impl ClassGeometry<O>,
    cc: &CurveClassification<O>,
    op: &'static str,
    obj1_param: f64,
    obj1_zone_tol_3d: f64,
    obj2_param: f64,
    obj2_zone_tol_3d: f64,
) -> Result<f64> {
    let curve = cc_curve(cc, geometry, op)?;
    let surface1 = cc_surface1(cc, geometry, op)?;
    xsect_tol_2d_or_3d_for_classify_pair(
        k,
        curve,
        surface1,
        obj1_param,
        obj1_zone_tol_3d,
        obj2_param,
        obj2_zone_tol_3d,
    )
}

/// `SmCurveClassification::Evaluate`-style: the position and unit tangent of `curve` at
/// `param` (`Evaluate(param, 1, from_left, pts)` then `Unitize` on the tangent).
fn point_and_unit_tangent(
    k: &Kernel,
    curve: &Curve,
    param: f64,
    from_left: bool,
    op: &'static str,
) -> Result<(Point3, Vec3)> {
    let d = curve.evaluate(k, param, 1, from_left, true)?;
    let p = *d
        .first()
        .ok_or_else(|| SolidError::invalid_input(op, "no position"))?;
    let t = *d
        .get(1)
        .ok_or_else(|| SolidError::invalid_input(op, "no tangent"))?;
    // the status of the in-place Unitize is ignored (a zero tangent becomes (0, 0, 1))
    Ok((p, t.unitize_or_z()))
}

fn interval_end_position(ivl: &CurveInterval<impl ClassObject>, end: IntervalPosition) -> f64 {
    if end == IntervalPosition::Start {
        ivl.interval.min()
    } else {
        ivl.interval.max()
    }
}

/// Deferred boundary update produced by [`plan_boundary_split`] and applied only after the
/// midpoint conflict check accepts the split insertion.
#[derive(Clone, Copy)]
struct PendingBoundaryEdit<O: ClassObject> {
    position: IntervalPosition,
    boundary_param: f64,
    replace_boundary: Option<PointClassification<O>>,
}

/// Orders the existing boundary `(found_pc, found_param)` and incoming `(new_pc, new_param)`
/// in monotone parameter order without mutating the classification yet, returning the deferred
/// boundary update and the inner `(split_pc, split_param)` to insert.
fn plan_boundary_split<O: ClassObject>(
    position: IntervalPosition,
    found_pc: PointClassification<O>,
    found_param: f64,
    new_pc: PointClassification<O>,
    new_param: f64,
) -> (PendingBoundaryEdit<O>, PointClassification<O>, f64) {
    if position == IntervalPosition::Start {
        if new_param < found_param {
            (
                PendingBoundaryEdit {
                    position,
                    boundary_param: new_param,
                    replace_boundary: Some(new_pc),
                },
                found_pc,
                found_param,
            )
        } else {
            (
                PendingBoundaryEdit {
                    position,
                    boundary_param: found_param,
                    replace_boundary: None,
                },
                new_pc,
                new_param,
            )
        }
    } else if new_param > found_param {
        (
            PendingBoundaryEdit {
                position,
                boundary_param: new_param,
                replace_boundary: Some(new_pc),
            },
            found_pc,
            found_param,
        )
    } else {
        (
            PendingBoundaryEdit {
                position,
                boundary_param: found_param,
                replace_boundary: None,
            },
            new_pc,
            new_param,
        )
    }
}

impl<O: ClassObject> CurveClassification<O> {
    /// The classification an upstream pointer from `GetPointClassByIndex` addresses.
    pub(super) fn pc_at(&self, loc: PointClassLoc) -> Result<&PointClassification<O>> {
        let ivl = self.at(loc.interval)?;
        Ok(match loc.end {
            IntervalPosition::Start => &ivl.start,
            IntervalPosition::Inside => &ivl.mid,
            _ => &ivl.end,
        })
    }

    /// Mutable [`CurveClassification::pc_at`].
    fn pc_at_mut(&mut self, loc: PointClassLoc) -> Result<&mut PointClassification<O>> {
        let ivl = self.at_mut(loc.interval)?;
        Ok(match loc.end {
            IntervalPosition::Start => &mut ivl.start,
            IntervalPosition::Inside => &mut ivl.mid,
            _ => &mut ivl.end,
        })
    }

    /// Finds the interval that contains the curve parameter `param`
    /// (`SmCurveClassification::FindInterval`): a parameter within the intersection
    /// tolerance of an interval boundary classifies as that interval's start or end (with
    /// the distance to the boundary), one in between as inside, and one beyond the whole
    /// curve that does not snap to its end is an error. `last_param` (`SM_BIG_DOUBLE` to
    /// ignore) keeps two parameters from both classifying to one boundary;
    /// `param_obj_zone_tol_3d` is the zone tolerance of the object `param` belongs to.
    ///
    /// # Errors
    ///
    /// [`IntersectFailure::ParameterOffClassifiedCurve`] (status `SM_ERR_OUTSIDE_OF_DOMAIN`)
    /// for a parameter off either end that does not snap;
    /// a defect (`SM_ERR`) when no interval is found; the errors of the curve evaluations;
    /// [`SolidError::InvalidInput`] without intervals or curve (upstream reads past them);
    /// [`SolidError::Unported`] from the zone tolerances of topology objects and the
    /// 2D tolerance mapping.
    pub fn find_interval(
        &self,
        k: &Kernel,
        geometry: &impl ClassGeometry<O>,
        param: f64,
        last_param: f64,
        param_obj_zone_tol_3d: f64,
    ) -> Result<FoundInterval> {
        let mut out = FoundInterval {
            index: NO_INTERVAL,
            end_dist_3d: 0.0,
            position: IntervalPosition::Outside,
        };
        self.find_interval_inner(
            k,
            geometry,
            param,
            last_param,
            param_obj_zone_tol_3d,
            &mut out,
        )
        .map(|()| out)
    }

    /// `FindInterval` with its out-params left in `out` also on failure (`IsCoincident`
    /// ignores the status and reads them).
    pub(super) fn find_interval_inner(
        &self,
        k: &Kernel,
        geometry: &impl ClassGeometry<O>,
        param: f64,
        last_param: f64,
        param_obj_zone_tol_3d: f64,
        out: &mut FoundInterval,
    ) -> Result<()> {
        // initialize output values (done by the caller)
        let eff_zero_param = eff_zero_param();
        let size = self.size();

        // low work - parameter below min bound
        {
            let first = self.at(0)?;
            if param < first.interval.min() - eff_zero_param {
                // tolerance - 2d or 3d as needed
                let tol_2d_or_3d = pair_tol(
                    k,
                    geometry,
                    self,
                    OP_FIND,
                    param,
                    param_obj_zone_tol_3d,
                    first.interval.min(),
                    first.start.obj_zone_tol_3d(k, geometry)?,
                )?;

                // Check 3d distance against sXSectTol3d. Also, check only off the end,
                // not interior: use the curve tangent.
                // GetClassifyCrvLoc(0): SSSPointFlag ? SSSPoint : Curve(Param)
                let start_pt =
                    self.classify_crv_loc(k, geometry, &first.start, first.interval.min())?;

                // cp_Curve position, UnintTan for dParameter (SER)
                let curve = cc_curve(self, geometry, OP_FIND)?;
                let (pt, tan) = point_and_unit_tangent(k, curve, param, true, OP_FIND)?;

                // Leave rdEndDist3d as actual 3d distance.
                out.end_dist_3d = start_pt.distance(pt);

                // note: EndPt has an SSSPoint, sStartPT may not lie on m_cpCurve; snap when
                // the distance along the curve is within the snapping distance
                let line_dist_3d = line_closest_point(pt, tan, start_pt);

                // But check vs. where it is on the curve. If off the curve at the
                // beginning, dLineDist3d will be negative.
                if line_dist_3d < -tol_2d_or_3d {
                    return Err(SolidError::intersect(
                        OP_FIND,
                        IntersectFailure::ParameterOffClassifiedCurve {
                            past_end: false,
                            distance: -line_dist_3d,
                            tolerance: tol_2d_or_3d,
                        },
                    ));
                }
                // snap to the beginning of the 1st interval
                out.position = IntervalPosition::Start;
                out.index = 0;
                return Ok(());
            }
        }

        // low work - parameter above max bound
        if size > 0 {
            let last_index = size - 1;
            let last = self.at(last_index)?;
            if param > last.interval.max() + eff_zero_param {
                // tolerance - 2d or 3d as needed
                let tol_2d_or_3d = pair_tol(
                    k,
                    geometry,
                    self,
                    OP_FIND,
                    param,
                    param_obj_zone_tol_3d,
                    last.interval.max(),
                    last.end.obj_zone_tol_3d(k, geometry)?,
                )?;

                // GetClassifyCrvLoc(GetSize()): the last boundary
                let end_pt = self.classify_crv_loc(k, geometry, &last.end, last.interval.max())?;

                // cp_Curve position, UnintTan for dParameter (SER)
                let curve = cc_curve(self, geometry, OP_FIND)?;
                let (pt, tan) = point_and_unit_tangent(k, curve, param, false, OP_FIND)?;

                out.end_dist_3d = end_pt.distance(pt);

                let line_dist_3d = line_closest_point(pt, tan, end_pt);

                // But check vs. where it is on the curve.
                if line_dist_3d > tol_2d_or_3d {
                    return Err(SolidError::intersect(
                        OP_FIND,
                        IntersectFailure::ParameterOffClassifiedCurve {
                            past_end: true,
                            distance: line_dist_3d,
                            tolerance: tol_2d_or_3d,
                        },
                    ));
                }
                // snap to the end of the last interval
                out.position = IntervalPosition::End;
                out.index = last_index;
                return Ok(());
            }
        }

        // for every interval
        for i in 0..size {
            let test = self.at(i)?;
            let ivl = test.interval;
            let is_last = if i == size - 1 { 1.0 } else { 0.0 };

            // continue - when parameter is above interval max - move onto next interval
            if param > ivl.max() + eff_zero_param * is_last {
                continue;
            }

            // done - when parameter is effectively equal to interval max - SM_IP_END
            // (unless it is strictly inside and a distinct point in 3D: see below).
            // On an interval shorter than `eff_zero_param`, a parameter near both ends
            // belongs to the closer end first (e.g. `param == ivl.min()` matches `Start`).
            let near_end = param > ivl.max() - eff_zero_param;
            let near_start =
                param >= ivl.min() - eff_zero_param && param < ivl.min() + eff_zero_param;
            let prefer_start =
                near_start && near_end && (param - ivl.min()).abs() < (ivl.max() - param).abs();
            if near_end
                && !prefer_start
                && !self.distinct_from_end(
                    k,
                    geometry,
                    test,
                    param,
                    param_obj_zone_tol_3d,
                    IntervalPosition::End,
                )?
            {
                out.index = i;
                out.position = IntervalPosition::End;
                return Ok(());
            }

            // done - when parameter is effectively equal to interval min - SM_IP_START
            if near_start
                && !self.distinct_from_end(
                    k,
                    geometry,
                    test,
                    param,
                    param_obj_zone_tol_3d,
                    IntervalPosition::Start,
                )?
            {
                out.index = i;
                out.position = IntervalPosition::Start;
                return Ok(());
            }

            // get here when parameter is within current interval; check the 3d distances
            // between points to classify this as an inside or boundary point
            out.index = i;

            // Test 3D space tolerances to see if point lies near existing end-points.
            let curve = cc_curve(self, geometry, OP_FIND)?;
            let start_pt = curve.evaluate_point(k, ivl.min())?;
            let end_pt = curve.evaluate_point(k, ivl.max())?;
            let classify_pt = curve.evaluate_point(k, param)?;

            // Start/End tolerances - 2d or 3d as needed
            let start_tol = pair_tol(
                k,
                geometry,
                self,
                OP_FIND,
                param,
                param_obj_zone_tol_3d,
                ivl.min(),
                test.start.obj_zone_tol_3d(k, geometry)?,
            )?;
            let end_tol = pair_tol(
                k,
                geometry,
                self,
                OP_FIND,
                param,
                param_obj_zone_tol_3d,
                ivl.max(),
                test.end.obj_zone_tol_3d(k, geometry)?,
            )?;

            // quick check - StartPoint/TestPoint and EndPoint/TestPoint gap sizes
            let mut start_3d_dist = classify_pt.distance(start_pt);
            let mut end_3d_dist = classify_pt.distance(end_pt);

            // ClassifyPt not within ParamSpace tol of EndPts, when within Space3D Tol3d,
            // watch for misClassify due to Closed curve - check arc length not Dist3D
            if start_3d_dist < start_tol || end_3d_dist < end_tol {
                let seg = Extent1d::from_min_max(ivl.min(), param);
                start_3d_dist = curve.approximate_length(k, &seg, 5, false)?.0;

                let seg = Extent1d::from_min_max(param, ivl.max());
                end_3d_dist = curve.approximate_length(k, &seg, 5, false)?.0;
            }

            // Use ParamSpace Dist:[Param,EndPt] to help classify
            let start_u_dist = (param - ivl.min()).abs();
            let end_u_dist = (param - ivl.max()).abs();
            let last_start_u_dist = (last_param - ivl.min()).abs();

            // when both points are within tolerance (this catches both closed intervals
            // and short intervals)
            if start_3d_dist < start_tol && end_3d_dist < end_tol {
                // Use parameter distances to pick the closer end.
                if start_u_dist < end_u_dist {
                    out.position = IntervalPosition::Start;
                    out.end_dist_3d = start_3d_dist;

                    // exception when lastPoint is closer to start than this point count
                    // this point as inside
                    if last_start_u_dist < start_u_dist {
                        out.position = IntervalPosition::Inside;
                    }
                } else {
                    out.position = IntervalPosition::End;
                    out.end_dist_3d = end_3d_dist;
                }
            }
            // ParameterPoint is close to IntervalStartPoint
            else if start_3d_dist < start_tol {
                out.position = IntervalPosition::Start;
                out.end_dist_3d = start_3d_dist;

                // exception when lastPoint is closer to start than this point count this
                // point as inside
                if last_start_u_dist < start_u_dist {
                    out.position = IntervalPosition::Inside;
                }
            }
            // ParameterPoint is close to IntervalEndPoint
            else if end_3d_dist < end_tol {
                out.position = IntervalPosition::End;
                out.end_dist_3d = end_3d_dist;
            } else {
                out.position = IntervalPosition::Inside;
                out.end_dist_3d = start_3d_dist.min(end_3d_dist);
            }

            // all done
            return Ok(());
        }

        // If make it here interval not found - have an error of some sort (not reached: a
        // parameter past the last interval returned above, and the last interval takes
        // every other one)
        Err(crate::error::Failure::new(
            OP_FIND,
            IntersectFailure::Defect {
                why: "no interval took the parameter, though a parameter past the last \
                      interval's end returns before the search and the last interval takes \
                      every other one",
            },
        )
        .with_status(crate::error::SM_ERR)
        .into_error())
    }

    /// Whether `param`, which `FindInterval` would snap to the `end` (start or end) of
    /// interval `test` because it is within `SM_EFF_ZERO_PARAM` of it in parameter, is
    /// strictly inside the interval and yet a distinct point in 3D: the curve point at
    /// `param` is at least the pair intersection tolerance (`XSectTol3d` of the
    /// parameter's object and the end's object, mapped to working space) away from the
    /// curve point at the interval end, and more than the curve's scaled zero
    /// (`SmTol::GetScaledZero` of the curve: `SM_EFF_ZERO` times its size), below which
    /// its evaluation cannot tell points apart. Such a point is classified by the 3D
    /// tests that follow instead of being snapped.
    ///
    /// Without a classification curve, or when a tolerance, point or scaled zero cannot
    /// be computed, it answers `false` and upstream's parameter snap stands, as upstream
    /// needed none of them to snap: a failure of this extra measurement is never a new
    /// error of `FindInterval`. The exceptions propagate, as elsewhere in this file: an
    /// unported callee, a cancellation or a certification refusal
    /// (`SolidError::is_unported_or_cancelled`) is never answered for.
    ///
    /// A parameter tolerance alone cannot tell points apart on a fast-parametrised
    /// curve: a loop bisector across an infinite cylinder spans the ±1234567 sentinel
    /// axial range over [0, 1], so 1.2e-8 in parameter is 0.03 in 3D. There two
    /// circle edges 3.5e-3 apart (a 3.5e-3 tall face at scale 1e-3) were snapped to
    /// one boundary and merged, dropping a loop crossing.
    fn distinct_from_end(
        &self,
        k: &Kernel,
        geometry: &impl ClassGeometry<O>,
        test: &CurveInterval<O>,
        param: f64,
        param_obj_zone_tol_3d: f64,
        end: IntervalPosition,
    ) -> Result<bool> {
        let ivl = test.interval;
        // only a parameter strictly inside the interval can become an interior point
        if !(param > ivl.min() && param < ivl.max()) {
            return Ok(false);
        }
        // a classification without a resolvable curve has no 3D separation to measure:
        // keep upstream's parameter snap (which needs no curve)
        let Some(curve) = self.curve().and_then(|c| geometry.curve(c)) else {
            return Ok(false);
        };
        let (end_param, end_pc) = if end == IntervalPosition::Start {
            (ivl.min(), &test.start)
        } else {
            (ivl.max(), &test.end)
        };
        // any failure to measure keeps upstream's snap, which needed none of these
        let measured = || -> Result<bool> {
            let tol = pair_tol(
                k,
                geometry,
                self,
                OP_FIND,
                param,
                param_obj_zone_tol_3d,
                end_param,
                end_pc.obj_zone_tol_3d(k, geometry)?,
            )?;
            let end_pt = curve.evaluate_point(k, end_param)?;
            let classify_pt = curve.evaluate_point(k, param)?;
            let dist = classify_pt.distance(end_pt);
            if dist < tol {
                return Ok(false);
            }
            // and beyond the curve's scaled zero (its size times SM_EFF_ZERO): closer
            // points are not told apart by its evaluation
            Ok(dist > scaled_zero_of_curve(k, curve)?)
        };
        match measured() {
            Ok(distinct) => Ok(distinct),
            Err(e) if e.is_unported_or_cancelled() => Err(e),
            Err(_) => Ok(false),
        }
    }

    /// The point classification at curve parameter `param`
    /// (`SmCurveClassification::FindPointClass`): that of the interval start, interior or
    /// end [`CurveClassification::find_interval`] picks.
    ///
    /// # Errors
    ///
    /// Those of [`CurveClassification::find_interval`].
    pub fn find_point_class(
        &self,
        k: &Kernel,
        geometry: &impl ClassGeometry<O>,
        param: f64,
        param_obj_zone_tol_3d: f64,
    ) -> Result<PointClassification<O>> {
        // get interval containing given parameter
        let found = self.find_interval(k, geometry, param, BIG_DOUBLE, param_obj_zone_tol_3d)?;
        let ivl = self
            .at(found.index)
            .map_err(|_| SolidError::invalid_input(OP_FIND_PC, "no interval found"))?;

        // Fetch PointClassification identified by parameter
        Ok(match found.position {
            IntervalPosition::Inside => ivl.mid,
            IntervalPosition::Start => ivl.start,
            _ => ivl.end,
        })
    }

    /// Whether every point of `interval` classifies to some edge
    /// (`SmCurveClassification::IsCoincident`): the interiors of all the intervals it
    /// overlaps (not just touches at an end) are classified to an edge. An inexpensive
    /// test of the stored classifications, not of the geometry. The statuses of the
    /// two `FindInterval` calls are ignored.
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] when the walk leaves the intervals (upstream reads
    /// past them); [`SolidError::Unported`] from `FindInterval`.
    pub fn is_coincident(
        &self,
        k: &Kernel,
        geometry: &impl ClassGeometry<O>,
        interval: &Extent1d,
        ivl_obj_zone_tol_3d: f64,
    ) -> Result<bool> {
        // find ClassificationInterval for start point
        let mut found1 = FoundInterval {
            index: NO_INTERVAL,
            end_dist_3d: 0.0,
            position: IntervalPosition::Outside,
        };
        ignore_status(self.find_interval_inner(
            k,
            geometry,
            interval.min(),
            BIG_DOUBLE,
            ivl_obj_zone_tol_3d,
            &mut found1,
        ))?;
        let mut index1 = found1.index;

        // skip subintervals which only overlap by the endPoint
        if found1.position == IntervalPosition::End {
            index1 += 1;
        }

        // find interval for end point
        let mut found2 = FoundInterval {
            index: NO_INTERVAL,
            end_dist_3d: 0.0,
            position: IntervalPosition::Outside,
        };
        ignore_status(self.find_interval_inner(
            k,
            geometry,
            interval.max(),
            BIG_DOUBLE,
            ivl_obj_zone_tol_3d,
            &mut found2,
        ))?;
        // skip subintervals which only overlap by the startPoint (an unsigned decrement:
        // from 0 it wraps and the walk below never ends before it leaves the intervals)
        let index2 = if found2.position == IntervalPosition::Start {
            found2.index.checked_sub(1)
        } else {
            Some(found2.index)
        };

        // Does every interval from start to end classify to an edge
        let mut ii = index1;
        while index2.is_none_or(|last| ii <= last) {
            let ivl = self.at(ii).map_err(|_| {
                SolidError::invalid_input(OP_COINCIDENT, "interval walk leaves the intervals")
            })?;

            // When interval midPoint not classified to an EDGE
            if ivl.mid.point_class() != PointClassType::Edge {
                // the curve classification is not completely coincident
                return Ok(false);
            }
            ii += 1;
        }

        // all done
        Ok(true)
    }

    /// Inserts a point classification at curve parameter `curve_param`, or merges it with
    /// the classification of the interval boundary it snaps to
    /// (`SmCurveClassification::InsertPointClass`). A parameter inside an interval
    /// splits it; one on a boundary combines with the boundary's classification unless
    /// the two conflict (different edges, different vertices, a vertex and an edge not
    /// connected, an unclassified end that is off by more than the intersection
    /// tolerance), when it is inserted, or `force_insertion`. Returns `rbInsertionMade`:
    /// true when inserted or merged, false when an interior classification conflicts
    /// (the new one is ignored) or when the existing values were kept.
    ///
    /// `last_curve_param` (`SM_BIG_DOUBLE` to ignore) keeps two parameters of a sequence
    /// from both classifying to one boundary.
    ///
    /// # Errors
    ///
    /// Those of [`CurveClassification::find_interval`] and
    /// [`CurveClassification::insert_at`]; [`SolidError::Unported`] for topology
    /// objects, and for a surf/surf/surf point a merge propagates to a vertex
    /// classification (`SmVertex::SetPoint`; [`Self::insert_point_class_mut`] makes
    /// the move).
    pub fn insert_point_class(
        &mut self,
        k: &Kernel,
        geometry: &impl ClassGeometry<O>,
        point_class: &PointClassification<O>,
        curve_param: f64,
        last_curve_param: f64,
        force_insertion: bool,
    ) -> Result<bool> {
        self.insert_point_class_in(
            &mut ReadOnly { k, g: geometry },
            point_class,
            curve_param,
            last_curve_param,
            force_insertion,
        )
    }

    /// [`CurveClassification::insert_point_class`] moving the vertex of a boundary
    /// classification a merged surf/surf/surf point propagates to
    /// (`SmVertex::SetPoint` of `Combine`) in the B-rep a [`MergeIntervalBrep`] hands
    /// out.
    ///
    /// # Errors
    ///
    /// Those of [`CurveClassification::insert_point_class`], without the deferral of
    /// the move; [`SolidError::InvalidInput`] for a vertex the adapter cannot resolve
    /// mutably.
    pub fn insert_point_class_mut(
        &mut self,
        k: &mut Kernel,
        geometry: &mut impl MergeIntervalBrep<O>,
        point_class: &PointClassification<O>,
        curve_param: f64,
        last_curve_param: f64,
        force_insertion: bool,
    ) -> Result<bool> {
        self.insert_point_class_in(
            &mut Mutable { k, g: geometry },
            point_class,
            curve_param,
            last_curve_param,
            force_insertion,
        )
    }

    /// Applies a deferred boundary update chosen by [`plan_boundary_split`] once the split
    /// insertion has passed its midpoint conflict check.
    fn apply_boundary_split(
        &mut self,
        k: &Kernel,
        geometry: &impl ClassGeometry<O>,
        index: usize,
        edit: PendingBoundaryEdit<O>,
    ) -> Result<()> {
        if edit.position == IntervalPosition::Start {
            ignore_status(edit_interval_min(
                k,
                geometry,
                self,
                index,
                edit.boundary_param,
                false,
            ))?;
            if let Some(new_pc) = edit.replace_boundary {
                if let Some(slot) = slot_mut(self, index) {
                    slot.start = new_pc;
                }
                if index > 0 {
                    if let Some(prev) = slot_mut(self, index - 1) {
                        prev.end = new_pc;
                    }
                }
            }
        } else {
            ignore_status(edit_interval_max(
                k,
                geometry,
                self,
                index,
                edit.boundary_param,
                false,
            ))?;
            if let Some(new_pc) = edit.replace_boundary {
                if let Some(slot) = slot_mut(self, index) {
                    slot.end = new_pc;
                }
                if index + 1 < self.size() {
                    if let Some(next) = slot_mut(self, index + 1) {
                        next.start = new_pc;
                    }
                }
            }
        }
        Ok(())
    }

    /// `InsertPointClass` over either kind of adapter.
    pub(super) fn insert_point_class_in(
        &mut self,
        a: &mut impl Imprint<O>,
        point_class: &PointClassification<O>,
        curve_param: f64,
        last_curve_param: f64,
        force_insertion: bool,
    ) -> Result<bool> {
        let (k, geometry) = (a.kernel(), a.geometry());
        // init output
        let mut insertion_made = false;
        let mut curve_param = curve_param;

        // locals
        let mut do_insertion = force_insertion;
        let mut insert_pc = *point_class;
        let mut pending_boundary_edit: Option<PendingBoundaryEdit<O>> = None;
        let pt_class_type = point_class.point_class();
        let pt_class_deviation = point_class.deviation();
        let pt_class_zone_tol_3d = point_class.obj_zone_tol_3d(k, geometry)?;
        let pt_class_pre_snap_param = if point_class.pre_snap_param() == BIG_DOUBLE {
            curve_param
        } else {
            point_class.pre_snap_param()
        };

        // classify parameter against current CurveClassification intervals
        let found = self.find_interval(
            k,
            geometry,
            curve_param,
            last_curve_param,
            pt_class_zone_tol_3d,
        )?;
        let index = found.index;
        let mut position = found.position;
        let end_dist_3d = found.end_dist_3d;

        // for this CurveInterval
        let ivl = *self.at(index)?;

        // undo all but the tightest jumps
        {
            // get IvlEnd_Obj locals
            let (ivl_end_param, ivl_end_zone_tol_3d) = if position == IntervalPosition::Start {
                (ivl.interval.min(), ivl.start.obj_zone_tol_3d(k, geometry)?)
            } else {
                (ivl.interval.max(), ivl.end.obj_zone_tol_3d(k, geometry)?)
            };

            // XSectTol3d(IvlEnd_Obj, ThisPointClass_Obj) mapped to working space
            let xsect_tol_2d_or_3d = pair_tol(
                k,
                geometry,
                self,
                OP_INSERT,
                ivl_end_param,
                ivl_end_zone_tol_3d,
                curve_param,
                pt_class_zone_tol_3d,
            )?;

            let scaled_zero_sqrt = scaled_zero_sqrt_of(&curve_param);
            if ((position == IntervalPosition::Start
                && (ivl.interval.min() - curve_param).abs() > scaled_zero_sqrt)
                || (position == IntervalPosition::End
                    && (ivl.interval.max() - curve_param).abs() > scaled_zero_sqrt))
                && end_dist_3d > eff_zero_sq()
                && end_dist_3d > xsect_tol_2d_or_3d
                && ivl.interval.contains_value(curve_param, 0.0)
            {
                // undo all but the tightest jumps
                position = IntervalPosition::Inside;
            }
        }

        // Test whether we have to insert the point classification into an interval, or
        // merge it with a point classification that's already in. Normally
        // PointClassifications on existing boundaries are merged not inserted.
        // This big if-statement will check those cases on existing boundaries.

        // (not upstream) whether the merge below compares the input as tied with the
        // boundary: set for two vertices that are indistinguishable
        let mut keep_found = false;

        // when inserting point param is on a boundary and Insertion is to be computed
        if !do_insertion
            && (position == IntervalPosition::Start || position == IntervalPosition::End)
        {
            // boundary locals
            let boundary = if position == IntervalPosition::Start {
                &ivl.start
            } else {
                &ivl.end
            };
            let ivl_end_pt_param = interval_end_position(&ivl, position);
            let ivl_end_pt_pre_snap_param = if boundary.pre_snap_param() == BIG_DOUBLE {
                ivl_end_pt_param
            } else {
                boundary.pre_snap_param()
            };
            let ivl_end_pt_deviation = boundary.deviation();
            let ivl_end_pt_object = boundary.object();
            let ivl_end_pt_type = boundary.point_class();
            let ivl_end_pt_zone_tol_3d = boundary.obj_zone_tol_3d(k, geometry)?;

            // next a sequence of incompatible topology checks

            // when existing boundary and new point are both EDGE classified but to
            // different objects
            if ivl_end_pt_type == PointClassType::Edge
                && pt_class_type == PointClassType::Edge
                && ivl_end_pt_object != point_class.object()
            {
                // and parameters are not exactly equal
                if !are_same_to_tol(ivl_end_pt_param, curve_param, eff_zero_param()) {
                    // schedule insertion (makes a short interval)
                    do_insertion = true;
                }
            }

            // when existing boundary and new point are both VERTEX classified but to
            // different objects
            if ivl_end_pt_type == PointClassType::Vertex
                && pt_class_type == PointClassType::Vertex
                && ivl_end_pt_object != point_class.object()
            {
                // Gather CurvePtClass and IvlEndPt_PtClass local information
                let ivl_end_pt_point = vertex_point(
                    geometry,
                    ivl_end_pt_object.ok_or_else(|| missing_defect(OP_INSERT, PC_NO_OBJECT))?,
                )?;
                // (the second vertex's point is only read by the SE_MSG test below)
                let _pt_class_point = vertex_point(
                    geometry,
                    point_class
                        .object()
                        .ok_or_else(|| missing_defect(OP_INSERT, PC_NO_OBJECT))?,
                )?;

                let scaled_zero = ivl_end_pt_point.scaled_zero();
                let scaled_zero_param = ivl_end_pt_param.scaled_zero();

                let pt_class_zero_deviation = is_zero_to_tol(pt_class_deviation, scaled_zero);
                let ivl_end_pt_zero_deviation = is_zero_to_tol(ivl_end_pt_deviation, scaled_zero);

                let pt_class_param_count =
                    if are_same_to_tol(curve_param, pt_class_pre_snap_param, scaled_zero_param) {
                        1
                    } else {
                        2
                    };
                let ivl_end_pt_param_count = if are_same_to_tol(
                    ivl_end_pt_param,
                    ivl_end_pt_pre_snap_param,
                    scaled_zero_param,
                ) {
                    1
                } else {
                    2
                };
                let pre_snap_param_count = if are_same_to_tol(
                    pt_class_pre_snap_param,
                    ivl_end_pt_pre_snap_param,
                    scaled_zero_param,
                ) {
                    1
                } else {
                    2
                };

                // when the vertices are 3 space coincident or when deviations are both
                // zero or deviations are only less than tol and the vertices can't be
                // distinguished in the Curve's param space, upstream signals
                // SM_ERR_BAD_COINCIDENT_VERTICES (SE_MSG, no effect on the flow)
                let _ = (pt_class_param_count, ivl_end_pt_param_count);

                // When both PtClass Deviations are effectively zero
                if pt_class_zero_deviation && ivl_end_pt_zero_deviation {
                    // when the preSnap parameters are distinct - make a short interval,
                    // keeping the boundary and interior point in monotone parameter order
                    // so the split does not invert or overlap the interval.
                    if pre_snap_param_count == 2 {
                        let (edit, split_pc, split_param) = plan_boundary_split(
                            position,
                            *boundary,
                            ivl_end_pt_pre_snap_param,
                            *point_class,
                            pt_class_pre_snap_param,
                        );
                        pending_boundary_edit = Some(edit);
                        insert_pc = split_pc;
                        curve_param = split_param;
                        do_insertion = true;
                    } else {
                        // the preSnap parameters are the same (upstream: SE_MSG only).
                        // Not upstream: keep the found vertex. Upstream merges, and
                        // `Combine` then keeps the vertex with the smaller gap; both gaps
                        // are zero to the scaled zero tested above, so that comparison
                        // orders rounding noise, and the vertex (hence the loop) that owns
                        // this crossing changed with the model's scale (query.face_p4
                        // gen0381: at scale 1e-3 the gaps 2.2e-19 and 0 kept the second
                        // vertex, at scale 1 the gaps 2.2e-16 and 8.9e-16 the first). The
                        // first vertex inserted is kept: the insertion order follows the
                        // topology, which is the same at every scale. The merge below still
                        // runs `Combine`, with the input tied to the boundary's gap.
                        keep_found = true;
                    }
                }
                // When the input PtClass Deviation is effectively zero and the found
                // PtClass Deviation is large - replace the found PtClass with the input
                else if pt_class_zero_deviation && !ivl_end_pt_zero_deviation {
                    // make sure current interval ends on input point preSnapParameter and
                    // overwrite IvlEndPt_PtClass with InputPtClass
                    if position == IntervalPosition::Start {
                        ignore_status(edit_interval_min(
                            k,
                            geometry,
                            self,
                            index,
                            pt_class_pre_snap_param,
                            true,
                        ))?;
                        // (upstream's stale reference to slot `index`, UB-256 parity: `slot_mut`)
                        if let Some(slot) = slot_mut(self, index) {
                            slot.start = *point_class;
                        }
                    } else {
                        ignore_status(edit_interval_max(
                            k,
                            geometry,
                            self,
                            index,
                            pt_class_pre_snap_param,
                            true,
                        ))?;
                        // (upstream's stale reference to slot `index`, UB-256 parity: `slot_mut`)
                        if let Some(slot) = slot_mut(self, index) {
                            slot.end = *point_class;
                        }
                    }

                    // no need to insert point
                    return Ok(false);
                }
                // When the found PtClass Deviation is effectively zero and the input
                // PtClass Deviation is large - use the Found PtClass
                else if !pt_class_zero_deviation && ivl_end_pt_zero_deviation {
                    // make sure current interval ends on found point preSnapParameter
                    if position == IntervalPosition::Start {
                        ignore_status(edit_interval_min(
                            k,
                            geometry,
                            self,
                            index,
                            ivl_end_pt_pre_snap_param,
                            true,
                        ))?;
                    } else {
                        ignore_status(edit_interval_max(
                            k,
                            geometry,
                            self,
                            index,
                            ivl_end_pt_pre_snap_param,
                            true,
                        ))?;
                    }

                    // no need to insert point
                    return Ok(false);
                }
                // When both PtClass Deviations are larger than zero but less than
                // tolerance
                else if !pt_class_zero_deviation && !ivl_end_pt_zero_deviation {
                    // treat this just like intersecting two vertices tightly: if they have
                    // distinct preSnapParameters - insert a short segment in monotone
                    // parameter order, else SE_MSG only
                    if pre_snap_param_count == 2 {
                        let (edit, split_pc, split_param) = plan_boundary_split(
                            position,
                            *boundary,
                            ivl_end_pt_pre_snap_param,
                            *point_class,
                            pt_class_pre_snap_param,
                        );
                        pending_boundary_edit = Some(edit);
                        insert_pc = split_pc;
                        curve_param = split_param;
                        do_insertion = true;
                    }
                }
            } // end conflicting VERTEX/VERTEX case

            // for conflicting VERTEX/EDGE and EDGE/VERTEX cases
            let adjacency: Option<(Option<O>, Option<O>)> = if ivl_end_pt_type
                == PointClassType::Vertex
                && pt_class_type == PointClassType::Edge
            {
                Some((ivl_end_pt_object, point_class.object()))
            } else if ivl_end_pt_type == PointClassType::Edge
                && pt_class_type == PointClassType::Vertex
            {
                Some((point_class.object(), ivl_end_pt_object))
            } else {
                None
            };

            // when an EDGE/VERTEX conflict exists
            if let Some((vertex, edge)) = adjacency {
                let edge = edge.ok_or_else(|| missing_defect(OP_INSERT, PC_NO_OBJECT))?;
                let (test_v, other_test_v) = edge_vertices(geometry, edge)?;

                // when the edge is not connected to the vertex and parameters are not
                // exactly equal
                if vertex != Some(test_v)
                    && vertex != Some(other_test_v)
                    && !are_same(ivl_end_pt_param, curve_param)
                {
                    // schedule insertion (makes a short interval)
                    do_insertion = true;
                }
            }

            // XSectTol3d(IvlEnd_Obj, ThisPointClass_Obj) mapped to working space
            let xsect_tol_2d_or_3d = pair_tol(
                k,
                geometry,
                self,
                OP_INSERT,
                ivl_end_pt_param,
                ivl_end_pt_zone_tol_3d,
                curve_param,
                pt_class_zone_tol_3d,
            )?;

            // when points are close but not exactly equal in 3D XYZ space to interval
            // Begin/End boundaries
            if (index == 0 || index + 1 == self.size())
                && ivl_end_pt_type == PointClassType::Unknown
                && end_dist_3d > xsect_tol_2d_or_3d
            {
                // schedule insertion (makes a short interval)
                do_insertion = true;
            }

            // when points are close but not exactly equal in 1D param space (bRunParamTest
            // is the constant TRUE)
            let scaled_zero_param = eff_zero_param();
            if ivl_end_pt_type == PointClassType::Unknown
                && ((position == IntervalPosition::Start
                    && curve_param > ivl_end_pt_param + scaled_zero_param)
                    || (position == IntervalPosition::End
                        && curve_param < ivl_end_pt_param - scaled_zero_param))
            {
                do_insertion = true;
            }
        } // end when inserting point param is on a boundary and Insertion is to be computed

        // State: bDoInsertion is set. Now either insert, or merge with start or end.
        let ivl = *self.at(index)?;

        // when inserting a PointClassification
        if position == IntervalPosition::Inside || do_insertion {
            // error case - conflicting classification objects (checked before applying any
            // deferred boundary update so a rejected insertion leaves the interval untouched)
            if ivl.mid.point_class() != PointClassType::Unknown
                && (ivl.mid.object() != point_class.object()
                    || ivl.mid.object() != insert_pc.object())
            {
                // Sorry we can't insert anything here because it already has a
                // classification (upstream only warns, SM_DBG_WARN)
                return Ok(false);
            }

            if let Some(edit) = pending_boundary_edit {
                self.apply_boundary_split(k, geometry, index, edit)?;
            }
            let ivl = *self.at(index)?;

            // execute the insertion
            insertion_made = true;

            // First duplicate this interval just past itself.
            insert_at(k, self, index + 1, &ivl)?;

            // Set the PointClass between the two intervals to be the given PointClass.
            {
                let ivl1 = self.at_mut(index)?;
                ivl1.end = insert_pc;
                ivl1.interval = Extent1d::from_min_max(ivl1.interval.min(), curve_param);
                ivl1.mid.unset_parameters();
            }
            {
                let ivl2 = self.at_mut(index + 1)?;
                ivl2.start = insert_pc;
                ivl2.interval = Extent1d::from_min_max(curve_param, ivl2.interval.max());
                ivl2.mid.unset_parameters();
            }
        }
        // when merging a start boundary point classification
        else if position == IntervalPosition::Start {
            let found_ivl = self.at_mut(index)?;
            let found_object = found_ivl.start.object();
            let input = tied_to(point_class, &found_ivl.start, keep_found);
            if a.combine(&mut found_ivl.start, &input)? == Precedence::Other {
                found_ivl.start = *point_class;
            }
            insertion_made = true;

            // remember to merge the neighbor interval's boundary point
            if index > 0 {
                let found2 = self.at_mut(index - 1)?;
                let tie = keep_found && holds_vertex(&found2.end, found_object);
                let input = tied_to(point_class, &found2.end, tie);
                if a.combine(&mut found2.end, &input)? == Precedence::Other {
                    found2.end = *point_class;
                }
            }
        }
        // when merging an end boundary point classification
        else if position == IntervalPosition::End {
            let found_ivl = self.at_mut(index)?;
            let found_object = found_ivl.end.object();
            let input = tied_to(point_class, &found_ivl.end, keep_found);
            if a.combine(&mut found_ivl.end, &input)? == Precedence::Other {
                found_ivl.end = *point_class;
            }
            insertion_made = true;

            // remember to merge the neighbor interval's boundary point
            if index + 1 < self.size() {
                let found2 = self.at_mut(index + 1)?;
                let tie = keep_found && holds_vertex(&found2.start, found_object);
                let input = tied_to(point_class, &found2.start, tie);
                if a.combine(&mut found2.start, &input)? == Precedence::Other {
                    found2.start = *point_class;
                }
            }
        }

        Ok(insertion_made)
    }

    /// Removes the point classification at the start or end of interval `index`
    /// (`SmCurveClassification::RemovePointClass`): an end of the whole curve goes back to
    /// unknown; a boundary between two intervals connects them
    /// (`ConnectIntervals(index, which, FALSE)`, whose status is ignored).
    ///
    /// # Errors
    ///
    /// [`IntersectFailure::PositionNotAnEnd`] for a position other than start or end and
    /// [`IntersectFailure::IntervalIndexPastEnd`] for an interval index past the end (both
    /// `SM_ERR`); those of [`CurveClassification::connect_intervals`].
    pub fn remove_point_class(&mut self, index: usize, position: IntervalPosition) -> Result<()> {
        // check input - eIPos an allowed value
        if position != IntervalPosition::Start && position != IntervalPosition::End {
            return Err(SolidError::intersect(
                OP_REMOVE,
                IntersectFailure::PositionNotAnEnd,
            ));
        }

        // check input - valid lIndex
        if index >= self.size() {
            return Err(SolidError::intersect(
                OP_REMOVE,
                IntersectFailure::IntervalIndexPastEnd {
                    index,
                    size: self.size(),
                },
            ));
        }

        // locals
        let has_neighbor = if position == IntervalPosition::Start {
            index > 0
        } else {
            index + 1 < self.size()
        };

        // Determine what action to take
        //  case 1: end Boundary Point with no neighbor - reset PointClassification to
        //          SM_PC_UNKNOWN
        //  case 2: End Boundary Point with a neighbor - connect the intervals
        if has_neighbor {
            // Point being removed divides two intervals (the status is ignored)
            ignore_status(connect_intervals(self, index, position, false))?;
        } else {
            // reset the PtClassification back to its SM_PC_UNKNOWN state
            let default_point = PointClassification::new(self.src_zone_tol_3d());
            let ivl = self.at_mut(index)?;
            if position == IntervalPosition::Start {
                ivl.start = default_point;
            } else {
                ivl.end = default_point;
            }
        }

        Ok(())
    }

    /// Merges the classification of boundary `index` (`0..=size`) into its object's
    /// topology (`SmCurveClassification::MergePointClass`): the vertex is created, split
    /// into an edge, or updated, the mate classification and every interval that
    /// referenced a split edge are repointed at the new edges.
    ///
    /// `opt_new_edges` (the unique new edges, some of which reuse the parent edge) and
    /// `opt_new_vertices` are added to, not reset.
    ///
    /// # Errors
    ///
    /// The errors of [`PointClassification::merge_into_object`]; `SM_ERR` when an old
    /// edge's classification parameter lies in neither new edge; the curve evaluation and
    /// drop-point errors; those of `GetPointClassByIndex` / `GetPointClassMateByIndex`
    /// ([`CurveClassification::point_class_by_index`],
    /// [`CurveClassification::point_class_mate_by_index`]); [`SolidError::Unported`] for
    /// the topology members.
    pub fn merge_point_class(
        &mut self,
        k: &Kernel,
        geometry: &impl ClassGeometry<O>,
        index: usize,
        opt_new_edges: Option<&mut Vec<O>>,
        opt_new_vertices: Option<&mut Vec<O>>,
    ) -> Result<()> {
        self.merge_point_class_in(
            &mut ReadOnly { k, g: geometry },
            index,
            opt_new_edges,
            opt_new_vertices,
        )
    }

    /// [`CurveClassification::merge_point_class`] editing the B-rep behind the
    /// classification object through a [`MergeIntervalBrep`]
    /// ([`PointClassification::merge_into_brep`]): the region, face, edge or vertex
    /// the point classifies to gets (or is) the vertex.
    ///
    /// # Errors
    ///
    /// Those of [`CurveClassification::merge_point_class`], without the deferral of the
    /// edit; [`SolidError::InvalidInput`] for an object the adapter cannot resolve
    /// mutably.
    pub fn merge_point_class_mut(
        &mut self,
        k: &mut Kernel,
        geometry: &mut impl MergeIntervalBrep<O>,
        index: usize,
        opt_new_edges: Option<&mut Vec<O>>,
        opt_new_vertices: Option<&mut Vec<O>>,
    ) -> Result<()> {
        self.merge_point_class_in(
            &mut Mutable { k, g: geometry },
            index,
            opt_new_edges,
            opt_new_vertices,
        )
    }

    /// `MergePointClass` over either kind of adapter.
    pub(super) fn merge_point_class_in(
        &mut self,
        a: &mut impl Imprint<O>,
        index: usize,
        opt_new_edges: Option<&mut Vec<O>>,
        opt_new_vertices: Option<&mut Vec<O>>,
    ) -> Result<()> {
        // get the min point's classification and param value for this interval
        let loc = point_class_loc_by_index(self, index)?;

        // Get the PointClass from the adjacent interval that corresponds to the same
        // location as this one (the first and last have a mate only for closed curves).
        let adjacent = point_class_mate_loc_by_index(a.kernel(), a.geometry(), self, index)?;

        // evaluate the interval's min-point's position in 3 space using the curve
        // definition (gets SSSPoint when available else the curve point)
        let vert_pnt = classify_crv_loc_by_index(a.kernel(), a.geometry(), self, index)?;

        // when the point classifies to an edge - remember that edge
        let (point_class_type, point_class_object) = {
            let pc = self.pc_at(loc)?;
            (pc.point_class(), pc.object())
        };
        let old_edge: Option<O> = if point_class_type == PointClassType::Edge {
            point_class_object
        } else {
            None
        };

        // merge the point classification into its m_pObject's topology structure
        let src_zone_tol_3d = self.src_zone_tol_3d();
        let mut pc = *self.pc_at(loc)?;
        let merged = a.merge_into_object(&mut pc, vert_pnt);
        *self.pc_at_mut(loc)? = pc;
        let merged = merged?;
        let new_edges = merged.new_edges;
        if let Some(vertices) = opt_new_vertices {
            vertices.extend(merged.new_vertices);
        }

        // remember unique new edges
        if let Some(edges) = opt_new_edges {
            for e in &new_edges {
                if !edges.contains(e) {
                    edges.push(*e);
                }
            }
        }

        // propagate classification to adjacent PointClassification
        if let Some(adj) = adjacent {
            let pc = *self.pc_at(loc)?;
            *self.pc_at_mut(adj)? = pc;
        }

        // when a vertex splits an existing edge - set interval m_pObject = One of NewEdges
        if let [new_e1, new_e2] = new_edges[..] {
            let (k, geometry) = (a.kernel(), a.geometry());
            // Not upstream (#29150): the vertices that end each half
            let halves = [
                (new_e1, half_ends(geometry, new_e1)?),
                (new_e2, half_ends(geometry, new_e2)?),
            ];
            // update old edge pointers

            // for every classification interval
            for i in 0..self.size() {
                // update CurveInterval.m_vStart PtClassification EDGE object ptr
                if self.at(i)?.start.object() == old_edge {
                    // use CurveInterval.m_vStart param to figure out to which new edge it
                    // classifies
                    let t = self.at(i)?.start.t_param();
                    if edge_interval(geometry, new_e1)?.contains_value(t, 0.0) {
                        self.at_mut(i)?
                            .start
                            .set_class_object(PointClassType::Edge, Some(new_e1));
                    } else if edge_interval(geometry, new_e2)?.contains_value(t, 0.0) {
                        self.at_mut(i)?
                            .start
                            .set_class_object(PointClassType::Edge, Some(new_e2));
                    } else {
                        return Err(SolidError::intersect(
                            OP_MERGE,
                            IntersectFailure::NotOnSplitEdges { parameter: t },
                        ));
                    }
                }

                // update CurveInterval.m_vEnd PtClassification EDGE ptr
                if self.at(i)?.end.object() == old_edge {
                    let t = self.at(i)?.end.t_param();
                    if edge_interval(geometry, new_e1)?.contains_value(t, 0.0) {
                        self.at_mut(i)?
                            .end
                            .set_class_object(PointClassType::Edge, Some(new_e1));
                    } else if edge_interval(geometry, new_e2)?.contains_value(t, 0.0) {
                        self.at_mut(i)?
                            .end
                            .set_class_object(PointClassType::Edge, Some(new_e2));
                    } else {
                        return Err(SolidError::intersect(
                            OP_MERGE,
                            IntersectFailure::NotOnSplitEdges { parameter: t },
                        ));
                    }
                }

                // update CurveInterval.m_vMid PtClassification EDGE ptr
                if self.at(i)?.mid.object() == old_edge {
                    // Not upstream (#29150): an interval whose two ends are on one half
                    // runs along that half. Upstream drops the midpoint of every interval
                    // on the old edge onto the halves at every split, so a curve along an
                    // edge in n intervals cost n * n / 2 closest-point solves and more;
                    // only an interval whose ends leave it open is dropped now.
                    let by_ends = {
                        let ivl = self.at(i)?;
                        half_between(&ivl.start, &ivl.end, &halves)
                    };
                    let half = if by_ends.is_some() {
                        by_ends
                    } else {
                        k.check_cancelled(OP_MERGE)?;
                        // evaluate interval midPoint position
                        let curve = cc_curve(self, geometry, OP_MERGE)?;
                        let mid_pnt =
                            curve.evaluate_point(k, self.at(i)?.interval.evaluate(0.5))?;
                        half_by_drops(k, geometry, mid_pnt, src_zone_tol_3d, new_e1, new_e2)?
                    };
                    if let Some(half) = half {
                        // update midInterval Classification
                        self.at_mut(i)?
                            .mid
                            .set_class_object(PointClassType::Edge, Some(half));
                    }
                } // end need to update midInterval edge classification check
            } // end iter each classification interval
        } // end split edge with new vertex check

        Ok(())
    }

    /// Cleans up this classification and its homogenized partner `other`
    /// (`SmCurveClassification::CleanupAndValidate`): until no interval passes
    /// `AreCoincidentMaybe`, or is degenerate (then both its ends, and `other`'s, are set
    /// to the lower-dimensional object), removes that interval from both.
    ///
    /// # Errors
    ///
    /// [`IntersectFailure::NoClassObject`] (`SM_ERR`) when `AreCoincidentMaybe` is unsure; [`SolidError::InvalidInput`] when
    /// `other` has fewer intervals; those of
    /// [`CurveClassification::are_coincident_maybe`] and
    /// [`CurveClassification::connect_intervals`].
    pub fn cleanup_and_validate(
        &mut self,
        k: &Kernel,
        geometry: &impl ClassGeometry<O>,
        other: &mut Self,
    ) -> Result<()> {
        // Next cleanup process is to look for coincident-maybe cases and remove them.
        let src_zone_tol_3d = self.src_zone_tol_3d();
        let xsect_tol_3d = xsect_tol_3d_from_zones(k, src_zone_tol_3d, src_zone_tol_3d);

        // Not upstream (#27212): the seam runs proved so far, in this pass and the earlier
        // ones (`geometry` is read only, so each handle names one curve throughout)
        let mut proofs = super::p7::SeamProofs::default();

        // iterate until all intervals fail the AreCoincidentMaybe() test
        let mut done = false;
        while !done {
            done = true;
            // for every interval
            for ii in 0..self.size() {
                // if interval passes AreCoincidentMaybe() test
                let (mut coin, mut end_of_cm) =
                    are_coincident_maybe(k, geometry, self, other, ii, Some(&mut proofs))?;
                if coin == Coincident::Unsure {
                    // This signals an unrecoverable error: unsure only for an end classified
                    // to an edge whose object is not an edge, the classification's object
                    // (rule 9)
                    return Err(crate::error::Failure::new(
                        OP_CLEANUP,
                        IntersectFailure::NoClassObject,
                    )
                    .with_status(crate::error::SM_ERR)
                    .into_error());
                }

                // Another check: degenerate intervals.
                if coin == Coincident::No && self.size() > 1 {
                    let curve = cc_curve(self, geometry, OP_CLEANUP)?;
                    let ivl = self.at(ii)?.interval;
                    let two_points = if curve_is_degenerate(k, Some(curve), &ivl, xsect_tol_3d)? {
                        Some(interval_ends_are_two_points(
                            k,
                            geometry,
                            self.at(ii)?,
                            other.at(ii)?,
                            curve,
                            src_zone_tol_3d.max(other.src_zone_tol_3d()),
                        )?)
                    } else {
                        None
                    };
                    // Not upstream (tangency-labs/solidcore#3700): a piece whose ends are two
                    // points is kept when it lies inside both objects
                    // (`interval_ends_are_two_points`)
                    let kept = two_points == Some(true)
                        && contained_mid(self.at(ii)?.mid.point_class())
                        && contained_mid(other.at(ii)?.mid.point_class());
                    if two_points.is_some() && !kept {
                        coin = Coincident::Yes;
                        // Have to set eEndOfCM: doesn't matter except at ends of CC.
                        end_of_cm = if ii == 0 {
                            IntervalPosition::End
                        } else {
                            IntervalPosition::Start
                        };
                        // Not upstream (tangency-labs/solidcore#3700): an end piece whose ends
                        // are two points is cut off at the curve's end. Upstream's squeeze
                        // gives its range to the neighbour, whose end then lies at the curve's
                        // end, farther than its tolerance from the point it is classified at.
                        // A closed curve's ends are one point, its last end set to its first
                        // start after the merge, so its end pieces keep upstream's squeeze.
                        if two_points == Some(true)
                            && (ii == 0 || ii + 1 == self.size())
                            && !curve.is_closed(k, &curve.natural_interval(), xsect_tol_3d)?
                        {
                            if ii == 0 {
                                end_of_cm = IntervalPosition::Start;
                            } else if ii + 1 == self.size() {
                                end_of_cm = IntervalPosition::End;
                            }
                        }

                        // If Start and End are on different objects, set both to be the
                        // lower-dimensionality object.
                        //
                        // Not upstream (#30044): when one classification picks Start or End by
                        // strictly lower dimensionality and the partner's two ends tie in
                        // dimensionality (e.g. both on the same face), copy the same end on the
                        // tied partner so the collapsed boundary keeps a matched curve-parameter
                        // pair instead of pairing one side's `end` with the other side's `start`.
                        let self_pick = {
                            let ci = self.at(ii)?;
                            object_dimension(ci.start.object())
                                .cmp(&object_dimension(ci.end.object()))
                        };
                        let other_pick = {
                            let ci = other.at(ii)?;
                            object_dimension(ci.start.object())
                                .cmp(&object_dimension(ci.end.object()))
                        };
                        let apply_pick =
                            |ci: &mut CurveInterval<O>, pick: core::cmp::Ordering| match pick {
                                core::cmp::Ordering::Less => ci.end = ci.start,
                                core::cmp::Ordering::Greater => ci.start = ci.end,
                                core::cmp::Ordering::Equal => {}
                            };
                        apply_pick(self.at_mut(ii)?, self_pick.then(other_pick));
                        apply_pick(other.at_mut(ii)?, other_pick.then(self_pick));
                    }
                } // end check for degenerate intervals

                if coin == Coincident::Yes {
                    // remove the interval (allow for deletion of end-intervals); the
                    // statuses are ignored
                    ignore_status(connect_intervals(self, ii, end_of_cm, true))?;
                    ignore_status(connect_intervals(other, ii, end_of_cm, true))?;

                    // start the search all over again
                    done = false;
                    break;
                } // end AreCoincidentMaybe() check
            } // end iter every interval
        } // end iter until all intervals fail the AreCoincidentMaybe() test

        Ok(())
    }
}

/// Moves the classification of boundary `index` from the edge it classifies to onto the
/// edge's nearer vertex when that vertex is within the intersection tolerance of
/// `classify_point` (`sm_ChangeEdgePointClassToNearVertex`), propagating to the mate
/// classification and removing a short interval the move leaves with both ends on the
/// same vertex. Returns `rbChangedToVertexFlag`.
///
/// # Errors
///
/// The errors of `RemovePointClass`, `GetPointClassByIndex` and
/// `GetPointClassMateByIndex`; [`SolidError::Unported`] for the topology members.
pub fn change_edge_point_class_to_near_vertex<O: ClassObject>(
    k: &Kernel,
    geometry: &impl ClassGeometry<O>,
    index: usize,
    cc: &mut CurveClassification<O>,
    classify_point: Point3,
) -> Result<bool> {
    // init output
    let mut changed_to_vertex = false;

    // locals
    let loc = point_class_loc_by_index(cc, index)?;

    // no work - pPC does not classify to an edge
    if cc.pc_at(loc)?.point_class() != PointClassType::Edge {
        return Ok(false);
    }

    // more locals
    let pc = *cc.pc_at(loc)?;
    let edge = pc
        .object()
        .ok_or_else(|| missing_defect(OP_NEAR_VERTEX, PC_NO_OBJECT))?;
    let (edge_vertex1, edge_vertex2) = edge_vertices(geometry, edge)?;
    let p1 = vertex_point(geometry, edge_vertex1)?;
    let p2 = vertex_point(geometry, edge_vertex2)?;
    let dist1 = p1.distance(classify_point);
    let dist2 = p2.distance(classify_point);

    // We should not snap to vertices that are not within tolerances.
    let edge_zone_tol_3d = pc.obj_zone_tol_3d(k, geometry)?;
    let src_zone_tol_3d = pc.src_zone_tol_3d();

    let summed1 = xsect_tol_3d_from_zones(
        k,
        src_zone_tol_3d,
        object_zone_tol_3d(k, geometry, Some(edge_vertex1))?,
    );
    let summed2 = xsect_tol_3d_from_zones(
        k,
        src_zone_tol_3d,
        object_zone_tol_3d(k, geometry, Some(edge_vertex2))?,
    );
    // A pole vertex bounds no material: its tolerance adds nothing, so snap to it only
    // within the curve's own local reach there (docs/booleans.md, "Seams and poles").
    let vertex_tol = |vertex: O, vpt: Point3, dist: f64, summed: f64| -> Result<f64> {
        if dist >= summed || cc.face_known_seam_free() {
            return Ok(summed);
        }
        if !super::p5::pole_of_face(geometry, vertex, cc.face())? {
            return Ok(summed);
        }
        let Some(source) = cc.curve().and_then(|c| geometry.curve(c)) else {
            return Ok(summed);
        };
        let reach = cc.source_reach_at_point(k, geometry, source, vpt)?;
        Ok(reach.contact_tolerance(crate::geom::tol::xsect_tol3d(k, src_zone_tol_3d), summed))
    };
    let xsect_tol_3d1 = vertex_tol(edge_vertex1, p1, dist1, summed1)?;
    let xsect_tol_3d2 = vertex_tol(edge_vertex2, p2, dist2, summed2)?;

    let accepts_native_vertex = |vertex| -> Result<bool> {
        if !cc.native_material_contacts() {
            return Ok(true);
        }
        let Some(marker) =
            crate::intersect::point_class::periodic_trim_witness(k, geometry, vertex)?
        else {
            return Ok(true);
        };
        let Some(curve) = cc.curve().and_then(|curve| geometry.curve(curve)) else {
            return Ok(true);
        };
        let Some(support) = crate::curve::contact::NativeSupport::curve(curve, &cc.interval())
        else {
            return Ok(true);
        };
        let zone = object_zone_tol_3d(k, geometry, Some(vertex))?.max(edge_zone_tol_3d);
        Ok(!marker.excluded_by(
            k,
            &support,
            src_zone_tol_3d,
            zone,
            cc.native_foreign_support(),
        ))
    };
    // when target_point is closer to pEdgeVertex1 and within tolerance
    if dist1 < dist2 && dist1 < xsect_tol_3d1 && accepts_native_vertex(edge_vertex1)? {
        // inform the public that the classification was modified
        changed_to_vertex = true;

        // set pPC and its mate's PointClassification to classify to the pEdgeVertex1 vertex
        let pc_mut = cc.pc_at_mut(loc)?;
        pc_mut.set_class_object(PointClassType::Vertex, Some(edge_vertex1));
        pc_mut.set_gap_3d(dist1);
        let moved = *pc_mut;

        if let Some(mate) = point_class_mate_loc_by_index(k, geometry, cc, index)? {
            *cc.pc_at_mut(mate)? = moved;
        }
    }
    // when target_point is closer to pEdgeVertex2 and within tolerance
    else if dist2 <= dist1 && dist2 < xsect_tol_3d2 && accepts_native_vertex(edge_vertex2)? {
        // inform the public that the classification was modified
        changed_to_vertex = true;

        // set pPC and its mate's PointClassification to classify to the pEdgeVertex2 vertex
        let pc_mut = cc.pc_at_mut(loc)?;
        pc_mut.set_class_object(PointClassType::Vertex, Some(edge_vertex2));
        pc_mut.set_gap_3d(dist2);
        let moved = *pc_mut;

        if let Some(mate) = point_class_mate_loc_by_index(k, geometry, cc, index)? {
            *cc.pc_at_mut(mate)? = moved;
        }
    }

    // Check to see if change created a short interval with both ends classified to the
    // same vertex; remember to check intervals on both sides of this point classification
    if changed_to_vertex {
        // locals - look for Vertex objects on the other ends of adjacent intervals
        let pc_last_loc = if index > 0 {
            Some(point_class_loc_by_index(cc, index - 1)?)
        } else {
            None
        };
        let pc_next_loc = if index < cc.size() {
            Some(point_class_loc_by_index(cc, index + 1)?)
        } else {
            None
        };
        let vertex = cc.pc_at(loc)?.object();
        let vertex_last = match pc_last_loc {
            Some(l) if cc.pc_at(l)?.point_class() == PointClassType::Vertex => {
                cc.pc_at(l)?.object()
            }
            _ => None,
        };
        let vertex_next = match pc_next_loc {
            Some(l) if cc.pc_at(l)?.point_class() == PointClassType::Vertex => {
                cc.pc_at(l)?.object()
            }
            _ => None,
        };

        // when next interval has both ends classifying to the same vertex and is not meant
        // to be a closed interval. note: review next interval first in case both intervals
        // have to be removed
        let edge_xsect_tol_3d = xsect_tol_3d_from_zones(k, edge_zone_tol_3d, edge_zone_tol_3d);
        if vertex == vertex_next
            && curve_is_degenerate(
                k,
                edge_curve(geometry, edge)?,
                &cc.at(index)?.interval,
                edge_xsect_tol_3d,
            )?
        {
            // init then remove the interval (end intervals can end up being set to
            // SM_IP_UNKNOWN)
            let ivl = cc.at_mut(index)?;
            ivl.mid.set_class_object(PointClassType::Unknown, None);

            // Don't remove a PointClass at the end, remove an interior one if possible.
            let bigger_gap_start = ivl.start.deviation() > ivl.end.deviation();

            let which = if index == 0 {
                IntervalPosition::End
            } else if index == cc.size() || bigger_gap_start {
                IntervalPosition::Start
            } else {
                IntervalPosition::End
            };

            // (RemovePointClass is called without SER: its status is ignored)
            ignore_status(cc.remove_point_class(index, which))?;
        } // end when next interval has both ends classifying to the same vertex

        // when previous interval has both ends classifying to the same vertex
        if let Some(prev) = index.checked_sub(1) {
            if vertex == vertex_last
                && curve_is_degenerate(
                    k,
                    edge_curve(geometry, edge)?,
                    &cc.at(prev)?.interval,
                    edge_xsect_tol_3d,
                )?
            {
                let ivl = cc.at_mut(prev)?;
                ivl.mid.set_class_object(PointClassType::Unknown, None);

                let bigger_gap_start = ivl.start.deviation() > ivl.end.deviation();

                let which = if index <= 1 {
                    IntervalPosition::End
                } else if index > cc.size() || bigger_gap_start {
                    IntervalPosition::Start
                } else {
                    IntervalPosition::End
                };

                ignore_status(cc.remove_point_class(prev, which))?;
            } // end when previous interval has both ends classifying to the same vertex
        }
    } // end need to review intervals after pointClassification change check

    // no changes made - all done
    Ok(changed_to_vertex)
}

/// Aligns two classifications of one common curve by squeezing out an interval end that
/// maps to different intervals of the other classification, or an interval that maps to a
/// single boundary of the other (`sm_FixProblemsBySqueezing`), restarting the scan after
/// each squeeze of `cc`.
///
/// # Errors
///
/// `ConnectIntervals`' errors; [`SolidError::InvalidInput`] for intervals of `other`
/// that do not exist; [`SolidError::Unported`] for the zone tolerances of topology
/// objects.
pub fn fix_problems_by_squeezing<O: ClassObject>(
    k: &Kernel,
    geometry: &impl ClassGeometry<O>,
    cc: &mut CurveClassification<O>,
    other: &mut CurveClassification<O>,
) -> Result<()> {
    // upstream recurses after a squeeze of cc; restarting the scan here visits the same
    // intervals in the same order
    // Bound (see the Deviations line): every squeeze of `cc` removes an interval, so more
    // restarts than it had intervals mean upstream would recurse without end.
    let allowed = cc.size().saturating_add(1);
    let mut restarts_left = allowed;
    'restart: loop {
        // for every CurveClass Interval
        for ii in 0..cc.size() {
            let civl = *cc.at(ii)?;
            let start_obj_zone_tol_3d = civl.start.obj_zone_tol_3d(k, geometry)?;
            let end_obj_zone_tol_3d = civl.end.obj_zone_tol_3d(k, geometry)?;

            // classify ThisCurve Interval BeginPoint against OtherCurve
            let found1 = match other.find_interval(
                k,
                geometry,
                civl.interval.min(),
                BIG_DOUBLE,
                start_obj_zone_tol_3d,
            ) {
                Ok(f) => f,
                Err(e) if e.is_unported_or_cancelled() => return Err(e),
                Err(_) => continue,
            };

            // classify ThisCurve Interval EndPoint against OtherCurve
            let found2 = match other.find_interval(
                k,
                geometry,
                civl.interval.max(),
                BIG_DOUBLE,
                end_obj_zone_tol_3d,
            ) {
                Ok(f) => f,
                Err(e) if e.is_unported_or_cancelled() => return Err(e),
                Err(_) => continue,
            };

            let (mut index1, mut position1) = (found1.index, found1.position);
            let (mut index2, mut position2) = (found2.index, found2.position);

            // When classifying a param that lies on an Interval boundary (expected case),
            // its possible that the param can be classified to the lastInterval's endPoint
            // or the nextIntervals StartPoint. Make sure that beginPoints map to
            // BeginPoints and EndPoints map to EndPoints.
            if position2 == IntervalPosition::Start && index2 > index1 {
                position2 = IntervalPosition::End;
                index2 -= 1;
            }
            if position1 == IntervalPosition::End && index1 < index2 {
                position1 = IntervalPosition::Start;
                index1 += 1;
            }

            // Now both classifications should be mapped to same interval. If Not: try
            // heuristic to fix things: remove OtherCurve boundaryPoint to merge two
            // OtherCurve intervals.

            // when ThisCurve interval EndPoints map to different OtherCurve Intervals
            if index1 != index2 {
                // get OtherCurve intervals containing thisCurve Interval endPoints
                let len1 = other.at(index1)?.interval.length();
                let len2 = other.at(index2)?.interval.length();

                // For the shortest OtherCurve interval
                let shortest_index = if len1 < len2 { index1 } else { index2 };

                // select the otherCurve interval end to squeeze: when ends are connected to
                // different kinds of topology save the end connected to most specific
                // topology, else save the end with the best tolerance.
                let squeeze_pos = other.find_best_squeeze_end(shortest_index)?;

                // remove eSqueezePos end of lShortestIndex to merge two intervals into one
                // (SER)
                connect_intervals(other, shortest_index, squeeze_pos, false)?;
            }
            // else when: ThisCurve Interval endPoints map to the same OtherCurve boundary
            // Point - remove ThisCurve Interval treating it like a zero length object
            else if position1 == position2
                && (position1 == IntervalPosition::Start || position2 == IntervalPosition::End)
            {
                // Select ThisCurve IntervalEndPoint with worst tolerance
                let squeeze_pos = cc.find_best_squeeze_end(ii)?;

                // squeeze Selected ThisCurve IntervalEndPoint to its other endPoint
                // location (SER)
                connect_intervals(cc, ii, squeeze_pos, true)?;

                // after modifying ThisCurve - start over
                restarts_left = restarts_left.checked_sub(1).ok_or_else(|| {
                    SolidError::intersect(
                        OP_SQUEEZE,
                        IntersectFailure::RepairDidNotSettle { restarts: allowed },
                    )
                })?;
                continue 'restart;
            } // end thisCurveInterval is equivalent to zero length
        } // end iter every CurveClass interval

        // all done
        return Ok(());
    }
}

/// Not upstream (#18065): interval `index` runs along edge `edge` once the edge's tolerance is
/// raised to `tolerance` ([`CurveClassification::classify_edge_interval`]): a certified upper
/// bound of the distance between the interval's curve and the edge, past the intersection
/// tolerance and within the tolerance of a vertex of the edge whose ball holds an end of the
/// interval ([`tail_gap_within_vertex_ball`]). The caller raises the edge
/// ([`crate::topology::edge::set_tolerance`], only if larger, cascading to its vertices: the
/// edge's other vertex can rise to `tolerance` too) and then classifies the interval
/// ([`CurveClassification::set_edge_interval`]), or leaves it unclassified.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EdgeToleranceRaise<O> {
    /// The interval's index in the classification.
    pub index: usize,
    /// The edge handle the interval runs along.
    pub edge: O,
    /// The tolerance the edge needs.
    pub tolerance: f64,
    /// For the interval's start and end, the parameter on the edge of one that was
    /// unclassified and lies on it.
    pub unclassified: [Option<f64>; 2],
}

impl<O: ClassObject> CurveClassification<O> {
    /// Classify interval `index`, whose two ends lie on one face boundary edge, as on that
    /// edge (the fork's `SmCurveClassification::ClassifyEdgeInterval`, WR-305): when the
    /// interval and the edge are both straight, when both ends lie within the intersection
    /// tolerance of the edge's line (the distance to a line is convex along the interval, so
    /// its ends bound it); otherwise when the interval's ends are farther than that tolerance
    /// apart and the whole curve over the interval and the edge piece between its ends are
    /// proved within the intersection tolerance of each other on enclosures
    /// ([`curve_piece_runs_along_edge`]; the fork reads the midpoint only, a sample that also
    /// takes a curve bowing far off the edge between its ends, or a piece no longer than the
    /// tolerance, a point at it, crossing the edge). Both ends
    /// are on edge `E` when each classifies to `E` or to one of its two vertices and at least
    /// one to `E` itself. An interval whose midpoint is already classified, and a 2D
    /// classification curve's, is left as it is.
    ///
    /// Not upstream: an end the edge
    /// intersections left unclassified counts as on `E` when its point is within the intersection tolerance of `E`, farther than that from both
    /// vertices of `E`, the curve is tangent to `E` at both ends of the interval
    /// ([`tangent_to_edge_at_ends`]), and the whole curve over the interval is proved within that
    /// tolerance of `E` on enclosures ([`piece_within_band`]); it is then classified to
    /// `E` with its parameter on `E`. The tangency keeps out a curve that crosses `E` at the
    /// interval's classified end and stops a hair past it: a piece that short lies within the
    /// band whatever its angle to `E`. A curve that runs along an edge and ends on it without
    /// crossing it (an arc 1.4e-11 from another arc, ending 2.8e-5 short of that arc's
    /// corner) has no intersection there. Such an interval can have one end on a vertex and
    /// the other unclassified: `E` is then each edge of the classification's face at that
    /// vertex in turn.
    ///
    /// Not upstream (#18065): a curved interval not proved within the band, with an end in the
    /// ball of a vertex of `E` wider than the band, is returned as an [`EdgeToleranceRaise`]
    /// when its certified distance from `E` is within that vertex's tolerance
    /// ([`tail_gap_within_vertex_ball`]; typically a round's arc leaving a straight edge
    /// tangentially at its end); it is left unclassified for the caller to raise `E` and
    /// classify it. A certified distance below the band classifies it here. Every candidate
    /// edge is tried before a raise is returned: an edge the interval runs along as it is wins
    /// over one that needs a raise, and of those the first in candidate order is returned.
    /// A classification that may not set tolerances ([`Self::ok_to_set_tolerance`] false, as
    /// the seam checks) never gets a raise: such an interval is left unclassified, for the
    /// face classification, and no B-rep tolerance changes.
    ///
    /// # Errors
    ///
    /// An unresolved handle; those of the evaluations and the drops to the edge.
    #[must_use = "a returned raise leaves the interval unclassified until it is applied"]
    pub fn classify_edge_interval(
        &mut self,
        k: &Kernel,
        geometry: &impl ClassGeometry<O>,
        index: usize,
    ) -> Result<Option<EdgeToleranceRaise<O>>> {
        let ivl = *self.at(index)?;

        // the edge one of the interval's ends classifies to
        let edge = if ivl.start.point_class() == PointClassType::Edge {
            ivl.start.object()
        } else if ivl.end.point_class() == PointClassType::Edge {
            ivl.end.object()
        } else {
            None
        };

        // no work - Mid already classified, or a 2D classification curve
        if ivl.mid.point_class() != PointClassType::Unknown
            || cc_curve(self, geometry, OP_EDGE_INTERVAL)?.dim() != 3
        {
            return Ok(None);
        }

        // the edge one of the interval's ends classifies to; else (not upstream) the face's
        // edges at a vertex one end classifies to, when the other end is unclassified
        let mut candidates: Vec<O> = edge.into_iter().collect();
        let any_unclassified = [&ivl.start, &ivl.end]
            .iter()
            .any(|end| end.point_class() == PointClassType::Unknown);
        let mut between_distinct_vertices = false;
        if candidates.is_empty() && any_unclassified {
            if let Some((fb, EntityRef::Face(f))) =
                self.face().and_then(|face| geometry.topology_entity(face))
            {
                for end in [&ivl.start, &ivl.end] {
                    let (PointClassType::Vertex, Some(vertex)) = (end.point_class(), end.object())
                    else {
                        continue;
                    };
                    let (vb, v) = vertex_of(geometry, vertex, "SmVertex::GetEdges")?;
                    if !core::ptr::eq(vb, fb) {
                        continue;
                    }
                    for e in topo_vertex::edges(vb, v, Some(f))? {
                        if let Some(h) = geometry.topology_handle_in(vb, EntityRef::Edge(e)) {
                            candidates.push(h);
                        }
                    }
                }
            }
        } else if candidates.is_empty() {
            // When both ends classify to distinct vertices of the face (e.g. a short edge
            // whose curve-edge overlap was absorbed into its endpoint vertices), check any
            // boundary edge of the face joining those two vertices.
            if let (
                Some((fb, EntityRef::Face(f))),
                (PointClassType::Vertex, Some(start_v)),
                (PointClassType::Vertex, Some(end_v)),
            ) = (
                self.face().and_then(|face| geometry.topology_entity(face)),
                (ivl.start.point_class(), ivl.start.object()),
                (ivl.end.point_class(), ivl.end.object()),
            ) {
                let (sb, sv) = vertex_of(geometry, start_v, "SmVertex::GetEdges")?;
                let (eb, ev) = vertex_of(geometry, end_v, "SmVertex::GetEdges")?;
                if core::ptr::eq(sb, fb) && core::ptr::eq(eb, fb) && sv != ev {
                    for e in topo_vertex::common_edges(fb, sv, Some(ev), Some(f))? {
                        if let Some(h) = geometry.topology_handle_in(fb, EntityRef::Edge(e)) {
                            candidates.push(h);
                            between_distinct_vertices = true;
                        }
                    }
                }
            }
        }

        let mut first_raise = None;
        for edge in candidates {
            // an edge with no 3D curve proves nothing: no interval runs along it (the curve
            // found here is the one every test below uses)
            let Some(target) = edge_curve(geometry, edge)? else {
                continue;
            };
            let Some((unclassified, short_at_same_vertex)) =
                self.ends_on_edge(k, geometry, (edge, target), index, &ivl)?
            else {
                continue;
            };
            let source_zone = src_zone_tol_3d_of(k, Some(&*self));
            let edge_zone = object_zone_tol_3d(k, geometry, Some(edge))?;
            let xsect_tol_3d = xsect_tol_3d_from_zones(k, source_zone, edge_zone);
            // Not upstream (#39486): no interval runs along an edge proved clear of the other
            // surface, as `edge_solutions` finds no contact with it.
            if let Some((support, zone)) = self.native_foreign_support() {
                if crate::curve::contact::spline_outside_surface(
                    k,
                    target,
                    edge_zone,
                    support,
                    zone.max(source_zone),
                )? {
                    continue;
                }
            }

            // Not upstream (#15718): both curves straight. The interval runs along the edge
            // when both its ends lie within the intersection tolerance of the edge's line
            // ([`straight_run_on_line`], a certificate, not a sample).
            let curve = cc_curve(self, geometry, OP_EDGE_INTERVAL)?;
            let straight = matches!(curve.kind(), CurveKind::Line(_))
                && matches!(target.kind(), CurveKind::Line(_));
            let on_edge = if straight {
                let edge_ivl = edge_interval(geometry, edge)?;
                straight_run_on_line(k, curve, &ivl.interval, target, &edge_ivl, xsect_tol_3d)?
            } else if short_at_same_vertex {
                // `ends_on_edge` already certified `piece_within_band` over the full piece
                // for this short tangent stub leaving a vertex along an incident edge.
                k.work_counters.add_curved_edge_run();
                true
            } else if between_distinct_vertices {
                // Both ends already match this boundary edge's two distinct vertices, so
                // prove directly against the edge's full interval even when the edge is
                // shorter than the combined intersection tolerance.
                let edge_ivl = edge_interval(geometry, edge)?;
                let runs =
                    curve_runs_along(k, curve, &ivl.interval, target, &edge_ivl, xsect_tol_3d)?;
                if runs {
                    k.work_counters.add_curved_edge_run();
                }
                runs
            } else {
                curve_piece_runs_along_edge(
                    k,
                    geometry,
                    (edge, target),
                    curve,
                    &ivl.interval,
                    xsect_tol_3d,
                )?
            };

            if on_edge {
                if let Some((support, zone)) = self.native_foreign_support() {
                    crate::curve::contact::note_misread_boundary(
                        k,
                        target,
                        edge_zone,
                        support,
                        zone.max(source_zone),
                    )?;
                }
                self.mark_edge_interval(index, edge, unclassified)?;
                return Ok(None);
            }
            // Not upstream (#18065): a curved piece leaving the edge tangentially into the ball
            // of one of its vertices, past the band but within that vertex's tolerance
            if !straight {
                // a classification that may not set tolerances (the seam checks) gets
                // no raise: the interval is left for the face classification
                let raises = first_raise.is_none() && self.ok_to_set_tolerance();
                if let Some(gap) = tail_gap_within_vertex_ball(
                    k,
                    geometry,
                    (edge, target),
                    curve,
                    &ivl.interval,
                    xsect_tol_3d,
                    raises,
                )? {
                    if gap < xsect_tol_3d {
                        // proved within the band after all (a finer cut than `curve_runs_along`'s)
                        self.mark_edge_interval(index, edge, unclassified)?;
                        k.work_counters.add_curved_edge_run();
                        return Ok(None);
                    }
                    if raises {
                        first_raise = Some(EdgeToleranceRaise {
                            index,
                            edge,
                            tolerance: gap,
                            unclassified,
                        });
                    }
                }
            }
        }
        Ok(first_raise)
    }

    /// Not upstream (#29376): a certified upper bound of the distance between the curve over
    /// interval `index` and the piece of the open edge handle `edge` between the drops of the
    /// interval's two ends, each point of either within the bound of the other
    /// ([`run_along_gap_bound`], on enclosures, never on samples), with the two drops'
    /// parameters on the edge, the interval's start first. `None` for a 2D classification
    /// curve, an edge that is closed or has no 3D curve, an interval whose ends are within
    /// `tol` of each other, a failed drop, two drops at one parameter, or a curve of a kind
    /// with no enclosure. When an end drops `reach` or farther from the edge the bound is
    /// not computed and is given as infinite: no bound under `reach` exists then.
    ///
    /// # Errors
    ///
    /// An unresolved handle or an index out of range; those of the evaluations and drops.
    pub(crate) fn interval_gap_from_edge(
        &self,
        k: &Kernel,
        geometry: &impl ClassGeometry<O>,
        index: usize,
        edge: O,
        tol: f64,
        reach: f64,
    ) -> Result<Option<(f64, [f64; 2])>> {
        let ivl = *self.at(index)?;
        let curve = cc_curve(self, geometry, OP_EDGE_INTERVAL)?;
        if curve.dim() != 3 || closed_edge(geometry, edge)? {
            return Ok(None);
        }
        let Some(target) = edge_curve(geometry, edge)? else {
            return Ok(None);
        };
        let ends = [
            curve.evaluate_point(k, ivl.interval.min())?,
            curve.evaluate_point(k, ivl.interval.max())?,
        ];
        // written so that a NaN distance refuses
        if ends[0].distance(ends[1]).partial_cmp(&tol) != Some(core::cmp::Ordering::Greater) {
            return Ok(None);
        }
        let mut params = [0.0; 2];
        let mut far = false;
        for (p, s) in ends.into_iter().zip(params.iter_mut()) {
            let Some((d, param)) = drop_onto_edge(k, geometry, (edge, target), p, tol)? else {
                return Ok(None);
            };
            // written so that a NaN distance counts as far
            far |= d.partial_cmp(&reach) != Some(core::cmp::Ordering::Less);
            *s = param;
        }
        let [s0, s1] = params;
        if !(s0 < s1 || s1 < s0) {
            return Ok(None);
        }
        if far {
            return Ok(Some((f64::INFINITY, params)));
        }
        let gap = run_along_gap_bound(
            k,
            curve,
            &ivl.interval,
            target,
            &Extent1d::from_min_max(s0.min(s1), s0.max(s1)),
            tol,
        )?;
        Ok(gap.map(|g| (g, params)))
    }

    /// Not upstream (#29376): for the start and the end of interval `index`, whether the
    /// curve there runs parallel to the curve of edge handle `edge` at the parameter of
    /// `params` that end drops onto, either way, within the angle tolerance
    /// ([`are_parallel`]); `false` for a zero or non-finite tangent, or an edge with no 3D
    /// curve. Each tangent is read from inside the piece, as [`tangent_to_edge_at_ends`]
    /// reads it.
    ///
    /// # Errors
    ///
    /// An unresolved handle or an index out of range; those of the evaluations.
    pub(crate) fn interval_tangent_to_edge(
        &self,
        k: &Kernel,
        geometry: &impl ClassGeometry<O>,
        index: usize,
        edge: O,
        [s0, s1]: [f64; 2],
    ) -> Result<[bool; 2]> {
        let ivl = *self.at(index)?;
        let curve = cc_curve(self, geometry, OP_EDGE_INTERVAL)?;
        let Some(target) = edge_curve(geometry, edge)? else {
            return Ok([false; 2]);
        };
        let tangent = |c: &Curve, u: f64, from_left: bool| -> Result<Option<Vec3>> {
            let d = c.evaluate(k, u, 1, from_left, true)?;
            Ok(d.get(1)
                .copied()
                .filter(|v| v.x.is_finite() && v.y.is_finite() && v.z.is_finite()))
        };
        let mut out = [false; 2];
        for ((t, t_left, s, s_left), slot) in [
            (ivl.interval.min(), true, s0, s0 < s1),
            (ivl.interval.max(), false, s1, s1 < s0),
        ]
        .into_iter()
        .zip(out.iter_mut())
        {
            *slot = match (tangent(curve, t, t_left)?, tangent(target, s, s_left)?) {
                (Some(a), Some(b)) => are_parallel(a, b, None),
                _ => false,
            };
        }
        Ok(out)
    }

    /// Not upstream (#29376): classify interval `index` as on edge `edge`, whose tolerance
    /// the caller has raised to the interval's certified distance from it
    /// ([`Self::interval_gap_from_edge`], which gave `params`). An end within the tolerance
    /// of one of the edge's vertices is on that vertex; any other end is on the edge at its
    /// parameter in `params`.
    ///
    /// # Errors
    ///
    /// An unresolved handle or an index out of range; those of the evaluations.
    pub(crate) fn set_interval_on_edge(
        &mut self,
        k: &Kernel,
        geometry: &impl ClassGeometry<O>,
        index: usize,
        edge: O,
        params: [f64; 2],
    ) -> Result<()> {
        let ivl = *self.at(index)?;
        let curve = cc_curve(self, geometry, OP_EDGE_INTERVAL)?;
        let ends = [
            curve.evaluate_point(k, ivl.interval.min())?,
            curve.evaluate_point(k, ivl.interval.max())?,
        ];
        let (eb, e) = edge_of(geometry, edge, "SmEdge::GetStartVertex")?;
        let mut at_vertex: [Option<O>; 2] = [None; 2];
        for v in [
            topo_edge::start_vertex(eb, e)?,
            topo_edge::end_vertex(eb, e)?,
        ]
        .into_iter()
        .flatten()
        {
            let (vt, vp) = (topo_vertex::tolerance(eb, v)?, topo_vertex::point(eb, v)?);
            for (p, slot) in ends.iter().zip(at_vertex.iter_mut()) {
                if slot.is_none() && p.distance(vp) <= vt {
                    *slot = geometry.topology_handle_in(eb, EntityRef::Vertex(v));
                }
            }
        }
        let at = self.at_mut(index)?;
        at.mid.set_class_object(PointClassType::Edge, Some(edge));
        for ((pc, vertex), param) in [&mut at.start, &mut at.end]
            .into_iter()
            .zip(at_vertex)
            .zip(params)
        {
            if let Some(vertex) = vertex {
                pc.set_class_object(PointClassType::Vertex, Some(vertex));
            } else {
                pc.set_class_object(PointClassType::Edge, Some(edge));
                pc.set_t_param(param, false);
            }
        }
        Ok(())
    }

    /// Classify interval `raise.index` as on edge `raise.edge`, with each end
    /// [`Self::classify_edge_interval`] found unclassified on it at its parameter there. The
    /// caller of a raise ([`EdgeToleranceRaise::tolerance`]) calls it once the edge's tolerance
    /// is raised, and only then: the interval is on the edge at the raised tolerance only.
    ///
    /// # Errors
    ///
    /// An interval index out of range.
    pub fn set_edge_interval(&mut self, raise: &EdgeToleranceRaise<O>) -> Result<()> {
        self.mark_edge_interval(raise.index, raise.edge, raise.unclassified)
    }

    /// Classify interval `index` as on `edge`, each end unclassified before and on the edge at
    /// its parameter `unclassified` there.
    fn mark_edge_interval(
        &mut self,
        index: usize,
        edge: O,
        unclassified: [Option<f64>; 2],
    ) -> Result<()> {
        let at = self.at_mut(index)?;
        at.mid.set_class_object(PointClassType::Edge, Some(edge));
        for (pc, param) in [
            (&mut at.start, unclassified[0]),
            (&mut at.end, unclassified[1]),
        ] {
            if let Some(param) = param {
                pc.set_class_object(PointClassType::Edge, Some(edge));
                pc.set_t_param(param, false);
            }
        }
        Ok(())
    }

    /// Whether both ends of interval `ivl` (at `index`) lie on `edge` (see
    /// [`Self::classify_edge_interval`]), and for each of them, start and end, that was
    /// unclassified and lies on it its parameter on `edge`, together with whether the
    /// unclassified end lay within the intersection tolerance of the same vertex that
    /// classified the opposite end of `ivl` (a short tangent stub at a free curve end whose
    /// drop lands strictly inside an open `edge`, tangency-labs/solidcraft#45200). `None`
    /// when an end is elsewhere, when neither end is classified, when an unclassified end is
    /// within the intersection tolerance of any other vertex of `edge` (it would be on that
    /// vertex, not inside the edge), when an unclassified curve end only stopped because it
    /// exited the classifying face's own UV domain strictly past `edge`
    /// ([`Self::end_exits_face_domain`]), or when with an unclassified end the curve is not
    /// tangent to `edge` at both ends of the interval ([`tangent_to_edge_at_ends`]) or not
    /// proved within that tolerance of `edge` as a whole ([`piece_within_band`]). `edge_crv`
    /// is the curve of `edge`.
    fn ends_on_edge(
        &self,
        k: &Kernel,
        geometry: &impl ClassGeometry<O>,
        (edge, edge_crv): (O, &Curve),
        index: usize,
        ivl: &CurveInterval<O>,
    ) -> Result<Option<([Option<f64>; 2], bool)>> {
        let (eb, e) = edge_of(geometry, edge, "SmEdge::GetStartVertex")?;
        let vertex_handle = |v: Option<VertexId>| {
            v.and_then(|v| geometry.topology_handle_in(eb, EntityRef::Vertex(v)))
        };
        let (start_v, end_v) = (
            topo_edge::start_vertex(eb, e)?,
            topo_edge::end_vertex(eb, e)?,
        );
        let (start_vertex, end_vertex) = (vertex_handle(start_v), vertex_handle(end_v));
        let classified_edge_vertex = |pc: &PointClassification<O>| -> Option<VertexId> {
            (pc.point_class() == PointClassType::Vertex)
                .then(|| pc.object())
                .flatten()
                .and_then(|o| {
                    if Some(o) == start_vertex {
                        start_v
                    } else if Some(o) == end_vertex {
                        end_v
                    } else {
                        None
                    }
                })
        };
        let xsect_tol_3d = xsect_tol_3d_from_zones(
            k,
            src_zone_tol_3d_of(k, Some(self)),
            object_zone_tol_3d(k, geometry, Some(edge))?,
        );
        let curve = cc_curve(self, geometry, OP_EDGE_INTERVAL)?;
        let mut unclassified = [None; 2];
        let mut short_at_same_vertex = false;
        let ends = [
            (&ivl.start, ivl.interval.min(), &ivl.end),
            (&ivl.end, ivl.interval.max(), &ivl.start),
        ];
        for ((end, t, opposite), flag) in ends.into_iter().zip(unclassified.iter_mut()) {
            let on_edge = (end.point_class() == PointClassType::Edge && end.object() == Some(edge))
                || (end.point_class() == PointClassType::Vertex
                    && end.object().is_some()
                    && (end.object() == start_vertex || end.object() == end_vertex));
            if on_edge {
                continue;
            }
            // (not upstream) an unclassified end on the edge, clear of its vertices — or, at
            // a free end of a short tangent stub leaving one vertex of an open edge, strictly
            // inside that edge past the same vertex (tangency-labs/solidcraft#45200).
            if end.point_class() != PointClassType::Unknown {
                return Ok(None);
            }
            let p = curve.evaluate_point(k, t)?;
            let Some((d, param)) = drop_onto_edge(k, geometry, (edge, edge_crv), p, xsect_tol_3d)?
            else {
                return Ok(None);
            };
            if d.is_nan() || d >= xsect_tol_3d {
                return Ok(None);
            }
            // The stub is the whole curve. The first or last piece of a longer one is part of a
            // cut that runs on across the face, and stays one: rounds that cross close to a
            // chamfer's edge leave their vertex along the edge like that.
            let whole_curve = self.size() == 1;
            let opposite_v = classified_edge_vertex(opposite);
            for v in [start_v, end_v].into_iter().flatten() {
                let gap = topo_vertex::point(eb, v)?.distance(p);
                if gap.is_nan() {
                    return Ok(None);
                }
                if gap <= xsect_tol_3d {
                    let same_vertex_stub =
                        start_v != end_v && whole_curve && opposite_v == Some(v) && d < gap;
                    if !same_vertex_stub {
                        return Ok(None);
                    }
                    short_at_same_vertex = true;
                }
            }
            *flag = Some(param);
        }
        let (t0, t1) = (ivl.interval.min(), ivl.interval.max());
        let (params, uncl_end) = match unclassified {
            [None, None] => return Ok(Some((unclassified, false))),
            [Some(_), Some(_)] => return Ok(None),
            // the classified end's parameter on the edge, for the proof over the interval
            [Some(s0), None] => {
                let p = curve.evaluate_point(k, t1)?;
                let Some((_, s1)) = drop_onto_edge(k, geometry, (edge, edge_crv), p, xsect_tol_3d)?
                else {
                    return Ok(None);
                };
                ([s0, s1], (t0, s0, false))
            }
            [None, Some(s1)] => {
                let p = curve.evaluate_point(k, t0)?;
                let Some((_, s0)) = drop_onto_edge(k, geometry, (edge, edge_crv), p, xsect_tol_3d)?
                else {
                    return Ok(None);
                };
                ([s0, s1], (t1, s1, true))
            }
        };
        if short_at_same_vertex && !(params[0] < params[1] || params[1] < params[0]) {
            return Ok(None);
        }
        let (t_uncl, s_uncl, at_max) = uncl_end;
        if self.end_exits_face_domain(
            k,
            geometry,
            (curve, index, t_uncl, at_max),
            (edge_crv, s_uncl),
        )? {
            return Ok(None);
        }
        // A curve that crosses the edge at one end of a short interval keeps the whole piece
        // within the band too, so the piece runs along the edge only when it leaves neither
        // end across it: tangent to the edge at both
        if !tangent_to_edge_at_ends(k, (curve, [t0, t1]), (edge_crv, params))? {
            return Ok(None);
        }
        let proved = piece_within_band(k, curve, &ivl.interval, edge_crv, params, xsect_tol_3d)?;
        Ok(proved.then_some((unclassified, short_at_same_vertex)))
    }

    /// Not upstream (#22137): whether the unclassified end `t_uncl` (`at_max` true at the upper
    /// end of interval `index`) of `curve` only stopped there because `curve` exited the
    /// classifying face's own UV domain across a side strictly past `edge_crv` at `s_uncl`.
    ///
    /// A surface-surface intersection curve is clipped to each face's UV domain, which may be
    /// padded past the face's trim loop (for instance by STEP import). When a curve meets a
    /// boundary edge tangentially and curves out of the face, clipping at a padded side within
    /// the intersection tolerance leaves a short arc whose whole clipped length stays inside the
    /// band and angle tolerance of the edge. Its unclassified end lies on that domain side
    /// strictly past the edge while the curve's outward tangent crosses out of the domain;
    /// promoting such an end onto the edge imprints a dangling spur into the partner face.
    fn end_exits_face_domain(
        &self,
        k: &Kernel,
        geometry: &impl ClassGeometry<O>,
        (curve, index, t_uncl, at_max): (&Curve, usize, f64, bool),
        (edge_crv, s_uncl): (&Curve, f64),
    ) -> Result<bool> {
        let at_curve_end = if at_max {
            index + 1 == self.size()
        } else {
            index == 0
        };
        if !at_curve_end {
            return Ok(false);
        }
        let Some((fb, EntityRef::Face(f))) =
            self.face().and_then(|face| geometry.topology_entity(face))
        else {
            return Ok(false);
        };
        let face_rec = fb.face(f)?;
        let Some(raw_surface) = face_rec.surface.as_ref() else {
            return Ok(false);
        };
        let domain = face_rec.uv_domain;
        if domain.is_init() || domain.has_negative_area() {
            return Ok(false);
        }
        let p = curve.evaluate_point(k, t_uncl)?;
        let q = edge_crv.evaluate_point(k, s_uncl)?;
        let d_edge = p.distance(q);
        if !(d_edge.is_finite() && d_edge > 0.0) {
            return Ok(false);
        }
        let eval = curve.evaluate(k, t_uncl, 1, !at_max, true)?;
        let Some(&deriv) = eval.get(1) else {
            return Ok(false);
        };
        let t_out = if at_max { deriv } else { -deriv };
        if !(t_out.x.is_finite() && t_out.y.is_finite() && t_out.z.is_finite()) {
            return Ok(false);
        }
        let mut surface = raw_surface.clone_for_evaluation()?;
        let _ = surface.set_owner(None);
        point_exits_surface_domain(k, &surface, &domain, (p, q, d_edge), t_out)
    }
}

/// Drops `point` onto `surface` over `domain` with optional `guess_uv`, returning `None` on
/// ordinary drop failures while propagating unported and cancellation errors.
fn drop_uv_on_domain(
    k: &Kernel,
    surface: &Surface,
    domain: &crate::geom::extent2d::Extent2d,
    point: Point3,
    guess_uv: Option<crate::math::Point2>,
) -> Result<Option<crate::math::Point2>> {
    let opts = DropPointOptions {
        guess_uv,
        ..DropPointOptions::default()
    };
    match surface.drop_point::<NoObject>(k, point, domain, &opts) {
        Ok(d) if d.success && d.result_uv.x.is_finite() && d.result_uv.y.is_finite() => {
            Ok(Some(d.result_uv))
        }
        Err(e) if e.is_unported_or_cancelled() => Err(e),
        Ok(_) | Err(_) => Ok(None),
    }
}

/// Not upstream (#22137): whether `p` lies on a boundary side of `domain` strictly past `q`
/// (distance `d_edge` apart) while the 3D outward tangent `t_out` crosses out of `domain`
/// across that side.
fn point_exits_surface_domain(
    k: &Kernel,
    surface: &Surface,
    domain: &crate::geom::extent2d::Extent2d,
    (p, q, d_edge): (Point3, Point3, f64),
    t_out: Vec3,
) -> Result<bool> {
    let Some(uv_p) = drop_uv_on_domain(k, surface, domain, p, None)? else {
        return Ok(false);
    };
    let Some(uv_q) = drop_uv_on_domain(k, surface, domain, q, Some(uv_p))? else {
        return Ok(false);
    };
    let u_left = (uv_p.x - domain.min().x).abs() <= (domain.max().x - uv_p.x).abs();
    let v_left = (uv_p.y - domain.min().y).abs() <= (domain.max().y - uv_p.y).abs();
    let (_, su, sv) = match surface.evaluate_1st_derivatives(k, uv_p, u_left, v_left) {
        Ok(v) => v,
        Err(e) if e.is_unported_or_cancelled() => return Err(e),
        Err(_) => return Ok(false),
    };
    let (g_uu, g_uv, g_vv) = (su.dot(su), su.dot(sv), sv.dot(sv));
    let det = g_uu * g_vv - g_uv * g_uv;
    let t_len = t_out.length();
    if !(det.is_finite() && det > 0.0 && t_len.is_finite() && t_len > 0.0) {
        return Ok(false);
    }
    let (rhs_u, rhs_v) = (t_out.dot(su), t_out.dot(sv));
    let du_out = (g_vv * rhs_u - g_uv * rhs_v) / det;
    let dv_out = (g_uu * rhs_v - g_uv * rhs_u) / det;
    if !(du_out.is_finite() && dv_out.is_finite()) {
        return Ok(false);
    }
    let side_tol = k.tolerances.approx_tol_3d.min(0.25 * d_edge);
    let dir_floor = EFF_ZERO * t_len;
    let axes = [
        (
            uv_p.x,
            uv_q.x,
            domain.min().x,
            domain.max().x,
            du_out,
            su.length(),
        ),
        (
            uv_p.y,
            uv_q.y,
            domain.min().y,
            domain.max().y,
            dv_out,
            sv.length(),
        ),
    ];
    for (coord_p, coord_q, lo, hi, dir_out, deriv_len) in axes {
        if !(deriv_len.is_finite() && deriv_len > 0.0) {
            continue;
        }
        // At a periodic seam `uv_q` can sit on the opposite side of the domain; require `coord_q`
        // to stay clear of the opposite boundary so a seam wrap is never mistaken for an interior
        // edge.
        let exits_lo = (coord_p - lo) * deriv_len <= side_tol
            && (coord_q - coord_p) * deriv_len > side_tol
            && (hi - coord_q) * deriv_len > side_tol
            && dir_out * deriv_len < -dir_floor;
        let exits_hi = (hi - coord_p) * deriv_len <= side_tol
            && (coord_p - coord_q) * deriv_len > side_tol
            && (coord_q - lo) * deriv_len > side_tol
            && dir_out * deriv_len > dir_floor;
        if exits_lo || exits_hi {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Not upstream: whether `curve` at both ends `[t0, t1]` (`t0 < t1`) of a piece runs
/// parallel to `edge_curve` at the parameters `[s0, s1]` its ends drop onto, either way,
/// within the angle tolerance ([`are_parallel`]); never for a zero or non-finite tangent.
///
/// Each tangent is read from inside the piece, which differs from the other side only at
/// a knot: on `curve` the span starting at `t0` and the span ending at `t1`, on
/// `edge_curve` the span from each drop towards the other. `from_left` picks the span
/// `[U[i], U[i+1])` holding the parameter ([`Side::Left`](crate::nurbs::knots::Side::Left)),
/// so at a knot `true` reads the span starting there and `false` the span ending there.
///
/// # Errors
///
/// Those of the derivative evaluations.
fn tangent_to_edge_at_ends(
    k: &Kernel,
    (curve, [t0, t1]): (&Curve, [f64; 2]),
    (edge_curve, [s0, s1]): (&Curve, [f64; 2]),
) -> Result<bool> {
    let tangent = |c: &Curve, u: f64, from_left: bool| -> Result<Option<Vec3>> {
        let d = c.evaluate(k, u, 1, from_left, true)?;
        Ok(d.get(1)
            .copied()
            .filter(|v| v.x.is_finite() && v.y.is_finite() && v.z.is_finite()))
    };
    for (t, t_left, s, s_left) in [(t0, true, s0, s0 < s1), (t1, false, s1, s1 < s0)] {
        let parallel = match (tangent(curve, t, t_left)?, tangent(edge_curve, s, s_left)?) {
            (Some(a), Some(b)) => are_parallel(a, b, None),
            _ => false,
        };
        if !parallel {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Not upstream: whether `curve` over `interval` lies within `band` of `edge_curve` as a
/// whole, where the two ends of `interval` drop onto `edge_curve` at `edge_params`; decided
/// on enclosures, never on samples ([`pieces_apart_bound`]).
///
/// # Errors
///
/// Those of the end evaluations and of a curve on a surface's enclosure ([`piece_tube`]).
fn piece_within_band(
    k: &Kernel,
    curve: &Curve,
    interval: &Extent1d,
    edge_curve: &Curve,
    edge_params: [f64; 2],
    band: f64,
) -> Result<bool> {
    // written so that a NaN bound refuses
    Ok(matches!(
        pieces_apart_bound(
            k,
            &Pieces::of(curve),
            interval,
            &Pieces::of(edge_curve),
            edge_params,
            band,
            band,
            Some(band),
        )?,
        Apart::Within(d) if d < band
    ))
}

/// The chord `[a, b]` a piece of a curve is enclosed about ([`piece_tube`]): `a` and `b` are
/// within `ea` and `eb` of the piece's exact ends, and `hull` holds the points whose convex
/// hull holds the piece, where the curve has certified control points ([`piece_chord`]).
struct Chord {
    a: Point3,
    ea: f64,
    b: Point3,
    eb: f64,
    hull: Option<Vec<(Point3, f64)>>,
}

/// A curve whose pieces [`piece_tube`] encloses, one after another.
#[derive(Clone, Copy)]
struct Pieces<'c> {
    curve: &'c Curve,
    /// The curve's certified control points ([`Curve::pieces`]), where it has them.
    hulls: Option<CurvePieces<'c>>,
}

impl<'c> Pieces<'c> {
    fn of(curve: &'c Curve) -> Self {
        Self {
            curve,
            hulls: curve.pieces(),
        }
    }

    /// The piece over `interval` as one Bézier arc ([`CurvePieces::arc`]).
    fn arc(&self, interval: &Extent1d) -> Option<BezierArc> {
        self.hulls?.arc(interval)
    }

    /// The knot strictly inside `interval` nearest to `at` ([`CurvePieces::knot_in`]).
    fn knot_in(&self, interval: &Extent1d, at: f64) -> Option<f64> {
        self.hulls?.knot_in(interval, at)
    }
}

/// Pieces of a curve on a surface's chord gap ([`crv_on_surf_tube`]) bisects before it
/// refuses.
const CRV_ON_SURF_TUBE_PIECES: usize = 256;

/// Not upstream: the [`Chord`] of `curve` over `interval`, what its [`piece_tube`] is worked
/// out from; `None` for a curve of a kind with no enclosure or an empty `interval`.
///
/// # Errors
///
/// Those of the end evaluations.
fn piece_chord(
    k: &Kernel,
    &Pieces { curve, hulls }: &Pieces<'_>,
    interval: &Extent1d,
) -> Result<Option<Chord>> {
    if let Some(points) = hulls.and_then(|h| h.hull_points(interval)) {
        let (Some(&(a, ea)), Some(&(b, eb))) = (points.first(), points.last()) else {
            return Ok(None);
        };
        let hull = Some(points);
        return Ok(Some(Chord { a, ea, b, eb, hull }));
    }
    let (t0, t1) = (interval.min(), interval.max());
    let on_surface = matches!(curve.kind(), CurveKind::CrvOnSurf(_));
    if !(on_surface && t0 < t1 && t0.is_finite() && t1.is_finite()) {
        return Ok(None);
    }
    Ok(Some(Chord {
        a: curve.evaluate_point(k, t0)?,
        ea: 0.0,
        b: curve.evaluate_point(k, t1)?,
        eb: 0.0,
        hull: None,
    }))
}

/// Not upstream: how far `curve` over `interval` strays from its chord ([`piece_chord`]): a
/// `rho` such that every point of the piece is within `rho` of that segment and every point of
/// the segment within `rho` of the piece; `None` when the piece is not enclosed. `tol` is the
/// distance the caller compares it with.
///
/// A curve with certified control points ([`Curve::piece_hull_points`]) lies in their convex
/// hull, whose first and last points are its ends. Distance from a segment is convex, so every
/// point of the piece lies within `rho` of the chord between them, `rho` the largest distance
/// of a control point from it ([`segment_distance_bound`]), each point within twice its
/// coordinate error of the exact one. The piece runs from one end of the chord to the other, so
/// its projection onto the chord's line covers the chord: every point of the chord is within
/// `rho` of the piece too.
///
/// A curve on a surface `S(W(t))` (its UV curve `W` and its surface `S`) has no control points
/// of its own. Its chord is taken as the line `L` of degree 1 over `interval` through its two
/// end points as evaluated, and `rho` is the proved bound on the distance between `L` and the
/// image `S(W)` over `interval` both ways ([`trim_image_gap_bound_within`]: the surface's exact
/// net and the UV curve's NURBS data in rounded interval arithmetic). The chord is `L` itself,
/// so its ends are exact (`ea = eb = 0`).
///
/// A UV line's evaluation `P + s scale V` rounds, so its points are not those of its NURB, and
/// the enclosure takes only an exactly evaluated trim. A UV line along a parameter direction
/// (one coordinate of `V` nonzero) is taken all the same: its other coordinate is `P`'s
/// exactly at every parameter (`P_c + x 0 = P_c` for a finite `x`), and its coordinate along
/// `V` is monotone in the parameter (each rounded operation is), so its evaluated points run
/// along the segment between its two evaluated ends and never leave it. Only how fast they
/// run along it differs from the segment's own parameter, which the enclosure does not depend
/// on (it bounds the distance of the images as sets, both ways). So the piece's UV curve is
/// that segment, the line of degree 1 between the evaluated ends over `interval`: it is the
/// trim enclosed.
///
/// A surface without an exact net, a UV curve of another kind than a B-spline, an ellipse or
/// such a line, or a gap that the bisection does not enclose within its budget gives `None`;
/// a gap above `tol` gives an infinite `rho`.
///
/// [`trim_image_gap_bound_within`]: crate::query::curve_surface_gap::trim_image_gap_bound_within
///
/// # Errors
///
/// Those of the end evaluations, of the surface's copy and of the enclosure.
fn piece_tube(
    k: &Kernel,
    curve: &Curve,
    interval: &Extent1d,
    &Chord {
        a,
        ea,
        b,
        eb,
        ref hull,
    }: &Chord,
    tol: f64,
) -> Result<Option<f64>> {
    if let Some(points) = hull {
        let e_ends = ea.max(eb);
        // NaN propagates (a NaN distance proves nothing)
        let rho = points.iter().fold(0.0_f64, |m, &(q, eq)| {
            let d = segment_distance_bound(q, a, b) + 2.0 * (eq + e_ends);
            if d.is_nan() || d > m {
                d
            } else {
                m
            }
        });
        return Ok(Some(rho));
    }
    let CurveKind::CrvOnSurf(cos) = curve.kind() else {
        return Ok(None);
    };
    let (t0, t1) = (interval.min(), interval.max());
    let Some(chord) = chord_line(a, b, t0, t1, 3) else {
        return Ok(None);
    };
    // a UV line along a parameter direction: its points as evaluated lie on the segment
    // between its two evaluated ends (see the docs above); any other UV line is refused below
    let iso;
    let uv = match cos.uv_curve().kind() {
        CurveKind::Line(l) => {
            let v = l.line_vector();
            let along_u = v.x != 0.0 && v.y == 0.0 && v.z == 0.0;
            let along_v = v.x == 0.0 && v.y != 0.0 && v.z == 0.0;
            if !(along_u || along_v) {
                return Ok(None);
            }
            let (w0, w1) = (
                cos.uv_curve().evaluate_point(k, t0)?,
                cos.uv_curve().evaluate_point(k, t1)?,
            );
            let Some(line) = chord_line(w0, w1, t0, t1, 2) else {
                return Ok(None);
            };
            iso = line;
            &iso
        }
        _ => cos.uv_curve(),
    };
    // (a copy without owner, as the drops use: its evaluations do not trim to a face)
    let mut surface = cos.surface().clone_for_evaluation()?;
    let _ = surface.set_owner(None);
    // (below a thousandth of the tolerance a tighter bound changes nothing)
    let floor = 1.0e-3 * tol;
    crate::query::curve_surface_gap::trim_image_gap_bound_within(
        k,
        &surface,
        &chord,
        uv,
        [t0, t1],
        floor,
        [floor, tol],
        Some(CRV_ON_SURF_TUBE_PIECES),
    )
}

/// The line of degree 1 from `a` at `t0` to `b` at `t1` (`t0 < t1`), as a B-spline of
/// dimension `dim` whose control points are `a` and `b` exactly; `None` when it cannot be
/// built.
fn chord_line(a: Point3, b: Point3, t0: f64, t1: f64, dim: u64) -> Option<Curve> {
    use crate::nurbs::b_spline_curve::BSplineCurve;
    use crate::nurbs::crv_basic::Curve as NurbCurve;
    use crate::nurbs::math::{CPoint, NOW};
    let pw = vec![
        CPoint::new(a.x, a.y, a.z, NOW),
        CPoint::new(b.x, b.y, b.z, NOW),
    ];
    let nurb = NurbCurve::new(pw, 1, vec![t0, t0, t1, t1]).ok()?;
    Some(Curve::from(BSplineCurve::from_nurb(nurb, dim, false)))
}

/// Not upstream: a bound `d` such that every point of `curve` over `interval` is within `d`
/// of the piece of `other` between `other_params` and every point of that piece within `d`
/// of the curve over `interval`, the first of `other_params` paired with `interval`'s start.
///
/// Each piece lies within its `rho` of its chord and its chord within `rho` of it
/// ([`piece_tube`]). The point of one chord at fraction `s` lies within `max(|a - a'|,
/// |b - b'|)` of the point at `s` of the other (the distance is convex in `s`), each end gap
/// widened by twice the ends' errors and for its rounding ([`segment_distance_bound`]). So
/// every point of either piece is within `rho_c + max gap + rho_e` of the other, widened by
/// `gamma(3)` for the sum. [`Apart::Unenclosed`] when either piece has no `rho`; NaN
/// propagates. `tol` is the distance the caller compares the bound with ([`piece_tube`]).
///
/// The ends are looked at first, since a `rho` of a curve on a surface can take thousands of
/// times as long: [`Apart::EndsPast`] when the two pieces' starts, or their ends, are certainly
/// farther than `past` from each other ([`points_past`]), or so near it that no cut can bring the
/// bound down to `past` ([`ends_rule_out`]). With `below`, for a caller that only
/// asks whether the bound is below it, no `rho` is worked out once the rest of the sum has
/// reached `below` ([`Apart::NotBelow`]): each part is at least 0 and a rounded sum of such
/// parts is at least each of them, so the bound would have reached it too.
///
/// # Errors
///
/// Those of [`piece_chord`] and [`piece_tube`].
fn pieces_apart_bound(
    k: &Kernel,
    curve: &Pieces<'_>,
    interval: &Extent1d,
    other: &Pieces<'_>,
    other_params: [f64; 2],
    tol: f64,
    past: f64,
    below: Option<f64>,
) -> Result<Apart> {
    let [s0, s1] = other_params;
    let other_interval = Extent1d::from_min_max(s0.min(s1), s0.max(s1));
    let Some(c) = piece_chord(k, curve, interval)? else {
        return Ok(Apart::Unenclosed);
    };
    let Some(e) = piece_chord(k, other, &other_interval)? else {
        return Ok(Apart::Unenclosed);
    };
    // the other piece's end at the curve's start first
    let (e_a, e_b) = if s0 <= s1 {
        ((e.a, e.ea), (e.b, e.eb))
    } else {
        ((e.b, e.eb), (e.a, e.ea))
    };
    if points_past((c.a, c.ea), e_a, past) || points_past((c.b, c.eb), e_b, past) {
        return Ok(Apart::EndsPast);
    }
    let gap_a = segment_distance_bound(c.a, e_a.0, e_a.0) + 2.0 * (c.ea + e_a.1);
    let gap_b = segment_distance_bound(c.b, e_b.0, e_b.0) + 2.0 * (c.eb + e_b.1);
    let ends = if gap_a.is_nan() || gap_a > gap_b {
        gap_a
    } else {
        gap_b
    };
    if ends_rule_out(ends, past) {
        return Ok(Apart::EndsPast);
    }
    // (a NaN has not reached it)
    let reached = |part: f64| below.is_some_and(|below| part >= below);
    if reached(ends) {
        return Ok(Apart::NotBelow);
    }
    let rho_c = || piece_tube(k, curve.curve, interval, &c, tol);
    let rho_e = || piece_tube(k, other.curve, &other_interval, &e, tol);
    // the one read off control points first
    let (rho_c, rho_e) = if c.hull.is_none() && e.hull.is_some() {
        let Some(rho_e) = rho_e()? else {
            return Ok(Apart::Unenclosed);
        };
        if reached(ends + rho_e) {
            return Ok(Apart::NotBelow);
        }
        (rho_c()?, Some(rho_e))
    } else {
        let Some(rho_c) = rho_c()? else {
            return Ok(Apart::Unenclosed);
        };
        if reached(rho_c + ends) {
            return Ok(Apart::NotBelow);
        }
        (Some(rho_c), rho_e()?)
    };
    let (Some(rho_c), Some(rho_e)) = (rho_c, rho_e) else {
        return Ok(Apart::Unenclosed);
    };
    Ok(Apart::Within((rho_c + ends + rho_e) * (1.0 + gamma(3))))
}

/// Whether the paired ends' part `ends` of the bound of [`pieces_apart_bound`] keeps it past
/// `limit` however the pieces are cut.
///
/// A cut preserves each paired end in one child. Its contribution to the bound
/// cannot shrink below `ends` except for rounding. A surface chord or line
/// evaluates that end identically. A split spline may move it by at most
/// `2 sqrt(3) e` between splits (`CrvPieces` uses the same coordinate error
/// `e` throughout). Its child's `rho` includes at least `4 e` at that control
/// point, covering this movement and the change in the scale term of
/// `segment_distance_bound`. Allow γ32 for both norms and the rounded sums.
/// This rules out a *certificate*, not geometric proximity.
fn ends_rule_out(ends: f64, limit: f64) -> bool {
    ends.is_normal() && ends * (1.0 - gamma(32)) > limit
}

/// What [`pieces_apart_bound`] finds of two pieces.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Apart {
    /// Each point of either is within this of the other (NaN proves nothing).
    Within(f64),
    /// The bound is not below the distance asked about.
    NotBelow,
    /// Two paired ends of the pieces are certainly farther apart than `past`, or their part of
    /// the bound alone stays past it however the pieces are cut.
    EndsPast,
    /// A piece has no enclosure.
    Unenclosed,
}

/// Whether a point within `ep` of `p` in each coordinate and one within `eq` of `q` are
/// certainly farther than `past` from each other: the computed distance of `p` and `q` is
/// within `gamma(4)` of itself of the exact one, and each point within twice its coordinate
/// error of its double. `false` for a NaN.
fn points_past((p, ep): (Point3, f64), (q, eq): (Point3, f64), past: f64) -> bool {
    p.distance(q) * (1.0 - gamma(8)) - 2.0 * (ep + eq) * (1.0 + gamma(4)) > past * (1.0 + gamma(4))
}

/// Not upstream: a bound of the distance between a piece `c` of one curve and a piece `e` of
/// another, both Bézier arcs of one degree: each point of either is that near to a point of the
/// other, their starts paired (the start of `c` with the end of `e` where `reversed`). Where the
/// two are the same curve, or nearly, it is their control points' distance, however far the arcs
/// bend from their chords, which is all [`pieces_apart_bound`] can tell.
///
/// With the control points `P_i`, `Q_i`, the weights `w_i`, `v_i` (positive), the degree `n` and
/// the Bernstein functions `B_i`, the points of the two at `s` are `Σ λ_i P_i` and `Σ μ_i Q_i`,
/// `λ_i = w_i B_i / Σ w_j B_j` and `μ_i = v_i B_i / Σ v_j B_j`, each summing to 1. Their difference
/// is `Σ λ_i (P_i - Q_i) + Σ (λ_i - μ_i) (Q_i - Q_0)`. The first sum is at most the largest
/// `|P_i - Q_i|`. With `r_i = w_i / v_i` between `r` and `R`, `λ_i / μ_i = r_i / Σ μ_j r_j` is
/// between `r / R` and `R / r`, so `|λ_i - μ_i| ≤ μ_i (R / r - 1)` and the second sum is at most
/// `R / r - 1` times the largest `|Q_i - Q_0|`.
///
/// One arc cut from two curves with other knots has the same control points, but weights that
/// differ by a factor `k^i`, as its parameter runs otherwise. The weights `v_i k^i` give the points
/// of the weights `v_i` at `k s / (1 - s + k s)`, which goes from 0 to 1 with `s`: the same arc
/// for every positive `k`. So the `v_i` are taken times `k^i`, `k` such that `r_0` and `r_n` agree;
/// how well `k` is computed only decides how small the bound is.
///
/// Each computed point is within twice its coordinates' error of the exact one, each weight within
/// its own. `R` and `r` each take at most `n + 3` rounded operations (`k^i` is `n - 1`), so
/// `gamma(2 n + 8)` covers their quotient, and `gamma(8)` the operations after it. `None` for arcs
/// of two degrees, a weight that may not be positive, one that `k^i` takes out of the normal
/// numbers, or a value that is not finite.
fn arcs_apart_bound(c: &BezierArc, e: &BezierArc, reversed: bool) -> Option<f64> {
    if c.points.len() != e.points.len() {
        return None;
    }
    let mut theirs = e.points.clone();
    if reversed {
        theirs.reverse();
    }
    let (&(_, w0), &(_, wn)) = (c.points.first()?, c.points.last()?);
    let (&(q0, v0), &(_, vn)) = (theirs.first()?, theirs.last()?);
    let degree = theirs.len().checked_sub(1)?;
    let k = det::powf((wn / vn) / (w0 / v0), 1.0 / degree as f64);
    let mut power = 1.0_f64;
    let (mut gap, mut spread) = (0.0_f64, 0.0_f64);
    let (mut least, mut most) = (f64::INFINITY, 0.0_f64);
    for (&(p, w), &(q, v)) in c.points.iter().zip(&theirs) {
        let (apart, from_first) = (
            segment_distance_bound(p, q, q),
            segment_distance_bound(q, q0, q0),
        );
        let (low, high) = ((v - e.weight_slack) * power, (v + e.weight_slack) * power);
        // written so that a NaN refuses
        if !(w > c.weight_slack
            && v > e.weight_slack
            && power.is_normal()
            && low.is_normal()
            && high.is_normal()
            && apart.is_finite()
            && from_first.is_finite())
        {
            return None;
        }
        gap = gap.max(apart);
        spread = spread.max(from_first);
        least = least.min((w - c.weight_slack) / high);
        most = most.max((w + c.weight_slack) / low);
        power *= k;
    }
    if !(least.is_normal() && most.is_normal()) {
        return None;
    }
    let skew = most / least * (1.0 + gamma(2 * degree + 8)) - 1.0;
    let bound =
        (gap + 2.0 * (c.slack + e.slack) + skew * (spread + 4.0 * e.slack)) * (1.0 + gamma(8));
    bound.is_finite().then_some(bound)
}

/// Pieces [`curve_runs_along`] bounds before it refuses.
const RUN_ALONG_PIECES: usize = 1024;

/// Not upstream (WR-580): whether `curve` over `interval` and `other` over `other_interval`
/// lie within `tol` of each other as wholes, each point of either within `tol` of a point of
/// the other (their Hausdorff distance); decided on enclosures, never on samples.
///
/// The two are cut into pieces paired end to end, the curve's start with the end of `other`
/// whose point is nearer to it ([`runs_reversed`]); a pair is proved by [`pieces_apart_bound`]
/// (each piece within its enclosure's distance from its chord, the chords within their end
/// gaps). A pair whose bound is not below `tol` is halved: the curve at its middle parameter,
/// `other` at the drop of the curve's middle point onto its piece ([`Proof::ControlPoints`] cuts
/// at knots first). The drop only chooses where `other` is cut; any cut gives pieces that cover
/// both curves, so the bound holds whatever it returns. Every pair proved, the curves are within
/// `tol`. A cut at two points farther than `tol` from each other proves nothing either, at once:
/// one of the pairs cut from there on has those two points as its ends, and its bound is at least
/// their distance. A pair that cannot be cut any further, a failed drop, a curve of a kind with no
/// enclosure ([`piece_tube`]), or more than [`RUN_ALONG_PIECES`] pairs bounded proves nothing:
/// `false`.
///
/// A pair the enclosures do not prove is also accepted when both are circle arcs in one plane
/// whose NURBs [`circle_arcs_within`] proves within `tol` plus the coordinates' resolution
/// [`coordinate_resolution`] (`√3 ulp` of their magnitude, `7.7e-16` near `2.4`): so `true`
/// means each point of either within `tol` of the other, or, for such circle pairs only,
/// within `tol + √3 ulp`, an acceptance allowance of about one ulp for the coordinates'
/// rounding (#18065).
///
/// # Errors
///
/// Those of the evaluations and of the drops.
pub(crate) fn curve_runs_along(
    k: &Kernel,
    curve: &Curve,
    interval: &Extent1d,
    other: &Curve,
    other_interval: &Extent1d,
    tol: f64,
) -> Result<bool> {
    runs_along(
        k,
        (curve, interval),
        (other, other_interval),
        Proof::Tubes,
        tol,
    )
}

/// Not upstream (#41733): [`curve_runs_along`] without its acceptance allowance for two coplanar
/// circles, so `true` means within `tol` for every kind of curve.
///
/// # Errors
///
/// Those of [`curve_runs_along`].
pub(crate) fn curve_runs_along_strictly(
    k: &Kernel,
    curve: &Curve,
    interval: &Extent1d,
    other: &Curve,
    other_interval: &Extent1d,
    tol: f64,
) -> Result<bool> {
    runs_along(
        k,
        (curve, interval),
        (other, other_interval),
        Proof::StrictTubes,
        tol,
    )
}

/// What proves a pair of pieces near each other in [`curve_runs_along_way`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Proof {
    /// Their enclosures about their chords ([`pieces_apart_bound`]), or their circles
    /// ([`CoplanarCircles`]).
    Tubes,
    /// Those without the circles' acceptance allowance ([`curve_runs_along_strictly`]).
    StrictTubes,
    /// Those of [`Proof::Tubes`], or their control points ([`arcs_apart_bound`]), the pairs cut at the curves' knots
    /// first ([`cut_at_a_knot`]). A long bent curve and a copy of it, which take the tubes more
    /// than [`RUN_ALONG_PIECES`] pieces, take about one for each knot of either. Only
    /// [`curve_within_edges`] asks for it, so that every other answer is as it was.
    ControlPoints,
}

/// [`curve_runs_along`] with the proof given.
///
/// # Errors
///
/// Those of [`curve_runs_along`].
fn runs_along(
    k: &Kernel,
    curve: (&Curve, &Extent1d),
    other: (&Curve, &Extent1d),
    proof: Proof,
    tol: f64,
) -> Result<bool> {
    let reversed = runs_reversed(k, curve, other)?;
    curve_runs_along_way(k, curve, other, reversed, proof, tol)
}

/// Whether the start of `curve` over `interval` is nearer the end of `other` over
/// `other_interval` than its start. Two closed curves have one point at both ends, so for them
/// this says nothing of the way they run.
///
/// # Errors
///
/// Those of the evaluations.
fn runs_reversed(
    k: &Kernel,
    (curve, interval): (&Curve, &Extent1d),
    (other, other_interval): (&Curve, &Extent1d),
) -> Result<bool> {
    let start = curve.evaluate_point(k, interval.min())?;
    let to_end = start.distance(other.evaluate_point(k, other_interval.max())?);
    let to_start = start.distance(other.evaluate_point(k, other_interval.min())?);
    Ok(to_end < to_start)
}

/// [`curve_runs_along`] with the way the two run and the proof given: the start of `curve`
/// paired with the end of `other` where `reversed`, else with its start.
///
/// # Errors
///
/// Those of [`curve_runs_along`].
fn curve_runs_along_way(
    k: &Kernel,
    (curve, interval): (&Curve, &Extent1d),
    (other, other_interval): (&Curve, &Extent1d),
    reversed: bool,
    proof: Proof,
    tol: f64,
) -> Result<bool> {
    let (t0, t1) = (interval.min(), interval.max());
    let (u0, u1) = (other_interval.min(), other_interval.max());
    let (s0, s1) = if reversed { (u1, u0) } else { (u0, u1) };
    let mut pending = vec![(t0, t1, s0, s1)];
    let mut bounded = 0_usize;
    let mut circle_pair: Option<Option<CoplanarCircles>> = None;
    let (mine, theirs) = (Pieces::of(curve), Pieces::of(other));
    while let Some((t0, t1, s0, s1)) = pending.pop() {
        let piece = Extent1d::from_min_max(t0, t1);
        // written so that a NaN bound refuses; two coplanar circles' arcs are proved in closed
        // form when their chords' enclosures are not tight enough
        let apart = pieces_apart_bound(k, &mine, &piece, &theirs, [s0, s1], tol, tol, Some(tol))?;
        if matches!(apart, Apart::Within(d) if d < tol)
            || circle_pair
                .get_or_insert_with(|| {
                    let pair = CoplanarCircles::prepare(k, curve, other, tol)?;
                    let allowance = match proof {
                        Proof::StrictTubes => 0.0,
                        Proof::Tubes | Proof::ControlPoints => pair.allowance,
                    };
                    Some(CoplanarCircles { allowance, ..pair })
                })
                .as_mut()
                .is_some_and(|pair| pair.arcs_within(curve, &piece, other, [s0, s1], tol))
            || (proof == Proof::ControlPoints
                && mine
                    .arc(&piece)
                    .zip(theirs.arc(&Extent1d::from_min_max(s0.min(s1), s0.max(s1))))
                    .and_then(|(c, e)| arcs_apart_bound(&c, &e, reversed))
                    .is_some_and(|d| d < tol))
        {
            continue;
        }
        // (two circles' arcs are proved a hair past `tol`, whatever their ends' distance)
        if apart == Apart::EndsPast && matches!(circle_pair, Some(None)) {
            return Ok(false);
        }
        bounded += 1;
        if bounded > RUN_ALONG_PIECES {
            return Ok(false);
        }
        let rest = Extent1d::from_min_max(s0.min(s1), s0.max(s1));
        let at_knot = match proof {
            Proof::Tubes | Proof::StrictTubes => None,
            Proof::ControlPoints => cut_at_a_knot(k, (&mine, &piece), (&theirs, &rest), tol)?,
        };
        let (tm, sm) = if let Some(cut) = at_knot {
            cut
        } else {
            let tm = 0.5 * (t0 + t1);
            if !(t0 < tm && tm < t1) {
                return Ok(false);
            }
            let Some(sm) = dropped_inside(k, (curve, tm), (other, &rest), tol)? else {
                return Ok(false);
            };
            (tm, sm)
        };
        pending.push((tm, t1, sm, s1));
        pending.push((t0, tm, s0, sm));
    }
    Ok(true)
}

/// The parameter strictly inside `rest` at which the drop of `curve`'s point at `at` meets
/// `other`; `None` for a failed drop and for one that ends at `rest`'s ends.
///
/// # Errors
///
/// Those of the evaluation and of the drop.
fn dropped_inside(
    k: &Kernel,
    (curve, at): (&Curve, f64),
    (other, rest): (&Curve, &Extent1d),
    tol: f64,
) -> Result<Option<f64>> {
    let point = curve.evaluate_point(k, at)?;
    let dropped = other.drop_point(k, rest, point, None, tol, None, SolverOperation::Minimize)?;
    let at = dropped.parameter;
    Ok((dropped.success && rest.min() < at && at < rest.max()).then_some(at))
}

/// Where [`curve_runs_along_way`] cuts a pair whose curves have knots inside it, as only a piece
/// without one has control points to compare ([`Pieces::arc`]): at the knot of `curve` nearest the
/// middle of its `piece`, or, where that has none, at the one of `other` nearest the middle of
/// `rest`; the other of the two at the drop. A drop within a hundredth of `tol` of a knot is taken
/// to that knot, so that no sliver with a knot in it is left for each pair of knots that agree.
/// Like the drop, this only chooses the cut. `None` where there is no knot, or no drop inside.
///
/// # Errors
///
/// Those of the evaluations and of the drop.
fn cut_at_a_knot(
    k: &Kernel,
    (curve, piece): (&Pieces, &Extent1d),
    (other, rest): (&Pieces, &Extent1d),
    tol: f64,
) -> Result<Option<(f64, f64)>> {
    let middle = |ivl: &Extent1d| 0.5 * (ivl.min() + ivl.max());
    if let Some(tm) = curve.knot_in(piece, middle(piece)) {
        let Some(sm) = dropped_inside(k, (curve.curve, tm), (other.curve, rest), tol)? else {
            return Ok(None);
        };
        let Some(knot) = other.knot_in(rest, sm) else {
            return Ok(Some((tm, sm)));
        };
        let at_knot = other.curve.evaluate_point(k, knot)?;
        let off = at_knot.distance(other.curve.evaluate_point(k, sm)?);
        return Ok(Some((tm, if off <= 0.01 * tol { knot } else { sm })));
    }
    let Some(sm) = other.knot_in(rest, middle(rest)) else {
        return Ok(None);
    };
    let tm = dropped_inside(k, (other.curve, sm), (curve.curve, piece), tol)?;
    Ok(tm.map(|tm| (tm, sm)))
}

/// Not upstream (#18065): the distance to which two points whose coordinates are at most `m` in
/// magnitude are fixed by their doubles, `√3 ulp(m)`.
///
/// **Derivation.** A double stands for any real within half a unit in its last place, and the
/// unit of a smaller magnitude is not larger, so each coordinate of either point is fixed only
/// to `ulp(m) / 2`: each point to a cube of half side `ulp(m) / 2`, at most `√3 ulp(m) / 2` from
/// its centre, and the distance between the two points to `√3 ulp(m)`. So a modelled distance
/// that is above the band by less than this is above it only by what the coordinates' own
/// rounding can produce (the #18065 boss: a radius stored `4.2e-16` long). It is an acceptance
/// allowance of about one ulp, fixed by the magnitude alone and the same for every input of
/// it, not a tolerance a caller widens; raising the edge's tolerance instead
/// ([`EdgeToleranceRaise`]) would change the model for a gap no measurement can resolve. Here
/// `ulp(m)` is `next_up(m) - m` (exact: two doubles within a factor of two of each other), a
/// power of two; the double nearest `√3` is below `√3` and its product with a normal power of
/// two exact, so the value never exceeds `√3 ulp(m)`. The allowance covers the representation
/// of the stored coordinates only and is spent once, in the gap's final decision; every other
/// error (the NURBs' deviation from their circles, [`radial_deviation`], and each rounding of
/// the measurement) is counted on its own. `None` for a magnitude that is not finite and
/// positive or whose unit is not normal.
fn coordinate_resolution(m: f64) -> Option<f64> {
    if !(m.is_finite() && m > 0.0) {
        return None;
    }
    let ulp = next_up(m) - m;
    (ulp.is_normal() && (ulp * 2.0).is_finite()).then_some(ulp * SQRT_3)
}

/// A circle the curve is: an ellipse whose two radii are one finite, positive double, or a
/// rational quadratic B-spline that is a circle ([`Ellipse::is_nurb_curve_circle`]), with its
/// centre and the two axis vectors of its plane, all finite.
fn circle_of(k: &Kernel, curve: &Curve) -> Option<(Point3, f64, Vec3, Vec3)> {
    let circle;
    let e = match curve.kind() {
        CurveKind::Ellipse(e) => e,
        CurveKind::BSpline(_) => {
            circle = Ellipse::is_nurb_curve_circle(k, curve, None)
                .ok()
                .flatten()?;
            &circle
        }
        _ => return None,
    };
    let r = e.x_radius();
    let p = e.position();
    let (c, x, y) = (p.origin(), p.x_axis(), p.y_axis());
    let finite = |v: Vec3| v.x.is_finite() && v.y.is_finite() && v.z.is_finite();
    (r == e.y_radius() && r.is_finite() && r > 0.0 && finite(c) && finite(x) && finite(y))
        .then_some((c, r, x, y))
}

/// The double nearest `√3` (below it); `f64::consts::SQRT_3` is not stable at the MSRV.
const SQRT_3: f64 = 1.732_050_807_568_877_2;

/// The unit roundoff `2^-53`.
const ROUNDOFF: f64 = f64::EPSILON / 2.0;

/// An angle and radius of `p - c` measured in a circle plane's frame ([`PlaneFrame::polar`]),
/// with a bound of the angle's error.
#[derive(Debug, Clone, Copy)]
struct Polar {
    angle: f64,
    radius: f64,
    angle_err: f64,
}

/// The two axis vectors `x`, `y` of a circle's plane, as the frame angles in the plane are
/// measured in: the angle of `v` is `atan2(v · y, v · x)`.
#[derive(Debug, Clone, Copy)]
struct PlaneFrame {
    x: Vec3,
    y: Vec3,
    /// The larger 1-norm of `x` and `y`.
    l1: f64,
    /// A bound of how far `x`, `y` are from orthonormal: `|x·y| + |x·x - 1| + |y·y - 1|`
    /// with its rounding.
    skew: f64,
}

impl PlaneFrame {
    /// The frame of `x`, `y`; `None` when they are farther than `2^-30` from orthonormal.
    fn new(x: Vec3, y: Vec3) -> Option<Self> {
        let n1 = |v: Vec3| v.x.abs() + v.y.abs() + v.z.abs();
        let l1 = n1(x).max(n1(y));
        let skew = x.dot(y).abs()
            + (x.dot(x) - 1.0).abs()
            + (y.dot(y) - 1.0).abs()
            + 32.0 * ROUNDOFF * (l1 * l1 + 1.0);
        (skew <= 1.0 / 1_073_741_824.0).then_some(Self { x, y, l1, skew })
    }

    /// The angle and radius of the projection of `p - c` onto the plane, in a frame of
    /// orthonormal axes in the plane whose first is along `x` (the projection is exact: a
    /// component normal to the plane is dropped by both products).
    ///
    /// Errors: `p - c` is rounded by at most `u |v|∞` per coordinate (`u` the unit roundoff)
    /// and each product with an axis by `γ3 |v|∞ ‖axis‖1`, so the two coordinates move by at
    /// most `ε = 8 u |v|∞ l1` together. At a measured radius `r > 4 ε` the true radius is above
    /// `r / 2`, and the angle moves by at most `asin(2 ε / r) ≤ 3 ε / r`, plus
    /// [`ATAN2_ERR`] for the angle's own evaluation ([`atan2_enclosed`], basic operations
    /// only: no claim on the platform's libm, whose `atan2` accuracy Rust does not specify). The frame's skew
    /// `g` maps a vector of the orthonormal frame to the measured coordinates within `3 g` of
    /// its length, moving its angle by at most `4 g`. `None` when the radius is not above
    /// `4 ε` or a value is not finite.
    fn polar(&self, p: Point3, c: Point3) -> Option<Polar> {
        let v = p - c;
        let (x, y) = (v.dot(self.x), v.dot(self.y));
        let size = v.x.abs().max(v.y.abs()).max(v.z.abs());
        let eps = 8.0 * ROUNDOFF * size * self.l1;
        let radius = (x * x + y * y).sqrt();
        let angle = atan2_enclosed(y, x)?;
        if !(radius > 4.0 * eps && radius.is_finite() && angle.is_finite()) {
            return None;
        }
        Some(Polar {
            angle,
            radius,
            angle_err: 3.0 * eps / radius + ATAN2_ERR + 4.0 * self.skew,
        })
    }
}

/// The bound [`atan2_enclosed`] is within: `64 u`.
const ATAN2_ERR: f64 = 64.0 * ROUNDOFF;

/// `tan(π/8)` (rounded): [`atan2_enclosed`] reduces a ratio above it about `π/4`.
const TAN_PI_8: f64 = 0.414_213_562_373_095_03;

/// Not upstream (#18065): `atan2(y, x)` within [`ATAN2_ERR`] (`64 u`) of the true angle, in
/// `[-π, π]` with `atan2`'s signs, computed from basic operations only (each correctly
/// rounded, IEEE 754), so the bound does not rest on the platform's libm, whose accuracy
/// Rust does not specify. `None` when either is not finite or both are zero.
///
/// **Method.** With `z = min / max` of `|x|`, `|y|` in `[0, 1]`, `atan z` is
/// `π/4 + atan w`, `w = (z - 1) / (z + 1)`, when `z > tan(π/8)`, else `atan w`, `w = z`; so
/// `|w| ≤ tan(π/8) < 0.4143`. `atan w` is its Taylor series `Σ (-1)^k w^(2k+1) / (2k+1)`
/// to `k = 21` (Horner in `w²`); then `π/2 -` for `|y| > |x|`, `π -` for `x < 0`, and `y`'s
/// sign.
///
/// **Bound** (`u` the unit roundoff; atan is 1-Lipschitz): the ratio `z` rounded, `u`
/// (plus `2^-1074` should it be subnormal); `w` in three roundings, `γ3 |w| ≤ 1.25 u`; the
/// series' remainder, alternating and decreasing, below its first omitted term
/// `0.4143^45 / 45 < 0.01 u`; Horner over 22 coefficients (each rounded) at `w² ≤ 0.1717`,
/// `γ_46 Σ|c_k| w^2k ≤ 46.1 u · 1.21` plus `0.25 u` for `w²`'s own rounding, times
/// `|w|` and that product's rounding, `≤ 24 u`; `π/4`, `π/2`, `π` as doubles, `0.5 u`,
/// `u`, `2 u`; the three additions, each below `u` times its result (at most `3π/8`,
/// `π/2`, `π`), `≤ 5.9 u`. In all below `37 u`, counted as `64 u`.
fn atan2_enclosed(y: f64, x: f64) -> Option<f64> {
    use core::f64::consts::{FRAC_PI_2, FRAC_PI_4, PI};
    if !(x.is_finite() && y.is_finite()) || (x == 0.0 && y == 0.0) {
        return None;
    }
    let (ax, ay) = (x.abs(), y.abs());
    let swap = ay > ax;
    let z = if swap { ax / ay } else { ay / ax };
    let (base, w) = if z > TAN_PI_8 {
        (FRAC_PI_4, (z - 1.0) / (z + 1.0))
    } else {
        (0.0, z)
    };
    // the bound's premise, checked (it holds for every `z` in `[0, 1]`; a NaN refuses)
    if w.abs().partial_cmp(&0.4143) != Some(core::cmp::Ordering::Less) {
        return None;
    }
    let w2 = w * w;
    let mut p = 0.0_f64;
    for k in (0..22_u32).rev() {
        let c = 1.0 / f64::from(2 * k + 1);
        p = p * w2 + if k % 2 == 0 { c } else { -c };
    }
    let a = base + w * p;
    let a = if swap { FRAC_PI_2 - a } else { a };
    let a = if x < 0.0 { PI - a } else { a };
    Some(if y.is_sign_negative() { -a } else { a })
}

/// Not upstream (#18065): a lower bound of `cos x` for `0 ≤ x < π/2`, from basic operations
/// only (not the platform's libm). `None` outside that range or for a NaN.
///
/// **Bound.** `T(x) = Σ_(k=0..11) (-1)^k x^(2k) / (2k)!` ends on a negative term, so
/// `cos x - T(x) = cos ξ x^24 / 24!` (Lagrange, `ξ` in `[0, x]`) is not negative: `T ≤ cos`.
/// The factorials are exact (each `n!`, `n ≤ 22`, is a double: its odd part is below
/// `2^53`), their reciprocals rounded once. `T = 1 - S`, `S = x² (c_1 - x² (c_2 - …))` by
/// Horner: `S`'s error is below `γ_22 + 11 u + u` (Horner, `x²`'s rounding through the
/// degree, the last product) times `Σ_(k≥1) x^(2k)/(2k)! = cosh x - 1 ≤ x² cosh(π/2) / 2
/// ≤ 1.26 x²`, so below `43 u x²`; `1 - S` and the final subtraction round once each, below
/// `u` (results at most 1). The pad `u (3 + 48 x²)` covers all of it (its own two roundings
/// within its slack).
fn cos_lower(x: f64) -> Option<f64> {
    use core::f64::consts::FRAC_PI_2;
    if !(0.0..FRAC_PI_2).contains(&x) {
        return None;
    }
    let x2 = x * x;
    let mut p = 0.0_f64;
    let mut factorial = [1.0_f64; 12];
    let mut f = 1.0_f64;
    for (k, slot) in factorial.iter_mut().enumerate().skip(1) {
        let k = k as f64;
        f = f * (2.0 * k - 1.0) * (2.0 * k);
        *slot = f;
    }
    for (k, &f) in factorial.iter().enumerate().skip(1).rev() {
        let c = 1.0 / f;
        p = if k % 2 == 1 { p * x2 + c } else { p * x2 - c };
    }
    let one_minus_s = 1.0 - x2 * p;
    Some((one_minus_s - ROUNDOFF * (3.0 + 48.0 * x2)).max(0.0))
}

/// An angle difference in `[-2π, 2π]` wrapped to `(-π, π]`.
fn wrap_angle(d: f64) -> f64 {
    use core::f64::consts::{PI, TAU};
    if d > PI {
        d - TAU
    } else if d <= -PI {
        d + TAU
    } else {
        d
    }
}

/// `e f` as an expansion.
fn expansion_mul(e: &[f64], f: &[f64]) -> Option<Vec<f64>> {
    let mut acc = Vec::new();
    acc.try_reserve(e.len().saturating_mul(f.len()).saturating_mul(2))
        .ok()?;
    crate::geom::expansion::add_mul_into(&mut acc, e, f)?;
    Some(acc)
}

/// An expansion's value bounded below and above by doubles: its rounded sum widened by the
/// sum's error bound, `2 n u Σ|e|` for `n` components (above `γ_(n-1) Σ|e|`,
/// [`crate::geom::expansion::to_f64`]). `None` when not finite.
fn expansion_bounds(e: &[f64]) -> Option<(f64, f64)> {
    let v = crate::geom::expansion::to_f64(e);
    let err = 2.0 * e.len() as f64 * ROUNDOFF * e.iter().map(|c| c.abs()).sum::<f64>();
    let (lo, hi) = (next_down(v - err), next_up(v + err));
    (lo.is_finite() && hi.is_finite()).then_some((lo, hi))
}

/// The range of the Bernstein basis function `B_k^n` (`n` 2 or 4) over `[a, b] ⊆ [0, 1]`: it
/// is unimodal with its maximum at `k / n`, so its extremes are at the ends and, inside,
/// there; each value, a product of at most five rounded factors and one rounded difference,
/// is within `16 u` of itself as computed.
fn bernstein_range(n: usize, k: usize, [a, b]: [f64; 2]) -> (f64, f64) {
    let binom: &[f64] = if n == 2 {
        &[1.0, 2.0, 1.0]
    } else {
        &[1.0, 4.0, 6.0, 4.0, 1.0]
    };
    let c = binom.get(k).copied().unwrap_or(0.0);
    let f = n.saturating_sub(k);
    // plain products (`powi`'s accuracy is not specified)
    let at = |t: f64| {
        let s = 1.0 - t;
        let v = (0..k).fold(c, |v, _| v * t);
        (0..f).fold(v, |v, _| v * s)
    };
    let peak = k as f64 / n as f64;
    let (lo, mut hi) = (at(a).min(at(b)), at(a).max(at(b)));
    if a < peak && peak < b {
        hi = hi.max(at(peak));
    }
    (
        (lo * (1.0 - 16.0 * ROUNDOFF)).max(0.0),
        hi * (1.0 + 16.0 * ROUNDOFF),
    )
}

/// Not upstream (#18065): bounds `(inward, outward)`, both at least `0`, of how far the curve's
/// NURB over `range` lies inside and outside the circle of centre `c` and radius `r`: every
/// point `C` of it has `r - inward ≤ |C - c| ≤ r + outward`. Decided on the NURB's stored
/// doubles, not on evaluations: the NURB must be rational quadratic with positive weights,
/// clamped, each interior knot doubled (Bézier segments, as a circle's NURB is), and its
/// control points exactly in the plane through `c` spanned by `px`, `py` (so is the NURB,
/// their positive combination), else `None`.
///
/// On a segment with homogeneous control points `H_i` and weights `w_i`,
/// `|C - c|² - r² = N(τ) / W(τ)²` with `W = Σ w_i B_i^2 ≥ w_min` and the quartic
/// `N = Σ_(i,j) B_i^2 B_j^2 (Q_i·Q_j - r² w_i w_j)`, `Q_i = H_i - c w_i`; `B_i^2 B_j^2 =
/// C(2,i) C(2,j) / C(4,i+j) B_(i+j)^4`, so `6 N`'s Bernstein coefficients are integer sums
/// of those terms, computed exactly on expansions. Over the segment's part of `range` (its
/// local parameter widened by its rounding) `N` lies between the sums of each coefficient
/// times its basis function's range ([`bernstein_range`]), `W` likewise (its weights positive),
/// and `|C - c|² - r²` is that over `W²` (by `W`'s lower or upper bound as the sign needs).
/// Outward, `|C - c| - r` is that over `|C - c| + r ≥ 2 r`; inward, `r - |C - c| = d` has
/// `r² - |C - c|² = d (2 r - d) ≥ d r` (as `d ≤ r`), so `d` is at most that over `r`.
/// Cached exact Bernstein bounds for one quadratic Bézier segment of a rational circle NURB.
#[derive(Clone, Copy)]
enum SegmentCoeffBounds {
    Pending,
    OutOfRange,
    Bounds([(f64, f64); 5]),
}

/// One quadratic Bézier segment of a rational circle NURB, with its exact Bernstein bounds
/// computed lazily on first overlap with a queried parameter range.
struct CircleNurbSegment {
    ka: f64,
    kb: f64,
    seg: [([f64; 3], f64); 3],
    coeff_bounds: SegmentCoeffBounds,
}

/// Validated, coplanar rational quadratic circle NURB segments for repeated
/// [`CircleNurbSegments::radial_deviation`] queries across subdivisions of the same curve
/// (hoisted out of `curve_runs_along`).
struct CircleNurbSegments {
    c: Point3,
    r: f64,
    r2: Vec<f64>,
    segments: Vec<CircleNurbSegment>,
}

impl CircleNurbSegments {
    /// Validates clamping, weights, knot multiplicities, and exact control-point planarity once
    /// per circle curve: an ellipse, or a rational quadratic B-spline that is a circle
    /// ([`Ellipse::is_nurb_curve_circle`]).
    fn prepare(
        k: &Kernel,
        curve: &Curve,
        (c, r): (Point3, f64),
        (px, py): (Vec3, Vec3),
    ) -> Option<Self> {
        match curve.kind() {
            CurveKind::Ellipse(e) => {
                Self::prepare_from_nurb(e.base().nurb_ref().ok()?, (c, r), (px, py))
            }
            CurveKind::BSpline(_) => {
                let e = Ellipse::is_nurb_curve_circle(k, curve, None)
                    .ok()
                    .flatten()?;
                Self::prepare_from_nurb(e.base().nurb_ref().ok()?, (c, r), (px, py))
            }
            _ => None,
        }
    }

    fn prepare_from_nurb(
        nurb: &crate::nurbs::crv_basic::Curve,
        (c, r): (Point3, f64),
        (px, py): (Vec3, Vec3),
    ) -> Option<Self> {
        use crate::geom::expansion::{add_scaled_into, det3, is_zero, product, sub_into};
        use crate::nurbs::math::{NOW, NOZ};
        let (knots, cpts) = (nurb.knots(), nurb.cpts());
        let n = cpts.len();
        let at = |i: usize| knots.get(i).copied();
        let clamped = n >= 3
            && (n & 1) == 1
            && knots.len() == n + 3
            && at(0) == at(2)
            && at(1) == at(2)
            && at(n) == at(n + 2)
            && at(n + 1) == at(n + 2);
        if nurb.degree() != 2 || !clamped {
            return None;
        }
        let plane_c = det3(px, py, c)?;
        let mut hw = Vec::new();
        hw.try_reserve(n).ok()?;
        let mut diff = Vec::new();
        diff.try_reserve(16).ok()?;
        for p in cpts {
            let w = if p.w == NOW { 1.0 } else { p.w };
            let z = if p.z == NOZ { 0.0 } else { p.z };
            if !(w.is_finite() && w > 0.0 && p.x.is_finite() && p.y.is_finite() && z.is_finite()) {
                return None;
            }
            let d = det3(px, py, Vec3::new(p.x, p.y, z))?;
            diff.clear();
            add_scaled_into(&mut diff, &plane_c, w)?;
            let mut rem = d;
            sub_into(&mut rem, &diff);
            if !is_zero(&rem) {
                return None;
            }
            hw.push(([p.x, p.y, z], w));
        }
        let r2 = product(r, r)?;
        let seg_count = (n - 1) >> 1;
        let mut segments = Vec::new();
        segments.try_reserve(seg_count).ok()?;
        for j in 0..seg_count {
            let (Some(ka), Some(kb)) = (at(2 * j + 2), at(2 * j + 3)) else {
                return None;
            };
            if j + 1 < seg_count && at(2 * j + 3) != at(2 * j + 4) {
                return None;
            }
            if ka.partial_cmp(&kb) != Some(core::cmp::Ordering::Less) {
                return None;
            }
            let &[s0, s1, s2] = hw.get(2 * j..2 * j + 3)? else {
                return None;
            };
            segments.push(CircleNurbSegment {
                ka,
                kb,
                seg: [s0, s1, s2],
                coeff_bounds: SegmentCoeffBounds::Pending,
            });
        }
        Some(Self { c, r, r2, segments })
    }

    fn compute_segment_bounds(
        c: Point3,
        r2: &[f64],
        seg: &[([f64; 3], f64); 3],
    ) -> Option<[(f64, f64); 5]> {
        use crate::geom::expansion::{
            add_mul_into, add_scaled_into, grow_into, product_pair, sub_into,
        };
        // `Q_i = H_i - c w_i`, exactly
        let mut q: [([Vec<f64>; 3], f64); 3] = [
            ([Vec::new(), Vec::new(), Vec::new()], 0.0),
            ([Vec::new(), Vec::new(), Vec::new()], 0.0),
            ([Vec::new(), Vec::new(), Vec::new()], 0.0),
        ];
        for (dst, &(h, w)) in q.iter_mut().zip(seg.iter()) {
            dst.1 = w;
            for ((out, hc), cc) in dst.0.iter_mut().zip(h).zip([c.x, c.y, c.z]) {
                let (err, prod) = product_pair(cc, w)?;
                grow_into(out, hc);
                grow_into(out, -err);
                grow_into(out, -prod);
            }
        }
        let term = |i: usize, k: usize| -> Option<Vec<f64>> {
            let ((qi, wi), (qk, wk)) = (q.get(i)?, q.get(k)?);
            let mut d = Vec::new();
            d.try_reserve(16).ok()?;
            for (a, b) in qi.iter().zip(qk.iter()) {
                add_mul_into(&mut d, a, b)?;
            }
            let mut rw = Vec::new();
            rw.try_reserve(4).ok()?;
            add_scaled_into(&mut rw, r2, *wi)?;
            let mut rww = Vec::new();
            rww.try_reserve(8).ok()?;
            add_scaled_into(&mut rww, &rw, *wk)?;
            sub_into(&mut d, &rww);
            Some(d)
        };
        // `6 N`'s Bernstein coefficients using symmetry `term(i, k) == term(k, i)`:
        // c0 = 6*T00, c1 = 6*T01, c2 = 2*T02 + 4*T11, c3 = 6*T12, c4 = 6*T22.
        let t00 = term(0, 0)?;
        let t01 = term(0, 1)?;
        let t02 = term(0, 2)?;
        let t11 = term(1, 1)?;
        let t12 = term(1, 2)?;
        let t22 = term(2, 2)?;

        let scaled_bounds = |t: &[f64], factor: f64| -> Option<(f64, f64)> {
            let mut e = Vec::new();
            e.try_reserve(t.len().saturating_mul(2)).ok()?;
            add_scaled_into(&mut e, t, factor)?;
            expansion_bounds(&e)
        };
        let mut c2 = Vec::new();
        c2.try_reserve(t02.len().saturating_add(t11.len()).saturating_mul(2))
            .ok()?;
        add_scaled_into(&mut c2, &t02, 2.0)?;
        add_scaled_into(&mut c2, &t11, 4.0)?;

        Some([
            scaled_bounds(&t00, 6.0)?,
            scaled_bounds(&t01, 6.0)?,
            expansion_bounds(&c2)?,
            scaled_bounds(&t12, 6.0)?,
            scaled_bounds(&t22, 6.0)?,
        ])
    }

    /// Evaluates `(inward, outward)` radial deviation bounds over `[lo, hi]` using cached
    /// per-segment Bernstein coefficient bounds.
    #[allow(clippy::manual_clamp)]
    fn radial_deviation(&mut self, [lo, hi]: [f64; 2]) -> Option<(f64, f64)> {
        if lo
            .partial_cmp(&hi)
            .is_none_or(|o| o == core::cmp::Ordering::Greater)
        {
            return None;
        }
        let (mut inward, mut outward) = (0.0_f64, 0.0_f64);
        for seg in &mut self.segments {
            if hi < seg.ka || seg.kb < lo {
                continue;
            }
            let bounds = match seg.coeff_bounds {
                SegmentCoeffBounds::Bounds(b) => b,
                SegmentCoeffBounds::OutOfRange => return None,
                SegmentCoeffBounds::Pending => {
                    let Some(b) = Self::compute_segment_bounds(self.c, &self.r2, &seg.seg) else {
                        seg.coeff_bounds = SegmentCoeffBounds::OutOfRange;
                        return None;
                    };
                    seg.coeff_bounds = SegmentCoeffBounds::Bounds(b);
                    b
                }
            };
            // the segment's local parameters of the range, widened by their rounding
            let len = seg.kb - seg.ka;
            if !(len.is_finite() && len > 0.0) {
                return None;
            }
            let local = |t: f64| (t.max(seg.ka).min(seg.kb) - seg.ka) / len;
            let slack = 8.0 * ROUNDOFF * (seg.ka.abs().max(seg.kb.abs()) / len + 1.0);
            let span = [(local(lo) - slack).max(0.0), (local(hi) + slack).min(1.0)];
            let (mut n_lo, mut n_hi, mut mag) = (0.0_f64, 0.0_f64, 0.0_f64);
            for (k, &(c_lo, c_hi)) in bounds.iter().enumerate() {
                let (b_lo, b_hi) = bernstein_range(4, k, span);
                n_hi += if c_hi >= 0.0 {
                    c_hi * b_hi
                } else {
                    c_hi * b_lo
                };
                n_lo += if c_lo >= 0.0 {
                    c_lo * b_lo
                } else {
                    c_lo * b_hi
                };
                mag += c_lo.abs().max(c_hi.abs()) * b_hi;
            }
            let pad = 16.0 * ROUNDOFF * mag;
            let (n_lo, n_hi) = ((n_lo - pad) / 6.0, (n_hi + pad) / 6.0);
            let (mut wmin, mut wmax) = (0.0_f64, 0.0_f64);
            for (i, &(_, w)) in seg.seg.iter().enumerate() {
                let (b_lo, b_hi) = bernstein_range(2, i, span);
                wmin += w * b_lo;
                wmax += w * b_hi;
            }
            let (wmin, wmax) = (wmin * (1.0 - 8.0 * ROUNDOFF), wmax * (1.0 + 8.0 * ROUNDOFF));
            if wmin.partial_cmp(&0.0) != Some(core::cmp::Ordering::Greater) {
                return None;
            }
            let (wmin2, wmax2) = (wmin * wmin, wmax * wmax);
            if !(wmin2.is_normal() && wmax2.is_normal()) {
                return None;
            }
            let up = if n_hi >= 0.0 {
                n_hi / wmin2
            } else {
                n_hi / wmax2
            };
            let down = if n_lo >= 0.0 {
                n_lo / wmax2
            } else {
                n_lo / wmin2
            };
            if !(up.is_finite() && down.is_finite()) {
                return None;
            }
            outward = outward.max(up / (2.0 * self.r) * (1.0 + 8.0 * ROUNDOFF));
            inward = inward.max(-down / self.r * (1.0 + 8.0 * ROUNDOFF));
        }
        (inward.is_finite() && outward.is_finite()).then_some((inward, outward))
    }
}

#[cfg(test)]
fn radial_deviation(
    curve: &Curve,
    (c, r): (Point3, f64),
    (px, py): (Vec3, Vec3),
    [lo, hi]: [f64; 2],
) -> Option<(f64, f64)> {
    let mut prepared = CircleNurbSegments::prepare(&Kernel::default(), curve, (c, r), (px, py))?;
    prepared.radial_deviation([lo, hi])
}

/// The angles about `centre`, measured in `frame`, of points each within its slack of a
/// vertex of a convex hull, lifted against `reference`; with their largest error.
fn hull_angles(
    frame: &PlaneFrame,
    points: &[(Point3, f64)],
    centre: Point3,
    reference: f64,
) -> Option<(Vec<f64>, f64)> {
    let mut angles = Vec::new();
    let mut err = 0.0_f64;
    for &(p, slack) in points {
        let polar = frame.polar(p, centre)?;
        // a point within `slack` of `p` is at an angle within `2 slack / r` of it
        if !(polar.radius > 4.0 * slack && slack.is_finite()) {
            return None;
        }
        err = err.max(polar.angle_err + 2.0 * slack / polar.radius);
        angles.push(wrap_angle(polar.angle - reference));
    }
    Some((angles, err))
}

/// Not upstream (#18065): whether the piece of the circle `curve` over `piece` and the piece
/// of the circle `other` between `other_params` lie within the band `tol` of each other as
/// wholes (their Hausdorff distance), the gap decided in closed form against `tol` plus the
/// coordinates' resolution ([`coordinate_resolution`]). `false` (nothing proved) unless both
/// curves are circles ([`circle_of`]) in exactly one plane (decided on exact expansions)
/// whose NURBs [`radial_deviation`] bounds.
///
/// **What is proved is the NURBs.** The pieces are the curves' NURBs as evaluated, not the
/// circles: each point `C` of the first lies in the annulus `ra - in_A ≤ |C - a0| ≤ ra + out_A`
/// about circle `A` (centre `a0`, radius `ra`), in the circles' plane (its control points
/// exactly in it, [`radial_deviation`]), and in the convex hull of its piece's control
/// points (positive weights; [`Curve::piece_hull_points`], each within its slack), and each
/// point of the second likewise about `E` (centre `e0`, radius `re`). Polar coordinates
/// `(ρ, φ)` are taken about `e0`.
///
/// **Angles.** Every hull vertex of both pieces is measured about `e0` and lifted against the
/// first one's angle; when they all lie within less than `π`, both hulls lie in one cone of
/// apex `e0` and the lifts are consistent. Each piece's angles then lie within its hull's
/// angle range and, a continuous path between its two ends, cover the range between its
/// ends' angles. So every point of either piece has a point of the other at an angle within
/// `Δ`, the larger excess of either hull's range over the other's ends' range.
///
/// **Radii.** With `δ = a0 - e0`, the first piece lies in the disk of radius `ra + out_A`
/// about `a0`: `ρ ≤ |δ| + ra + out_A` (the apex, exact). From below, when every hull vertex
/// lies within less than `π/2` of `δ`'s direction about `a0`, so does the hull (a convex set
/// in an open half-plane), and a point at distance `s ≥ ra - in_A` from `a0` in such a
/// direction `w` has `ρ² = |δ|² + s² + 2 s δ·w ≥ |δ|² + (ra - in_A)² + 2 (ra - in_A) |δ|
/// cos γ`, `γ` the widest vertex angle from `δ`; with `δ = 0`, `ρ ≥ ra - in_A`. The second
/// piece has `re - in_E ≤ ρ ≤ re + out_E`.
///
/// **The gap.** A point of one piece and the point of the other at an angle within `Δ` are,
/// by the cosine law and `1 - cos x ≤ x²/2`, within `sqrt(R² + ρ_hi (re + out_E) Δ²)`, `R`
/// the larger of `ρ_hi - (re - in_E)` and `(re + out_E) - ρ_lo` (and `0`).
///
/// **The decision.** `T = tol + A`, `A` the resolution of the larger coordinate magnitude of
/// the two circles (`‖c‖∞ + r`). With `x ≥ ρ_hi (re + out_E) Δ²` and `y ≥ x / tol ≥ x / T`,
/// `y < tol`, `R ≤ T - y` gives `R² ≤ (T - x/T)² ≤ T² - x` (as `x ≤ T²`), so `H ≤ T`. The
/// apex term is decided exactly, `|δ|² ≤ (re - in_E - ra - out_A + T - y)²` on expansions,
/// the lower one on a rigorous bound of `ρ_lo`. Every rounding of the measured angles and
/// radii is counted ([`PlaneFrame::polar`]); a value that cannot be measured, a NaN or a
/// non-finite value refuses. Bounded work: two hulls of the pieces and fixed-size expansions
/// per NURB segment.
///
/// An evaluation that cannot be bounded proves nothing (`false`).
/// Precomputed per-pair coplanar-circle state hoisted out of [`curve_runs_along`]'s subdivision
/// loop so exact planarity, frame, offset squared, and per-segment radial Bernstein bounds are
/// computed at most once per curve pair.
struct CoplanarCircles {
    a0: Point3,
    ra: f64,
    e0: Point3,
    re: f64,
    frame: PlaneFrame,
    allowance: f64,
    concentric: bool,
    offset_len: f64,
    offset2: Vec<f64>,
    a_segs: CircleNurbSegments,
    e_segs: CircleNurbSegments,
}

impl CoplanarCircles {
    fn prepare(k: &Kernel, curve: &Curve, other: &Curve, tol: f64) -> Option<Self> {
        use crate::geom::expansion::{add_mul_into, cross, det3, is_zero, sub};
        let (a0, ra, xa, ya) = circle_of(k, curve)?;
        let (e0, re, xe, ye) = circle_of(k, other)?;
        if !(tol > 0.0 && tol.is_finite()) {
            return None;
        }
        let in_plane = |v: Vec3| det3(xe, ye, v).is_some_and(|d| is_zero(&d));
        let spans = cross(xe, ye).is_some_and(|c| c.iter().any(|e| !is_zero(e)));
        let offset_in_plane = match (det3(xe, ye, a0), det3(xe, ye, e0)) {
            (Some(p), Some(q)) => is_zero(&sub(&p, &q)),
            _ => false,
        };
        let frame = PlaneFrame::new(xe, ye)?;
        if !(spans && in_plane(xa) && in_plane(ya) && offset_in_plane) {
            return None;
        }
        let a_segs = CircleNurbSegments::prepare(k, curve, (a0, ra), (xe, ye))?;
        let e_segs = CircleNurbSegments::prepare(k, other, (e0, re), (xe, ye))?;
        let size = |v: Vec3| v.x.abs().max(v.y.abs()).max(v.z.abs());
        let allowance = coordinate_resolution(next_up(size(a0) + ra).max(next_up(size(e0) + re)))?;
        let concentric = a0 == e0;
        let offset_len = (a0 - e0).length();
        let mut offset2 = Vec::new();
        offset2.try_reserve(12).ok()?;
        for (p, q) in [(a0.x, e0.x), (a0.y, e0.y), (a0.z, e0.z)] {
            let d = sub(&[p], &[q]);
            add_mul_into(&mut offset2, &d, &d)?;
        }
        Some(Self {
            a0,
            ra,
            e0,
            re,
            frame,
            allowance,
            concentric,
            offset_len,
            offset2,
            a_segs,
            e_segs,
        })
    }

    fn arcs_within(
        &mut self,
        curve: &Curve,
        piece: &Extent1d,
        other: &Curve,
        [s0, s1]: [f64; 2],
        tol: f64,
    ) -> bool {
        use crate::geom::expansion::{add, sign, sub};
        use core::f64::consts::{FRAC_PI_2, PI};
        let (t0, t1) = (piece.min(), piece.max());
        let (u0, u1) = (s0.min(s1), s0.max(s1));
        if !(t0 < t1 && u0 < u1) {
            return false;
        }
        let (Some((in_a, out_a)), Some((in_e, out_e))) = (
            self.a_segs.radial_deviation([t0, t1]),
            self.e_segs.radial_deviation([u0, u1]),
        ) else {
            return false;
        };
        let (Some(hp), Some(hq)) = (
            curve.piece_hull_points(piece),
            other.piece_hull_points(&Extent1d::from_min_max(u0, u1)),
        ) else {
            return false;
        };
        let (Some(&(p_first, _)), Some(_), Some(_)) = (hp.first(), hp.last(), hq.last()) else {
            return false;
        };
        let Some(reference) = self.frame.polar(p_first, self.e0).map(|p| p.angle) else {
            return false;
        };
        let (Some((ap, err_p)), Some((aq, err_q))) = (
            hull_angles(&self.frame, &hp, self.e0, reference),
            hull_angles(&self.frame, &hq, self.e0, reference),
        ) else {
            return false;
        };
        let err = err_p.max(err_q);
        if err.partial_cmp(&(1.0 / 1_048_576.0)) != Some(core::cmp::Ordering::Less) {
            return false;
        }
        let range = |a: &[f64]| {
            a.iter()
                .fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), &x| {
                    (l.min(x), h.max(x))
                })
        };
        let ends = |a: &[f64]| match (a.first(), a.last()) {
            (Some(&f), Some(&l)) => (f.min(l), f.max(l)),
            _ => (f64::NAN, f64::NAN),
        };
        let ((pl, ph), (ql, qh)) = (range(&ap), range(&aq));
        let ((pel, peh), (qel, qeh)) = (ends(&ap), ends(&aq));
        if !(pl.min(ql) > -PI && ph.max(qh) - pl.min(ql) < PI - 8.0 * err) {
            return false;
        }
        let excess = |(l, h): (f64, f64), (el, eh): (f64, f64)| (el - l).max(h - eh).max(0.0);
        let gap = excess((pl, ph), (qel, qeh)).max(excess((ql, qh), (pel, peh)));
        let delta = (gap + 2.0 * err + 64.0 * ROUNDOFF) * (1.0 + 4.0 * ROUNDOFF);
        if delta.partial_cmp(&FRAC_PI_2) != Some(core::cmp::Ordering::Less) {
            return false;
        }
        let s_lo = (self.ra - in_a) * (1.0 - 2.0 * ROUNDOFF);
        if s_lo.partial_cmp(&0.0) != Some(core::cmp::Ordering::Greater) {
            return false;
        }
        let rho_lo = if self.concentric {
            s_lo
        } else {
            // How near the other centre a point of the first circle can come, when the
            // centres are far enough apart to measure their direction.
            let tight = (|| {
                let pd = self.frame.polar(self.a0, self.e0)?;
                let mut widest = 0.0_f64;
                for &(p, slack) in &hp {
                    let polar = self.frame.polar(p, self.a0)?;
                    if polar.radius.partial_cmp(&(4.0 * slack))
                        != Some(core::cmp::Ordering::Greater)
                    {
                        return None;
                    }
                    let e = polar.angle_err + 2.0 * slack / polar.radius + pd.angle_err;
                    let gamma = wrap_angle(polar.angle - pd.angle).abs() + e + 16.0 * ROUNDOFF;
                    if gamma.partial_cmp(&FRAC_PI_2) != Some(core::cmp::Ordering::Less) {
                        return None;
                    }
                    widest = widest.max(gamma);
                }
                let cos_lo = cos_lower(widest)?;
                let d_lo = self.offset_len * (1.0 - 4.0 * ROUNDOFF);
                let sq = (d_lo * d_lo + s_lo * s_lo + 2.0 * s_lo * d_lo * cos_lo)
                    * (1.0 - 8.0 * ROUNDOFF);
                Some(sq.sqrt() * (1.0 - 4.0 * ROUNDOFF))
            })();
            tight.unwrap_or_else(|| {
                // The triangle inequality: a point at least `s_lo` from the first centre is at
                // least `s_lo - |a0 - e0|` from the second, in any direction. This is all that
                // can be said when the centres are too close to measure an angle between them
                // (a circle recognized from its rational NURB has its centre to rounding).
                let d_hi = self.offset_len * (1.0 + 8.0 * ROUNDOFF);
                (s_lo - d_hi) * (1.0 - 8.0 * ROUNDOFF)
            })
        };
        let rho_hi = (self.offset_len + self.ra + out_a) * (1.0 + 8.0 * ROUNDOFF);
        let re_hi = (self.re + out_e) * (1.0 + 2.0 * ROUNDOFF);
        let x = rho_hi * re_hi * delta * delta * (1.0 + 8.0 * ROUNDOFF);
        let y = x / tol * (1.0 + 4.0 * ROUNDOFF);
        if !(y < tol && y.is_finite() && rho_lo.is_finite()) {
            return false;
        }
        let band = add(&add(&[tol], &[self.allowance]), &[-y]);
        let w = add(
            &sub(&sub(&sub(&[self.re], &[in_e]), &[self.ra]), &[out_a]),
            &band,
        );
        let Some(w2) = expansion_mul(&w, &w) else {
            return false;
        };
        let apex_within = sign(&w) >= 0 && sign(&sub(&w2, &self.offset2)) >= 0;
        let ends_within = sign(&sub(&sub(&add(&[self.re], &[out_e]), &[rho_lo]), &band)) <= 0;
        apex_within && ends_within
    }
}

#[cfg(test)]
fn circle_arcs_within(
    k: &Kernel,
    curve: &Curve,
    piece: &Extent1d,
    other: &Curve,
    [s0, s1]: [f64; 2],
    tol: f64,
) -> bool {
    let Some(mut pair) = CoplanarCircles::prepare(k, curve, other, tol) else {
        return false;
    };
    pair.arcs_within(curve, piece, other, [s0, s1], tol)
}

/// Not upstream (#18065): a certified upper bound of the distance between `curve` over
/// `interval` and `other` over `other_interval` as wholes (their Hausdorff distance), paired
/// and halved as in [`curve_runs_along`], the pair with the widest bound halved first, until
/// every pair is below `tol`, a pair cannot be cut, or [`RUN_ALONG_PIECES`] pairs are halved.
/// Every pair's bound holds whatever the cuts ([`pieces_apart_bound`]), so the widest of them
/// bounds the whole. `None` for a curve of a kind with no enclosure or a NaN bound.
///
/// # Errors
///
/// Those of the evaluations and of the drops.
fn run_along_gap_bound(
    k: &Kernel,
    curve: &Curve,
    interval: &Extent1d,
    other: &Curve,
    other_interval: &Extent1d,
    tol: f64,
) -> Result<Option<f64>> {
    run_along_gap_bound_up_to(
        k,
        curve,
        interval,
        other,
        other_interval,
        tol,
        f64::INFINITY,
    )
}

/// [`run_along_gap_bound`] for a caller that reads no bound past `past` (at least `tol`): the
/// same bound where it is at most `past`, and an infinite one as soon as a cut falls at two
/// points farther than that from each other. The pair that has those two points as its ends
/// is only ever halved into others one of which has them too, so the widest bound is at least
/// their distance however far the halving goes: without this, a curve that leaves the band and
/// comes back was halved all the way down to the cut's two points.
///
/// # Errors
///
/// Those of [`run_along_gap_bound`].
fn run_along_gap_bound_up_to(
    k: &Kernel,
    curve: &Curve,
    interval: &Extent1d,
    other: &Curve,
    other_interval: &Extent1d,
    tol: f64,
    past: f64,
) -> Result<Option<f64>> {
    let (t0, t1) = (interval.min(), interval.max());
    let (u0, u1) = (other_interval.min(), other_interval.max());
    let start = curve.evaluate_point(k, t0)?;
    let reversed =
        start.distance(other.evaluate_point(k, u1)?) < start.distance(other.evaluate_point(k, u0)?);
    let (s0, s1) = if reversed { (u1, u0) } else { (u0, u1) };
    let (mine, theirs) = (Pieces::of(curve), Pieces::of(other));
    let apart = |t0: f64, t1: f64, s0: f64, s1: f64| {
        pieces_apart_bound(
            k,
            &mine,
            &Extent1d::from_min_max(t0, t1),
            &theirs,
            [s0, s1],
            tol,
            past,
            None,
        )
    };
    let mut pairs = Vec::new();
    match apart(t0, t1, s0, s1)? {
        Apart::Within(b) if !b.is_nan() => pairs.push((b, t0, t1, s0, s1)),
        Apart::EndsPast => return Ok(Some(f64::INFINITY)),
        _ => return Ok(None),
    }
    for _ in 0..RUN_ALONG_PIECES {
        let Some((i, &(widest, t0, t1, s0, s1))) = pairs
            .iter()
            .enumerate()
            .max_by(|a, b| a.1 .0.total_cmp(&b.1 .0))
        else {
            break;
        };
        let tm = 0.5 * (t0 + t1);
        if widest < tol || !(t0 < tm && tm < t1) {
            break;
        }
        let mid = curve.evaluate_point(k, tm)?;
        let (lo, hi) = (s0.min(s1), s0.max(s1));
        let dropped = other.drop_point(
            k,
            &Extent1d::from_min_max(lo, hi),
            mid,
            None,
            tol,
            None,
            SolverOperation::Minimize,
        )?;
        let sm = dropped.parameter;
        if !(dropped.success && lo < sm && sm < hi) {
            break;
        }
        pairs.swap_remove(i);
        for (t0, t1, s0, s1) in [(t0, tm, s0, sm), (tm, t1, sm, s1)] {
            match apart(t0, t1, s0, s1)? {
                Apart::Within(b) if !b.is_nan() => pairs.push((b, t0, t1, s0, s1)),
                Apart::EndsPast => return Ok(Some(f64::INFINITY)),
                _ => return Ok(None),
            }
        }
    }
    Ok(pairs.iter().map(|p| p.0).max_by(f64::total_cmp))
}

/// An upper bound of the distance from `q` to the segment `[a, b]`: the distance to its
/// point at the clamped projection fraction `s` (any `s` in `[0, 1]` bounds it), widened by
/// the rounding of that point and of the difference and norm (`γ_16` of the largest
/// coordinate, `γ_4` relative). NaN for a NaN coordinate.
fn segment_distance_bound(q: Point3, a: Point3, b: Point3) -> f64 {
    let ab = b - a;
    let len2 = ab.dot(ab);
    let s = if len2 > 0.0 {
        let s = (q - a).dot(ab) / len2;
        if s.is_finite() {
            s.clamp(0.0, 1.0)
        } else {
            0.0
        }
    } else {
        0.0
    };
    let size = |v: Point3| v.x.abs().max(v.y.abs()).max(v.z.abs());
    let scale = size(q).max(size(a)).max(size(b));
    ((q - (a + s * ab)).length() + gamma(16) * scale) * (1.0 + gamma(4))
}

/// The distance from `p` to `edge_crv`, the curve of edge handle `edge`, over the edge's
/// interval and the edge parameter of the closest point; `None` when the drop fails.
fn drop_onto_edge<O: ClassObject>(
    k: &Kernel,
    geometry: &impl ClassGeometry<O>,
    (edge, edge_crv): (O, &Curve),
    p: Point3,
    tol: f64,
) -> Result<Option<(f64, f64)>> {
    let dropped = edge_crv.drop_point(
        k,
        &edge_interval(geometry, edge)?,
        p,
        None,
        tol,
        None,
        SolverOperation::Minimize,
    )?;
    Ok(dropped
        .success
        .then_some((dropped.distance, dropped.parameter)))
}

/// The part of the classified interval within which a curve must leave the band of an edge
/// for its contact with the edge to be a tangent touch ([`snap_tangent_touch_to_end`]):
/// upstream's `size_ratio` bound for a run it takes for a tangent touch (`sm_InsertSolutions`).
const TOUCH_SIZE_RATIO: f64 = 0.05;

/// The least distance from the edge, as a part of its angle to the edge times its way to the
/// curve's end, of a point solution [`snap_tangent_touch_to_end`] takes for a point of a
/// tangent touch: a quarter of a parabola's (one half), where a crossing's is zero.
const TOUCH_GAP_RATIO: f64 = 0.125;

/// Not upstream (#26813): moves the point solution `sol`, where the classification's curve
/// touches `edge` tangentially, to an end of the classified interval, when the touch
/// reaches that end.
///
/// Where two curves cross, the distance between them grows in proportion to the distance
/// from the crossing, so a root of it is the crossing to rounding. Where they are tangent
/// it grows with the square: over a stretch of `sqrt(8 tol / k)` (`k` the difference of
/// their curvatures) the curve lies within `tol` of the edge, and within the accuracy of
/// the two curves themselves over a good part of it, so the intersector's point is some
/// point of that stretch and no more (the cut in #26813: 2.4e-9 from the edge and 2.6e-4
/// from the curve's end, where an intersection curve arrives at a face's outline tangent
/// to it). When the curve also ends in that stretch, on the edge, the classification gets
/// two points on the edge for one touch, the intersector's and the curve's end, and the
/// piece between them, which lies within the band whatever it is, is taken for a run along
/// the edge ([`CurveClassification::classify_edge_interval`]): the edge is then split at
/// two points of one touch, and the pieces of faces between them have no area.
///
/// The touch reaches an end of the interval when the piece of the curve from the solution
/// to that end is proved within `tol` of the edge as a whole
/// ([`piece_within_band`]: on enclosures, never on samples).
/// It is a touch, and not the start of a run along the edge that happens to stop there,
/// when the curve is as close to the edge before the solution as after it: the piece of the
/// same parameter length on the other side of the solution is proved within `tol` of the
/// edge too. A run starts where the curve comes into the band, so the piece before a point
/// of it is outside the band once it is as long as the run; a touch has the band on both
/// sides of the solution. Two curves of nearly one curvature (two arcs whose axes lie
/// 8.4e-5 apart) stay within the band of each other over a long stretch, any piece of
/// which is a run between two points on it: the stretch is a touch only when the curve
/// is out of the band a twentieth of the classified interval before the solution
/// ([`TOUCH_SIZE_RATIO`], the size below which upstream takes a run for a tangent touch),
/// by its distance from the edge there. Two curves that cross at a small angle (two such
/// arcs, at 1e-6 rad) meet at the solution itself: it is on the edge, where a point of a
/// touch is off it by half its angle to the edge times its way to the touch (a
/// parabola's), so a solution nearer the edge than [`TOUCH_GAP_RATIO`] of that product
/// stays (the crossing: 5e-4 of it; the touches of #26813: 0.26 and 0.30). And an end at
/// a vertex of the edge is that vertex's, by the vertex's own classification: only an end
/// inside the edge, farther than `tol` and the vertex's own tolerance together from each
/// of its vertices, takes the solution. The
/// solution moves
/// only when all of this holds: the tangents at it are within upstream's tangency angle
/// (five times the angle tolerance, as its `ignore_tangency` test below), it is farther
/// than `tol` along the curve from that end (within it, it is that end already) and at
/// least as far from the interval's other end, and both pieces are proved. The solution
/// then takes the end's parameter, the edge's parameter of the end's drop onto it, and
/// that drop's distance. A failed drop or evaluation, or a piece with no enclosure, leaves
/// it as it is.
///
/// # Errors
///
/// Those of the edge's lookup; [`SolidError::Unported`] and a cancellation from the
/// evaluations.
pub(super) fn snap_tangent_touch_to_end<O: ClassObject>(
    k: &Kernel,
    geometry: &impl ClassGeometry<O>,
    classification: &CurveClassification<O>,
    sol: &mut crate::geom::solution_array::Solution<O>,
    edge: O,
    tol: f64,
) -> Result<()> {
    let Some(edge_curve) = edge_curve(geometry, edge)? else {
        return Ok(());
    };
    let source = classification.curve_geometry(geometry)?;
    if source.dim() != 3 {
        return Ok(());
    }
    let ivl = classification.interval();
    let (eb, e) = edge_of(geometry, edge, "SmEdge::GetStartVertex")?;
    let (t0, s0) = (sol.start.param(0)?, sol.start.param(1)?);
    // tangent there, by upstream's measure of a tangency
    let (Some(a), Some(b)) = (
        crate::error::ignored(source.evaluate(k, t0, 1, true, true))?,
        crate::error::ignored(edge_curve.evaluate(k, s0, 1, true, true))?,
    ) else {
        return Ok(());
    };
    let (Some(&ta), Some(&tb)) = (a.get(1), b.get(1)) else {
        return Ok(());
    };
    let Ok(mut angle) = tb.angle_between(ta) else {
        return Ok(());
    };
    if angle > core::f64::consts::FRAC_PI_2 {
        angle = core::f64::consts::PI - angle;
    }
    // written so that a NaN angle refuses
    let tangent = angle < 5.0 * crate::geom::tol::ANG_TOL_RAD;
    if !tangent {
        return Ok(());
    }
    let step = crate::geom::tol::map_to_1d_on_curve(k, tol, t0, source)?;
    // the drop of the curve's point at `t` onto the edge: its distance and edge parameter
    let drop = |t: f64| -> Result<Option<(f64, f64)>> {
        let Some(p) = crate::error::ignored(source.evaluate_point(k, t))? else {
            return Ok(None);
        };
        Ok(
            crate::error::ignored(drop_onto_edge(k, geometry, (edge, edge_curve), p, tol))?
                .flatten(),
        )
    };
    // the piece between `from` and `to` (either order) proved within the band of the edge
    let within = |from: f64, to: f64| -> Result<Option<(f64, f64)>> {
        let (Some((_, s_from)), Some((d_to, s_to))) = (drop(from)?, drop(to)?) else {
            return Ok(None);
        };
        let (lo, hi, params) = if from < to {
            (from, to, [s_from, s_to])
        } else {
            (to, from, [s_to, s_from])
        };
        let piece = Extent1d::from_min_max(lo, hi);
        let proved = crate::error::ignored(piece_within_band(
            k, source, &piece, edge_curve, params, tol,
        ))?
        .unwrap_or(false);
        Ok(proved.then_some((d_to, s_to)))
    };
    for end in [ivl.max(), ivl.min()] {
        let reach = end - t0;
        let other = t0 - reach;
        // written so that a NaN refuses
        if !(reach.abs() > step && ivl.min() <= other && other <= ivl.max()) {
            continue;
        }
        let Some((d, s)) = within(t0, end)? else {
            continue;
        };
        // that end is inside the edge, clear of its vertices: at a vertex the curve's end
        // is the vertex's, by the vertex's own classification (written so that a NaN refuses)
        let Some(p_end) = crate::error::ignored(source.evaluate_point(k, end))? else {
            continue;
        };
        let mut clear = true;
        for v in [
            topo_edge::start_vertex(eb, e)?,
            topo_edge::end_vertex(eb, e)?,
        ]
        .into_iter()
        .flatten()
        {
            // (a tolerant vertex reaches as far as its own tolerance beyond `tol`)
            let reach = tol + topo_vertex::tolerance(eb, v)?;
            clear = clear && topo_vertex::point(eb, v)?.distance(p_end) > reach;
        }
        let on_edge = d < tol;
        if !(clear && on_edge) || within(t0, other)?.is_none() {
            continue;
        }
        // a touch, not a crossing at a small angle: a parabola's point `way` from its
        // touch is `angle * way / 2` off the tangent there, a crossing is on the edge
        let Some((d0, _)) = drop(t0)? else {
            continue;
        };
        let way = reach.abs() / step * tol;
        let off_edge = d0 > TOUCH_GAP_RATIO * angle * way;
        if !off_edge {
            continue;
        }
        // a touch, by upstream's measure of one: out of the band within a twentieth of
        // the classified interval (written so that a NaN refuses)
        let far = t0 - TOUCH_SIZE_RATIO * ivl.length() * reach.signum();
        if !(ivl.min() <= far && far <= ivl.max()) {
            continue;
        }
        let Some((d_far, _)) = drop(far)? else {
            continue;
        };
        let leaves = d_far > tol;
        if !leaves {
            continue;
        }
        *sol.start.param_mut(0)? = end;
        *sol.start.param_mut(1)? = s;
        sol.start.solution_value = d;
        break;
    }
    Ok(())
}

/// Not upstream (WR-305): whether `curve` over `interval` runs along edge handle `edge`, whose
/// curve is `edge_crv`, within `tol`: the piece's two ends are farther than `tol` apart (or the
/// edge is closed and the piece goes all the way round it), and the piece of the edge's curve
/// between the drops of its two ends and the curve over
/// `interval` are proved within `tol` of each other as wholes ([`curve_runs_along`]), never
/// on samples. The drops only choose that edge piece: its ends' gaps to the interval's ends
/// are part of the bound, so a poor drop can only refuse.
///
/// **Ends apart.** Two points within the tolerance of each other are one point. A piece whose
/// two ends are that close starts and ends at one point as far as the tolerance tells: it runs
/// along no stretch of an edge between two drops (a piece about as short as the band lies
/// within it whatever its angle to the edge, as a sphere's arc clipping a box corner by about
/// the tolerance, which cuts across the corner to the edge's vertex). It runs along the edge
/// only all the way round a closed edge (its two ends one vertex): proved against the edge's
/// whole curve. Otherwise it is left as the edge intersections left it, at its ends.
///
/// **A closed edge.** On an edge whose two ends are one vertex, the drops of a piece that
/// runs along the edge through that vertex fall on either side of the edge's parameter seam,
/// and the edge piece between them runs the other way round. Where the piece between the
/// drops is not proved, that other way is tried ([`runs_through_seam`]): a drop at one end of
/// the edge's interval is the seam's point, so it is taken at the interval's other end; else
/// the curve is cut at the drop of the seam's point onto it, and each part is proved against
/// the edge piece from its end's drop to the seam's end of the edge's interval. The drops only
/// choose the edge pieces and where the curve is cut; each pair is proved as a whole, so they
/// cannot make the proof wrong.
///
/// A failed drop, two drops at one parameter, or a bound not proved: `false`.
///
/// # Errors
///
/// An unresolved handle; those of the evaluations and of the drops.
fn curve_piece_runs_along_edge<O: ClassObject>(
    k: &Kernel,
    geometry: &impl ClassGeometry<O>,
    (edge, edge_crv): (O, &Curve),
    curve: &Curve,
    interval: &Extent1d,
    tol: f64,
) -> Result<bool> {
    let target = |short| {
        let closed = closed_edge(geometry, edge)?;
        if short && !closed {
            return Ok(None);
        }
        Ok(Some((edge_interval(geometry, edge)?, closed)))
    };
    let runs = curve_matches_edge(k, (curve, interval), edge_crv, target, Proof::Tubes, tol)?;
    if runs {
        k.work_counters.add_curved_edge_run();
    }
    Ok(runs)
}

/// Prove that a trimmed curve stays within `tol` of a trimmed edge. The drops of
/// its ends choose the stretch, and [`curve_runs_along`] proves the whole pair on enclosures.
/// If the ends of a short piece drop onto the same point of an open edge, that point is
/// used in the proof.
/// `closed` says the edge has one vertex at both ends, so a stretch may pass through its seam.
///
/// # Errors
///
/// Errors from evaluating the curves, dropping points, or bounding the curve pieces.
pub fn curve_within_edge(
    k: &Kernel,
    curve: (&Curve, &Extent1d),
    (edge_crv, edge_ivl): (&Curve, &Extent1d),
    closed: bool,
    tol: f64,
) -> Result<bool> {
    let target = |_| Ok(Some((*edge_ivl, closed)));
    curve_matches_edge(k, curve, edge_crv, target, Proof::Tubes, tol)
}

/// [`curve_within_edge`] for [`curve_within_edges`]: by the curves' control points too
/// ([`Proof::ControlPoints`]), and on a closed edge also for a stretch shorter than `tol` and for
/// one that ends at its vertex or goes all the way round from there, whichever way the two curves
/// run ([`runs_from_closed_edge_vertex`]).
///
/// # Errors
///
/// Those of [`curve_within_edge`].
fn curve_within_edge_either_way(
    k: &Kernel,
    curve: (&Curve, &Extent1d),
    (edge_crv, edge_ivl): (&Curve, &Extent1d),
    closed: bool,
    tol: f64,
) -> Result<bool> {
    let target = |_| Ok(Some((*edge_ivl, closed)));
    if curve_matches_edge(k, curve, edge_crv, target, Proof::ControlPoints, tol)? {
        return Ok(true);
    }
    Ok(closed && runs_from_closed_edge_vertex(k, curve, (edge_crv, edge_ivl), tol)?)
}

/// Whether a trimmed curve with an end within `tol` of the one vertex of a closed edge runs along
/// that edge from there. The vertex is at both ends of the edge's interval, so neither the drop
/// of a point beside it nor the distance to the interval's ends says on which side of it the
/// curve lies:
/// - a curve with both ends there goes all the way round, the way its ends do not choose
///   ([`curve_matches_edge`] tried the other);
/// - a curve with one end there lies on the edge's piece on either side of the other end's drop.
///
/// Each is proved as a whole ([`runs_along`]). `false` for a curve with neither end there.
///
/// # Errors
///
/// Those of the evaluations and of the drops.
fn runs_from_closed_edge_vertex(
    k: &Kernel,
    (curve, interval): (&Curve, &Extent1d),
    (edge_crv, edge_ivl): (&Curve, &Extent1d),
    tol: f64,
) -> Result<bool> {
    let vertex = edge_crv.evaluate_point(k, edge_ivl.min())?;
    let start = curve.evaluate_point(k, interval.min())?;
    let end = curve.evaluate_point(k, interval.max())?;
    let far = match (start.distance(vertex) <= tol, end.distance(vertex) <= tol) {
        (true, true) => {
            let (whole, edge) = ((curve, interval), (edge_crv, edge_ivl));
            let reversed = !runs_reversed(k, whole, edge)?;
            return curve_runs_along_way(k, whole, edge, reversed, Proof::ControlPoints, tol);
        }
        (true, false) => end,
        (false, true) => start,
        (false, false) => return Ok(false),
    };
    let drop = edge_crv.drop_point(k, edge_ivl, far, None, tol, None, SolverOperation::Minimize)?;
    let (e0, s, e1) = (edge_ivl.min(), drop.parameter, edge_ivl.max());
    if !(drop.success && e0 < s && s < e1) {
        return Ok(false);
    }
    for side in [Extent1d::from_min_max(e0, s), Extent1d::from_min_max(s, e1)] {
        let edge = (edge_crv, &side);
        if runs_along(k, (curve, interval), edge, Proof::ControlPoints, tol)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Prove that a trimmed curve stays within `tol` of trimmed edges taken together: the whole of it
/// on one of them ([`curve_within_edge_either_way`]), or cut where the edges' ends lie on it
/// (within `tol`) and each stretch between two cuts on one of them. So a curve that runs on past
/// the last of the edges, or over a gap between two, is not on them, and a closed curve may start
/// anywhere on them. The drops only choose the cuts: every stretch is proved as a whole. Each edge
/// comes with whether it is closed (one vertex at both ends).
///
/// # Errors
///
/// Those of [`curve_within_edge`] and of dropping the edges' ends; a cancelled call.
pub fn curve_within_edges(
    k: &Kernel,
    (curve, interval): (&Curve, &Extent1d),
    edges: &[(&Curve, &Extent1d, bool)],
    tol: f64,
) -> Result<bool> {
    let on_one = |stretch: &Extent1d| -> Result<bool> {
        for &(edge_crv, edge_ivl, closed) in edges {
            k.check_cancelled("curve_within_edges")?;
            let edge = (edge_crv, edge_ivl);
            if curve_within_edge_either_way(k, (curve, stretch), edge, closed, tol)? {
                return Ok(true);
            }
        }
        Ok(false)
    };
    if on_one(interval)? {
        return Ok(true);
    }
    let mut cuts = Vec::new();
    for t in [interval.min(), interval.max()] {
        cuts.push((t, curve.evaluate_point(k, t)?));
    }
    for &(edge_crv, edge_ivl, _) in edges {
        for s in [edge_ivl.min(), edge_ivl.max()] {
            let end = edge_crv.evaluate_point(k, s)?;
            let drop =
                curve.drop_point(k, interval, end, None, tol, None, SolverOperation::Minimize)?;
            if !(drop.success && drop.distance <= tol) {
                continue;
            }
            // two ends of edges that meet are one cut, and so is one at the curve's own end
            let at = curve.evaluate_point(k, drop.parameter)?;
            if cuts.iter().all(|(_, cut)| cut.distance(at) > tol) {
                cuts.push((drop.parameter, at));
            }
        }
    }
    if cuts.len() == 2 {
        return Ok(false);
    }
    cuts.sort_by(|a, b| a.0.total_cmp(&b.0));
    for pair in cuts.windows(2) {
        let [(from, _), (to, _)] = pair else {
            continue;
        };
        if !on_one(&Extent1d::from_min_max(*from, *to))? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Resolve the target only after measuring the distance between the curve ends. The
/// classifier can decline a short open run before it needs the edge interval.
fn curve_matches_edge(
    k: &Kernel,
    (curve, interval): (&Curve, &Extent1d),
    edge_crv: &Curve,
    target: impl FnOnce(bool) -> Result<Option<(Extent1d, bool)>>,
    proof: Proof,
    tol: f64,
) -> Result<bool> {
    let ends = [
        curve.evaluate_point(k, interval.min())?,
        curve.evaluate_point(k, interval.max())?,
    ];
    let [a, b] = ends;
    let apart = a.distance(b);
    if apart.is_nan() {
        return Ok(false);
    }
    let short = apart <= tol;
    let Some((edge_ivl, closed)) = target(short)? else {
        return Ok(false);
    };
    if short && closed {
        // Close ends on a closed edge can bound a loop, or a piece shorter than `tol`, which only
        // `Proof::ControlPoints` goes on to look for, as for any other piece.
        let loops = runs_along(k, (curve, interval), (edge_crv, &edge_ivl), proof, tol)?;
        if loops || proof == Proof::Tubes {
            return Ok(loops);
        }
    }
    let mut params = [0.0; 2];
    for (p, s) in ends.into_iter().zip(params.iter_mut()) {
        let drop =
            edge_crv.drop_point(k, &edge_ivl, p, None, tol, None, SolverOperation::Minimize)?;
        if !drop.success {
            return Ok(false);
        }
        *s = drop.parameter;
    }
    let [s0, s1] = params;
    if short && !closed && s0.is_finite() && s0 == s1 {
        return piece_within_band(k, curve, interval, edge_crv, params, tol);
    }
    // written so that a NaN parameter refuses
    if !(s0 < s1 || s1 < s0) {
        return Ok(false);
    }
    let between = Extent1d::from_min_max(s0.min(s1), s0.max(s1));
    let mut runs = runs_along(k, (curve, interval), (edge_crv, &between), proof, tol)?;
    if !runs && closed {
        runs = runs_through_seam(
            k,
            (edge_crv, &edge_ivl),
            (curve, interval),
            params,
            proof,
            tol,
        )?;
    }
    Ok(runs)
}

/// Whether edge handle `edge` is closed: its two ends are one vertex.
///
/// # Errors
///
/// An unresolved handle.
fn closed_edge<O: ClassObject>(geometry: &impl ClassGeometry<O>, edge: O) -> Result<bool> {
    let (eb, e) = edge_of(geometry, edge, "SmEdge::GetStartVertex")?;
    let (start_v, end_v) = (
        topo_edge::start_vertex(eb, e)?,
        topo_edge::end_vertex(eb, e)?,
    );
    Ok(start_v.is_some() && start_v == end_v)
}

/// Not upstream (#18065): a certified upper bound of the distance between `curve` over
/// `interval` and the piece of edge handle `edge` (curve `edge_crv`) between the drops of its
/// ends ([`run_along_gap_bound`]), when it is within the tolerance of a vertex of the edge whose
/// ball holds an end of the piece and that tolerance is wider than `tol`; else `None`.
///
/// A round's arc that leaves a straight edge tangentially, at the edge's end, departs from it
/// quadratically: it stays within the band over most of its length and leaves it near the end,
/// inside the ball the vertex there already has. Its distance from the edge, bounded over the
/// whole piece on enclosures, is the tolerance the edge needs for the piece to run along it:
/// any piece within that bound of the edge lies within the raised edge's tolerance, wherever
/// along the piece the bound is reached, so no tangency or position of the gap is required.
/// Taken only within that vertex's tolerance, the edge is not raised past a tolerance its end
/// already has (its other vertex can rise to the bound with it). The edge is open (a closed edge's pieces run through its seam,
/// [`runs_through_seam`]), the piece's ends are farther than `tol` apart and drop onto the edge
/// at two parameters.
///
/// `raises` tells that the caller may raise the edge to the bound. One that may not only asks
/// whether the bound is below `tol`, so a piece shown past `tol` is not bounded further.
///
/// # Errors
///
/// An unresolved handle; those of the evaluations and of the drops.
fn tail_gap_within_vertex_ball<O: ClassObject>(
    k: &Kernel,
    geometry: &impl ClassGeometry<O>,
    (edge, edge_crv): (O, &Curve),
    curve: &Curve,
    interval: &Extent1d,
    tol: f64,
    raises: bool,
) -> Result<Option<f64>> {
    if closed_edge(geometry, edge)? {
        return Ok(None);
    }
    let ends = [
        curve.evaluate_point(k, interval.min())?,
        curve.evaluate_point(k, interval.max())?,
    ];
    // written so that a NaN distance refuses
    if ends[0].distance(ends[1]).partial_cmp(&tol) != Some(core::cmp::Ordering::Greater) {
        return Ok(None);
    }
    let mut params = [0.0; 2];
    for (p, s) in ends.into_iter().zip(params.iter_mut()) {
        let Some((_, param)) = drop_onto_edge(k, geometry, (edge, edge_crv), p, tol)? else {
            return Ok(None);
        };
        *s = param;
    }
    let [s0, s1] = params;
    if !(s0 < s1 || s1 < s0) {
        return Ok(None);
    }
    // the widest tolerance of the edge's vertices whose ball holds an end of the piece
    let (eb, e) = edge_of(geometry, edge, "SmEdge::GetStartVertex")?;
    let mut ball = 0.0_f64;
    for v in [
        topo_edge::start_vertex(eb, e)?,
        topo_edge::end_vertex(eb, e)?,
    ]
    .into_iter()
    .flatten()
    {
        let (vt, vp) = (topo_vertex::tolerance(eb, v)?, topo_vertex::point(eb, v)?);
        if ends.iter().any(|p| p.distance(vp) <= vt) && vt > ball {
            ball = vt;
        }
    }
    if ball.partial_cmp(&tol) != Some(core::cmp::Ordering::Greater) {
        return Ok(None);
    }
    let gap = run_along_gap_bound_up_to(
        k,
        curve,
        interval,
        edge_crv,
        &Extent1d::from_min_max(s0.min(s1), s0.max(s1)),
        tol,
        if raises { ball } else { tol },
    )?;
    Ok(gap.filter(|&g| g <= ball))
}

/// Not upstream (WR-305): whether `curve` over `interval` runs along the closed edge with curve
/// `edge_crv` and interval `edge_ivl`, through the
/// edge's parameter seam, its ends dropping onto the edge at `[s0, s1]` (see
/// [`curve_piece_runs_along_edge`], "A closed edge"): with a drop at one end of the edge's
/// interval taken at its other end, or cut at the seam. `false` for a failed drop of the
/// seam's point, a cut at either end of `interval`, or a part not proved.
///
/// # Errors
///
/// Those of the evaluations and of the drops.
fn runs_through_seam(
    k: &Kernel,
    (edge_crv, edge_ivl): (&Curve, &Extent1d),
    (curve, interval): (&Curve, &Extent1d),
    [s0, s1]: [f64; 2],
    proof: Proof,
    tol: f64,
) -> Result<bool> {
    let (e0, e1) = (edge_ivl.min(), edge_ivl.max());
    let (t0, t1) = (interval.min(), interval.max());
    // an end that drops onto the seam is at either end of the edge's interval
    let other_end = |s: f64| {
        if s == e0 {
            Some(e1)
        } else if s == e1 {
            Some(e0)
        } else {
            None
        }
    };
    for flipped in [
        other_end(s0).map(|f| [f, s1]),
        other_end(s1).map(|f| [s0, f]),
    ]
    .into_iter()
    .flatten()
    {
        let [u0, u1] = flipped;
        if (u0 < u1 || u1 < u0)
            && runs_along(
                k,
                (curve, interval),
                (edge_crv, &Extent1d::from_min_max(u0.min(u1), u0.max(u1))),
                proof,
                tol,
            )?
        {
            return Ok(true);
        }
    }
    let seam = edge_crv.evaluate_point(k, e0)?;
    let dropped = curve.drop_point(
        k,
        interval,
        seam,
        None,
        tol,
        None,
        SolverOperation::Minimize,
    )?;
    let tm = dropped.parameter;
    if !(dropped.success && t0 < tm && tm < t1) {
        return Ok(false);
    }
    // the curve's start runs to the seam's end of the edge's interval past its own drop, the
    // end from the other end of the interval
    let (first, second) = if s1 < s0 {
        ((s0, e1), (e0, s1))
    } else {
        ((e0, s0), (s1, e1))
    };
    for ((c0, c1), (u0, u1)) in [((t0, tm), first), ((tm, t1), second)] {
        if u0.partial_cmp(&u1) != Some(core::cmp::Ordering::Less)
            || !runs_along(
                k,
                (curve, &Extent1d::from_min_max(c0, c1)),
                (edge_crv, &Extent1d::from_min_max(u0, u1)),
                proof,
                tol,
            )?
        {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Not upstream (#15718): whether `curve` over `interval` runs along the line of
/// `edge_curve` over `edge_interval` within `tol`, both curves lines. The distance from a
/// point to the edge's line is the norm of an affine function of the point, hence convex
/// along the interval, so its two ends bound it, exactly up to the rounding counted here: a certificate, not a sample. `false` for a curve that is not
/// a line and for an edge of zero length.
///
/// # Errors
///
/// Those of the end evaluations.
pub(crate) fn straight_run_on_line(
    k: &Kernel,
    curve: &Curve,
    interval: &Extent1d,
    edge_curve: &Curve,
    edge_interval: &Extent1d,
    tol: f64,
) -> Result<bool> {
    let line = |c: &Curve| matches!(c.kind(), CurveKind::Line(_));
    if !line(curve) || !line(edge_curve) {
        return Ok(false);
    }
    let (e0, e1) = (
        edge_curve.evaluate_point(k, edge_interval.min())?,
        edge_curve.evaluate_point(k, edge_interval.max())?,
    );
    let along = e1 - e0;
    let length = along.length();
    let mut within = length > 0.0;
    for t in [interval.min(), interval.max()] {
        let p = curve.evaluate_point(k, t)?;
        // |(p - e0) x along| / |along|: the differences carry an absolute error of a few
        // units in the last place of the coordinates, which the direction `along / |along|`
        // amplifies by |p - e0| / |along|; the cross product, its length and the division
        // add a few relative roundings
        let w = p - e0;
        let rounding =
            gamma(16) * (p.length() + e0.length() + e1.length()) * (1.0 + w.length() / length);
        within &= w.cross(along).length() / length + rounding < tol;
    }
    Ok(within)
}

/// Whether `object` is an edge or vertex handle (used by the harness to keep stand-ins of
/// other kinds away from the topology paths).
#[must_use]
pub fn is_topology_handle<O: ClassObject>(object: O) -> bool {
    matches!(
        object.class_kind(),
        ClassObjectKind::Edge | ClassObjectKind::Vertex
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::curve::line::Line;

    #[derive(Debug, Clone, Copy, PartialEq)]
    struct H(usize, ClassObjectKind);

    impl ClassObject for H {
        fn class_kind(&self) -> ClassObjectKind {
            self.1
        }
    }

    struct Geo(Vec<Curve>);

    impl ClassGeometry<H> for Geo {
        fn curve(&self, o: H) -> Option<&Curve> {
            self.0.get(o.0)
        }
        fn surface(&self, _: H) -> Option<&Surface> {
            None
        }
        fn volume(&self, _: H) -> Option<&crate::surface::volume::Volume> {
            None
        }
        fn point(&self, _: H) -> Option<Point3> {
            None
        }
    }

    fn setup(k: &Kernel, bounds: &[f64]) -> (Geo, CurveClassification<H>) {
        let line = Line::from_points(Point3::new(0.0, 0.0, 0.0), Point3::new(1.0, 0.0, 0.0), 3);
        let geo = Geo(vec![Curve::from(line)]);
        let mut cc = CurveClassification::<H>::new(k);
        cc.set_curve(Some(H(0, ClassObjectKind::Curve)), false);
        let n = bounds.len() - 1;
        cc.set_size(k, n).expect("size");
        for (i, w) in bounds.windows(2).enumerate() {
            let ivl = cc.at_mut(i).expect("interval");
            ivl.interval = Extent1d::from_min_max(w[0], w[1]);
        }
        (geo, cc)
    }

    #[test]
    fn nan_curve_ends_skip_the_edge_lookup() {
        let k = Kernel::default();
        let (geometry, _) = setup(&k, &[0.0, 1.0]);
        let missing_edge = H(1, ClassObjectKind::Edge);
        let edge_curve = &geometry.0[0];
        let curve = Curve::from(Line::from_points(
            Point3::new(-f64::MAX, 0.0, 0.0),
            Point3::new(f64::MAX, 0.0, 0.0),
            3,
        ));
        let interval = Extent1d::from_min_max(0.0, 1.0);
        let a = curve.evaluate_point(&k, interval.min()).unwrap();
        let b = curve.evaluate_point(&k, interval.max()).unwrap();
        assert!(a.distance(b).is_nan());
        let runs = curve_piece_runs_along_edge(
            &k,
            &geometry,
            (missing_edge, edge_curve),
            &curve,
            &interval,
            1e-5,
        )
        .unwrap();
        assert!(!runs);
    }

    #[test]
    fn find_interval_inside_and_boundary() {
        let k = Kernel::default();
        let (geo, cc) = setup(&k, &[0.0, 1.0, 2.0]);
        let tol = 1e-6;
        let r = cc
            .find_interval(&k, &geo, 0.5, BIG_DOUBLE, tol)
            .expect("inside");
        assert_eq!((r.index, r.position), (0, IntervalPosition::Inside));
        let r = cc
            .find_interval(&k, &geo, 1.0, BIG_DOUBLE, tol)
            .expect("boundary");
        assert_eq!((r.index, r.position), (0, IntervalPosition::End));
        let r = cc
            .find_interval(&k, &geo, 1.5, BIG_DOUBLE, tol)
            .expect("inside");
        assert_eq!((r.index, r.position), (1, IntervalPosition::Inside));
    }

    /// #18342: on a line 2 469 134 long over [0, 1] (a loop bisector across an
    /// infinite cylinder's ±1234567 axial sentinel range), a parameter 1.43e-9 inside
    /// an interval end is within `SM_EFF_ZERO_PARAM` of it yet 3.5e-3 away in 3D: it is
    /// an interior point, not that end. Within the 3D tolerance it still snaps.
    #[test]
    fn find_interval_does_not_snap_a_3d_distinct_point_on_a_fast_curve() {
        let k = Kernel::default();
        let line = Line::from_points(
            Point3::new(0.0, 0.0, 1_234_567.0),
            Point3::new(0.0, 0.0, -1_234_567.0),
            3,
        );
        let geo = Geo(vec![Curve::from(line)]);
        let mut cc = CurveClassification::<H>::new(&k);
        cc.set_curve(Some(H(0, ClassObjectKind::Curve)), false);
        cc.set_size(&k, 2).expect("size");
        for (i, w) in [0.0, 0.5, 1.0].windows(2).enumerate() {
            cc.at_mut(i).expect("interval").interval = Extent1d::from_min_max(w[0], w[1]);
        }
        let tol = 1e-7;
        // 3.538e-3 above the end at 0.5 (z = 0): a distinct point inside interval 0
        let far = 0.5 - 3.538e-3 / 2_469_134.0;
        assert!(0.5 - far < crate::math::EFF_ZERO_PARAM);
        let r = cc
            .find_interval(&k, &geo, far, BIG_DOUBLE, tol)
            .expect("far");
        assert_eq!((r.index, r.position), (0, IntervalPosition::Inside));
        // the same distance past the end, at the start of interval 1
        let far = 0.5 + 3.538e-3 / 2_469_134.0;
        let r = cc
            .find_interval(&k, &geo, far, BIG_DOUBLE, tol)
            .expect("far");
        assert_eq!((r.index, r.position), (1, IntervalPosition::Inside));
        // 1e-9 in 3D: the same point, snapped as before
        let near = 0.5 - 1e-9 / 2_469_134.0;
        let r = cc
            .find_interval(&k, &geo, near, BIG_DOUBLE, tol)
            .expect("near");
        assert_eq!((r.index, r.position), (0, IntervalPosition::End));
    }

    /// #31831: on an interval shorter than `EFF_ZERO_PARAM` (e.g. a 1e-4 seam stub on an
    /// `R = 10_000` sphere), `param == ivl.min()` lies within `EFF_ZERO_PARAM` of `ivl.max()`
    /// too, and must match `Start` rather than `End`.
    #[test]
    fn find_interval_prefers_nearer_end_on_short_interval() {
        let k = Kernel::default();
        let line = Line::from_points(
            Point3::new(0.0, 0.0, -10_000.0),
            Point3::new(0.0, 0.0, 10_000.0),
            3,
        );
        let geo = Geo(vec![Curve::from(line)]);
        let mut cc = CurveClassification::<H>::new(&k);
        cc.set_curve(Some(H(0, ClassObjectKind::Curve)), false);
        cc.set_size(&k, 2).expect("size");
        let stub = 3.5e-9;
        assert!(stub < crate::math::EFF_ZERO_PARAM);
        cc.at_mut(0).expect("stub").interval = Extent1d::from_min_max(0.0, stub);
        cc.at_mut(1).expect("rest").interval = Extent1d::from_min_max(stub, 1.0);
        let tol = 1e-5;
        let r0 = cc
            .find_interval(&k, &geo, 0.0, BIG_DOUBLE, tol)
            .expect("start");
        assert_eq!((r0.index, r0.position), (0, IntervalPosition::Start));
        let r1 = cc
            .find_interval(&k, &geo, stub, BIG_DOUBLE, tol)
            .expect("end");
        assert_eq!((r1.index, r1.position), (0, IntervalPosition::End));
    }

    /// #31831: inserting a sub-`EFF_ZERO_PARAM` interior vertex before the endpoint vertex
    /// must split the short interval in monotone parameter order without inverting endpoints
    /// or overlapping intervals.
    #[test]
    fn insert_point_class_keeps_monotone_intervals_for_reversed_presnap_vertices() {
        let k = Kernel::default();
        let mut brep = crate::topology::Brep::new();
        let mut add_v = |x: f64| {
            brep.add_vertex_record(crate::topology::Vertex {
                point: Point3::new(x, 0.0, 0.0),
                tolerance: 1e-5,
                ..Default::default()
            })
            .expect("vertex")
        };
        let v_start = add_v(0.0);
        let v_near_start = add_v(2e-5);
        let v_near_end = add_v(10_000.0 - 2e-5);
        let v_end = add_v(10_000.0);
        let line = Line::from_points(
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(10_000.0, 0.0, 0.0),
            3,
        );
        let geo = EditedBox {
            brep,
            curve: Curve::from(line),
            records: crate::topology::topology::NotifyRecords::default(),
            attributes: crate::geom::attribute::AttributeStore::default(),
        };
        let mut cc = CurveClassification::<T>::new(&k);
        cc.set_curve(Some(T::Curve), false);
        cc.set_size(&k, 1).expect("size");
        cc.at_mut(0).expect("ivl").interval = Extent1d::from_min_max(0.0, 1.0);
        let make_pc = |v: VertexId, t: f64| {
            let mut pc = PointClassification::new(1e-5);
            pc.set_class_object(
                PointClassType::Vertex,
                Some(T::Entity(EntityRef::Vertex(v))),
            );
            pc.set_pre_snap_param(t);
            pc
        };
        let dt = 2e-9;
        assert!(dt < crate::math::EFF_ZERO_PARAM);
        // Insert inner vertices first (snapping to 0.0 and 1.0), then endpoint vertices.
        cc.insert_point_class(&k, &geo, &make_pc(v_near_start, dt), dt, BIG_DOUBLE, false)
            .expect("near start");
        cc.insert_point_class(
            &k,
            &geo,
            &make_pc(v_near_end, 1.0 - dt),
            1.0 - dt,
            BIG_DOUBLE,
            false,
        )
        .expect("near end");
        cc.insert_point_class(&k, &geo, &make_pc(v_start, 0.0), 0.0, BIG_DOUBLE, false)
            .expect("start");
        cc.insert_point_class(&k, &geo, &make_pc(v_end, 1.0), 1.0, BIG_DOUBLE, false)
            .expect("end");

        assert_eq!(cc.size(), 3);
        let ivls: Vec<_> = (0..cc.size()).map(|i| *cc.at(i).expect("ivl")).collect();
        assert_eq!(ivls[0].interval.min(), 0.0);
        assert_eq!(ivls[0].interval.max(), dt);
        assert_eq!(
            ivls[0].start.object(),
            Some(T::Entity(EntityRef::Vertex(v_start)))
        );
        assert_eq!(
            ivls[0].end.object(),
            Some(T::Entity(EntityRef::Vertex(v_near_start)))
        );
        assert_eq!(ivls[1].interval.min(), dt);
        assert_eq!(ivls[1].interval.max(), 1.0 - dt);
        assert_eq!(
            ivls[1].start.object(),
            Some(T::Entity(EntityRef::Vertex(v_near_start)))
        );
        assert_eq!(
            ivls[1].end.object(),
            Some(T::Entity(EntityRef::Vertex(v_near_end)))
        );
        assert_eq!(ivls[2].interval.min(), 1.0 - dt);
        assert_eq!(ivls[2].interval.max(), 1.0);
        assert_eq!(
            ivls[2].start.object(),
            Some(T::Entity(EntityRef::Vertex(v_near_end)))
        );
        assert_eq!(
            ivls[2].end.object(),
            Some(T::Entity(EntityRef::Vertex(v_end)))
        );

        // A rejected reversed boundary split (mid already classified to another object)
        // must leave the interval bounds and existing boundary classification unchanged.
        let mut rejected = CurveClassification::<T>::new(&k);
        rejected.set_curve(Some(T::Curve), false);
        rejected.set_size(&k, 1).expect("size");
        {
            let slot = rejected.at_mut(0).expect("ivl");
            slot.interval = Extent1d::from_min_max(dt, 1.0);
            slot.start = make_pc(v_near_start, dt);
            slot.mid.set_class_object(
                PointClassType::Vertex,
                Some(T::Entity(EntityRef::Vertex(v_end))),
            );
        }
        let inserted = rejected
            .insert_point_class(&k, &geo, &make_pc(v_start, 0.0), 0.0, BIG_DOUBLE, false)
            .expect("rejected start");
        assert!(!inserted);
        assert_eq!(rejected.size(), 1);
        let unchanged = *rejected.at(0).expect("ivl");
        assert_eq!(unchanged.interval.min(), dt);
        assert_eq!(
            unchanged.start.object(),
            Some(T::Entity(EntityRef::Vertex(v_near_start)))
        );
    }

    #[test]
    fn find_interval_snaps_on_the_parameter_without_a_curve() {
        // no classification curve: no 3D separation to measure, so upstream's
        // parameter snap stands instead of failing on the missing curve
        let k = Kernel::default();
        let geo = Geo(Vec::new());
        let mut cc = CurveClassification::<H>::new(&k);
        cc.set_size(&k, 2).expect("size");
        for (i, w) in [0.0, 0.5, 1.0].windows(2).enumerate() {
            cc.at_mut(i).expect("interval").interval = Extent1d::from_min_max(w[0], w[1]);
        }
        let r = cc
            .find_interval(&k, &geo, 0.5 - 1e-9, BIG_DOUBLE, 1e-6)
            .expect("snaps to the end");
        assert_eq!((r.index, r.position), (0, IntervalPosition::End));
        let r = cc
            .find_interval(&k, &geo, 0.5 + 1e-9, BIG_DOUBLE, 1e-6)
            .expect("snaps to the start");
        assert_eq!((r.index, r.position), (1, IntervalPosition::Start));
    }

    #[test]
    fn find_interval_beyond_the_ends_snaps_on_a_straight_curve() {
        // upstream tests the signed distance along the tangent against the end point, which
        // is on the wrong side for a parameter beyond a monotone curve: it always snaps
        let k = Kernel::default();
        let (geo, cc) = setup(&k, &[0.0, 1.0]);
        let r = cc
            .find_interval(&k, &geo, 5.0, BIG_DOUBLE, 1e-6)
            .expect("snaps to the end");
        assert_eq!((r.index, r.position), (0, IntervalPosition::End));
        assert_eq!(r.end_dist_3d, 4.0);
        let r = cc
            .find_interval(&k, &geo, -5.0, BIG_DOUBLE, 1e-6)
            .expect("snaps to the start");
        assert_eq!((r.index, r.position), (0, IntervalPosition::Start));
        assert_eq!(r.end_dist_3d, 5.0);
    }

    #[test]
    fn insert_splits_the_interval() {
        let k = Kernel::default();
        let (geo, mut cc) = setup(&k, &[0.0, 1.0]);
        let pc = PointClassification::<H>::new(1e-6);
        let r = cc.insert_point_class(&k, &geo, &pc, 0.5, BIG_DOUBLE, false);
        assert!(r.is_ok(), "{r:?}");
    }

    #[test]
    fn remove_end_resets_classification() {
        let k = Kernel::default();
        let (_, mut cc) = setup(&k, &[0.0, 1.0]);
        let ivl = cc.at_mut(0).expect("ivl");
        ivl.start
            .set_class_object(PointClassType::Curve, Some(H(0, ClassObjectKind::Curve)));
        cc.remove_point_class(0, IntervalPosition::Start)
            .expect("remove");
        assert_eq!(
            cc.at(0).expect("ivl").start.point_class(),
            PointClassType::Unknown
        );
        let e = cc
            .remove_point_class(0, IntervalPosition::Inside)
            .unwrap_err();
        assert_eq!(
            e.intersect_failure(),
            Some(&IntersectFailure::PositionNotAnEnd)
        );
        assert_eq!(e.sm_status(), Some(crate::error::SM_ERR));
        let e = cc
            .remove_point_class(3, IntervalPosition::Start)
            .unwrap_err();
        assert_eq!(
            e.intersect_failure(),
            Some(&IntersectFailure::IntervalIndexPastEnd { index: 3, size: 1 })
        );
    }

    /// A parameter off an end of the classified curve, whose end point (a surf/surf/surf
    /// point) lies a unit beyond it, is refused with the distance and the tolerance it would
    /// snap within.
    #[test]
    fn a_parameter_off_the_curve_names_the_end_and_its_distance() {
        let k = Kernel::default();
        let (geo, mut cc) = setup(&k, &[0.0, 1.0]);
        let ivl = cc.at_mut(0).expect("ivl");
        ivl.start.set_sss_point(Point3::new(-3.0, 0.0, 0.0));
        ivl.end.set_sss_point(Point3::new(3.0, 0.0, 0.0));
        for (param, past_end) in [(-2.0, false), (2.0, true)] {
            let e = cc
                .find_interval(&k, &geo, param, BIG_DOUBLE, 1e-6)
                .unwrap_err();
            let Some(&IntersectFailure::ParameterOffClassifiedCurve {
                past_end: end,
                distance,
                tolerance,
            }) = e.intersect_failure()
            else {
                panic!("{e}");
            };
            assert_eq!(end, past_end);
            assert!((distance - 1.0).abs() < 1e-9, "{distance}");
            assert!(tolerance > 0.0 && tolerance < distance, "{tolerance}");
            assert_eq!(e.sm_status(), Some(crate::error::SM_ERR_OUTSIDE_OF_DOMAIN));
        }
    }

    #[test]
    fn find_interval_without_intervals_is_an_error() {
        let k = Kernel::default();
        let (geo, _) = setup(&k, &[0.0, 1.0]);
        let mut cc = CurveClassification::<H>::new(&k);
        cc.set_curve(Some(H(0, ClassObjectKind::Curve)), false);
        // upstream reads m_pData[0]: undefined
        assert!(cc.find_interval(&k, &geo, 0.5, BIG_DOUBLE, 1e-6).is_err());
        assert!(cc.find_point_class(&k, &geo, 0.5, 1e-6).is_err());
    }

    #[test]
    fn find_point_class_returns_the_boundary_or_interior() {
        let k = Kernel::default();
        let (geo, mut cc) = setup(&k, &[0.0, 1.0, 2.0]);
        let edge = H(1, ClassObjectKind::Edge);
        cc.at_mut(0)
            .expect("ivl")
            .mid
            .set_class_object(PointClassType::Edge, Some(edge));
        let pc = cc.find_point_class(&k, &geo, 0.5, 1e-6).expect("inside");
        assert_eq!(pc.point_class(), PointClassType::Edge);
        let pc = cc.find_point_class(&k, &geo, 1.5, 1e-6).expect("inside");
        assert_eq!(pc.point_class(), PointClassType::Unknown);
    }

    #[test]
    fn is_coincident_follows_the_interval_interiors() {
        let k = Kernel::default();
        let (geo, mut cc) = setup(&k, &[0.0, 1.0, 2.0]);
        let edge = H(1, ClassObjectKind::Edge);
        for j in 0..2 {
            cc.at_mut(j)
                .expect("ivl")
                .mid
                .set_class_object(PointClassType::Edge, Some(edge));
        }
        let tol = 1e-6;
        let all = Extent1d::from_min_max(0.2, 1.8);
        assert!(cc.is_coincident(&k, &geo, &all, tol).expect("walk"));
        // an interval that only touches the second interval at its start skips it
        let first = Extent1d::from_min_max(0.2, 1.0);
        assert!(cc.is_coincident(&k, &geo, &first, tol).expect("walk"));
        cc.at_mut(1)
            .expect("ivl")
            .mid
            .set_class_object(PointClassType::Unknown, None);
        assert!(!cc.is_coincident(&k, &geo, &all, tol).expect("walk"));
        assert!(cc.is_coincident(&k, &geo, &first, tol).expect("walk"));
    }

    #[test]
    fn squeeze_without_overlaps_changes_nothing() {
        let k = Kernel::default();
        let (geo, mut cc) = setup(&k, &[0.0, 1.0, 2.0]);
        let (_, mut other) = setup(&k, &[0.0, 1.0, 2.0]);
        let before = cc.clone();
        fix_problems_by_squeezing(&k, &geo, &mut cc, &mut other).expect("squeeze");
        assert_eq!(cc.size(), before.size());
        // a zero-length interval maps to one boundary of `other`: it is squeezed out
        // (ConnectIntervals)
        let (_, mut squeezed) = setup(&k, &[0.0, 1.0, 1.0, 2.0]);
        fix_problems_by_squeezing(&k, &geo, &mut squeezed, &mut other).expect("squeeze");
        assert_eq!(squeezed.size(), 2);
    }

    /// A unit box with handles for its entities, `H(index into entities, kind)`, and the
    /// classification curves after them.
    struct BoxGeo {
        brep: crate::topology::Brep,
        entities: Vec<EntityRef>,
        curves: Vec<Curve>,
    }

    impl BoxGeo {
        fn handle(&self, e: EntityRef) -> H {
            let kind = match e {
                EntityRef::Vertex(_) => ClassObjectKind::Vertex,
                EntityRef::Edge(_) => ClassObjectKind::Edge,
                _ => ClassObjectKind::Face,
            };
            let i = self.entities.iter().position(|&x| x == e).expect("listed");
            H(i, kind)
        }
        fn vertex_at(&self, p: Point3) -> VertexId {
            crate::topology::brep::p1::vertices(&self.brep, None)
                .expect("vertices")
                .into_iter()
                .find(|&v| {
                    topo_vertex::point(&self.brep, v)
                        .expect("point")
                        .distance(p)
                        < 1e-12
                })
                .expect("a vertex there")
        }
    }

    impl ClassGeometry<H> for BoxGeo {
        fn curve(&self, o: H) -> Option<&Curve> {
            self.curves.get(o.0.checked_sub(self.entities.len())?)
        }
        fn surface(&self, _: H) -> Option<&Surface> {
            None
        }
        fn volume(&self, _: H) -> Option<&crate::surface::volume::Volume> {
            None
        }
        fn point(&self, _: H) -> Option<Point3> {
            None
        }
        fn topology_entity(&self, o: H) -> Option<(&crate::topology::Brep, EntityRef)> {
            self.entities.get(o.0).map(|&e| (&self.brep, e))
        }
        fn topology_handle(&self, e: EntityRef) -> Option<H> {
            self.entities.contains(&e).then(|| self.handle(e))
        }
    }

    /// The top face of the unit box, its edge from (0, 0, 1) to (1, 0, 1) and the vertex
    /// (1, 0, 1); a classification of the line from `from` to (1, 0, 1) on that face, one
    /// interval, its start unclassified and its end on the vertex.
    fn along_top_edge(from: Point3) -> (Kernel, BoxGeo, CurveClassification<H>, H) {
        along_top_edge_by(Curve::from(Line::from_points(
            from,
            Point3::new(1.0, 0.0, 1.0),
            3,
        )))
    }

    /// [`along_top_edge`] for `curve`, which ends at (1, 0, 1) at parameter 1 and is
    /// classified over `[0, 1]`.
    fn along_top_edge_by(curve: Curve) -> (Kernel, BoxGeo, CurveClassification<H>, H) {
        let mut k = Kernel::default();
        let brep = crate::primitive::api_primitives::create_box(
            &mut k,
            Point3::new(0.0, 0.0, 0.0),
            1.0,
            1.0,
            1.0,
        )
        .expect("box");
        let mut entities = Vec::new();
        for v in crate::topology::brep::p1::vertices(&brep, None).expect("vertices") {
            entities.push(EntityRef::Vertex(v));
        }
        for e in crate::topology::brep::p1::edges(&brep, None).expect("edges") {
            entities.push(EntityRef::Edge(e));
        }
        for f in crate::topology::brep::p1::faces(&brep, None).expect("faces") {
            entities.push(EntityRef::Face(f));
        }
        let end = Point3::new(1.0, 0.0, 1.0);
        let geo = BoxGeo {
            brep,
            entities,
            curves: vec![curve],
        };
        let (corner, other, far) = (
            geo.vertex_at(end),
            geo.vertex_at(Point3::new(0.0, 0.0, 1.0)),
            geo.vertex_at(Point3::new(0.0, 1.0, 1.0)),
        );
        let faces_of = |v| topo_vertex::faces(&geo.brep, v).expect("faces");
        let top = faces_of(corner)
            .into_iter()
            .find(|f| faces_of(other).contains(f) && faces_of(far).contains(f))
            .expect("top face");
        let edge = topo_vertex::edges(&geo.brep, corner, Some(top))
            .expect("edges")
            .into_iter()
            .find(|&e| {
                [
                    topo_edge::start_vertex(&geo.brep, e),
                    topo_edge::end_vertex(&geo.brep, e),
                ]
                .into_iter()
                .any(|v| v.expect("vertex") == Some(other))
            })
            .expect("the edge along x");
        let mut cc = CurveClassification::<H>::new(&k);
        cc.set_curve(Some(H(geo.entities.len(), ClassObjectKind::Curve)), false);
        cc.set_face(Some(geo.handle(EntityRef::Face(top))));
        cc.set_size(&k, 1).expect("size");
        let ivl = cc.at_mut(0).expect("interval");
        ivl.interval = Extent1d::from_min_max(0.0, 1.0);
        ivl.end.set_class_object(
            PointClassType::Vertex,
            Some(geo.handle(EntityRef::Vertex(corner))),
        );
        let edge = geo.handle(EntityRef::Edge(edge));
        (k, geo, cc, edge)
    }

    /// A handle that is its entity (the vertices and edges a split makes have theirs), or
    /// the classification's curve.
    #[derive(Debug, Clone, Copy, PartialEq)]
    enum T {
        Entity(EntityRef),
        Curve,
    }

    impl ClassObject for T {
        fn class_kind(&self) -> ClassObjectKind {
            match self {
                Self::Entity(EntityRef::Vertex(_)) => ClassObjectKind::Vertex,
                Self::Entity(EntityRef::Edge(_)) => ClassObjectKind::Edge,
                Self::Entity(_) => ClassObjectKind::Face,
                Self::Curve => ClassObjectKind::Curve,
            }
        }
    }

    /// A unit box that a classification's merges edit, and the classification's curve.
    struct EditedBox {
        brep: crate::topology::Brep,
        curve: Curve,
        records: crate::topology::topology::NotifyRecords,
        attributes: crate::geom::attribute::AttributeStore,
    }

    fn entity_key(e: EntityRef) -> crate::geom::object::ObjectRef {
        let (kind, index) = match e {
            EntityRef::Brep(v) => (16011, v.index()),
            EntityRef::Shell(v) => (16013, v.index()),
            EntityRef::Face(v) => (16002, v.index()),
            EntityRef::Loop(v) => (16003, v.index()),
            EntityRef::Edge(v) => (16016, v.index()),
            EntityRef::Vertex(v) => (16021, v.index()),
            EntityRef::Region(v) => (16012, v.index()),
            EntityRef::Faceuse(v) => (16022, v.index()),
            EntityRef::Loopuse(v) => (16004, v.index()),
            EntityRef::Edgeuse(v) => (16005, v.index()),
            EntityRef::Vertexuse(v) => (16006, v.index()),
        };
        crate::geom::object::ObjectRef {
            key: crate::geom::attribute::ObjectKey((kind as u64) << 32 | u64::from(index)),
            type_code: kind,
        }
    }

    fn edge_curve_key(e: crate::topology::EdgeId, kind: i64) -> crate::geom::object::ObjectRef {
        crate::geom::object::ObjectRef {
            key: crate::geom::attribute::ObjectKey((1 << 48) | u64::from(e.index())),
            type_code: kind,
        }
    }

    impl ClassGeometry<T> for EditedBox {
        fn curve(&self, o: T) -> Option<&Curve> {
            (o == T::Curve).then_some(&self.curve)
        }
        fn surface(&self, _: T) -> Option<&Surface> {
            None
        }
        fn volume(&self, _: T) -> Option<&crate::surface::volume::Volume> {
            None
        }
        fn point(&self, _: T) -> Option<Point3> {
            None
        }
        fn topology_entity(&self, o: T) -> Option<(&crate::topology::Brep, EntityRef)> {
            match o {
                T::Entity(e) => Some((&self.brep, e)),
                T::Curve => None,
            }
        }
        fn topology_handle(&self, e: EntityRef) -> Option<T> {
            Some(T::Entity(e))
        }
    }

    impl crate::intersect::curve_class::p5::ClassGeometryMut<T> for EditedBox {
        fn curve_mut(&mut self, o: T) -> Option<&mut Curve> {
            (o == T::Curve).then_some(&mut self.curve)
        }
        fn topology_entity_mut(&mut self, o: T) -> Option<(&mut crate::topology::Brep, EntityRef)> {
            match o {
                T::Entity(e) => Some((&mut self.brep, e)),
                T::Curve => None,
            }
        }
    }

    impl MergeIntervalBrep<T> for EditedBox {
        fn merge_context(
            &mut self,
            o: T,
        ) -> Option<crate::intersect::curve_class::p6::MergeContext<'_, T>> {
            let T::Entity(target) = o else {
                return None;
            };
            Some(crate::intersect::curve_class::p6::MergeContext {
                brep: &mut self.brep,
                target,
                handle: Box::new(T::Entity),
                notifications: topo_edge::NotifyEnv {
                    records: &mut self.records,
                    attributes: &mut self.attributes,
                    context: None,
                    key_of: &entity_key,
                },
                curve_ref: &edge_curve_key,
            })
        }
    }

    /// A curve along the unit box's top edge from (0, 0, 1) to (1, 0, 1), classified in `n`
    /// intervals that all run along that edge, their inner ends on it; then those ends
    /// merged in turn, each splitting the edge. Returns the polls the merges made, having
    /// checked that every interval ended up on the piece of the edge between its own ends.
    fn polls_of_splitting_an_edge_under(n: usize) -> u64 {
        let mut k = Kernel::default();
        let mut brep = crate::primitive::api_primitives::create_box(
            &mut k,
            Point3::new(0.0, 0.0, 0.0),
            1.0,
            1.0,
            1.0,
        )
        .expect("box");
        brep.set_editing_enabled(true);
        let at = |p: Point3| {
            crate::topology::brep::p1::vertices(&brep, None)
                .expect("vertices")
                .into_iter()
                .find(|&v| topo_vertex::point(&brep, v).expect("point").distance(p) < 1e-12)
                .expect("a vertex there")
        };
        let (from, to) = (
            at(Point3::new(0.0, 0.0, 1.0)),
            at(Point3::new(1.0, 0.0, 1.0)),
        );
        let ends_of = |b: &crate::topology::Brep, e| {
            [
                topo_edge::start_vertex(b, e).expect("vertex"),
                topo_edge::end_vertex(b, e).expect("vertex"),
            ]
        };
        let edge = crate::topology::brep::p1::edges(&brep, None)
            .expect("edges")
            .into_iter()
            .find(|&e| {
                let ends = ends_of(&brep, e);
                ends.contains(&Some(from)) && ends.contains(&Some(to))
            })
            .expect("the top edge along x");
        let faces_of = |v| topo_vertex::faces(&brep, v).expect("faces");
        let far = at(Point3::new(0.0, 1.0, 1.0));
        let face = faces_of(from)
            .into_iter()
            .find(|f| faces_of(to).contains(f) && faces_of(far).contains(f))
            .expect("the top face");
        // the classification's curve runs the way the edge does, over [0, 1]
        let span = topo_edge::interval(&brep, edge).expect("interval");
        let on_edge = |s: f64| span.evaluate(s);
        let [origin, end] = [0.0, 1.0].map(|s| {
            topo_edge::curve(&brep, edge)
                .expect("curve")
                .expect("a curve")
                .evaluate_point(&k, on_edge(s))
                .expect("point")
        });
        let (first, last) = if origin.distance(Point3::new(0.0, 0.0, 1.0)) < 1e-12 {
            (from, to)
        } else {
            (to, from)
        };
        let mut geo = EditedBox {
            curve: Curve::from(Line::from_points(origin, end, 3)),
            brep,
            records: crate::topology::topology::NotifyRecords::default(),
            attributes: crate::geom::attribute::AttributeStore::default(),
        };
        let mut cc = CurveClassification::<T>::new(&k);
        cc.set_curve(Some(T::Curve), false);
        cc.set_face(Some(T::Entity(EntityRef::Face(face))));
        cc.set_size(&k, n).expect("size");
        let whole = T::Entity(EntityRef::Edge(edge));
        let bound = |j: usize| j as f64 / n as f64;
        for i in 0..n {
            let ivl = cc.at_mut(i).expect("interval");
            ivl.interval = Extent1d::from_min_max(bound(i), bound(i + 1));
            ivl.mid.set_class_object(PointClassType::Edge, Some(whole));
            if i == 0 {
                let v = T::Entity(EntityRef::Vertex(first));
                ivl.start.set_class_object(PointClassType::Vertex, Some(v));
            } else {
                ivl.start
                    .set_class_object(PointClassType::Edge, Some(whole));
                ivl.start.set_t_param(on_edge(bound(i)), false);
            }
            if i + 1 == n {
                let v = T::Entity(EntityRef::Vertex(last));
                ivl.end.set_class_object(PointClassType::Vertex, Some(v));
            } else {
                ivl.end.set_class_object(PointClassType::Edge, Some(whole));
                ivl.end.set_t_param(on_edge(bound(i + 1)), false);
            }
        }

        let counted = crate::kernel::CancelToken::after_polls(u64::MAX);
        k.cancel = Some(counted.clone());
        let mut pieces = Vec::new();
        for index in 1..n {
            cc.merge_point_class_mut(&mut k, &mut geo, index, Some(&mut pieces), None)
                .expect("merge");
        }
        k.cancel = None;

        // every interval runs along the piece between its own two ends
        assert_eq!(pieces.len(), n, "the edge in {n} pieces");
        for i in 0..n {
            let ivl = cc.at(i).expect("interval");
            assert_eq!(ivl.mid.point_class(), PointClassType::Edge, "interval {i}");
            let Some(T::Entity(EntityRef::Edge(piece))) = ivl.mid.object() else {
                panic!("interval {i} is on {:?}", ivl.mid.object());
            };
            let mut xs: Vec<f64> = ends_of(&geo.brep, piece)
                .into_iter()
                .map(|v| topo_vertex::point(&geo.brep, v.expect("an end")).expect("point"))
                .map(|p| p.distance(origin))
                .collect();
            xs.sort_by(f64::total_cmp);
            assert!(
                (xs[0] - bound(i)).abs() < 1e-9 && (xs[1] - bound(i + 1)).abs() < 1e-9,
                "interval {i} of {n} is on the piece from {} to {}",
                xs[0],
                xs[1]
            );
        }
        counted.polls().expect("a counting token")
    }

    /// Merging the ends of a curve that runs along an edge in many intervals splits the edge
    /// once per end. An interval's own ends say which piece it runs along, so a split does
    /// not send every interval's midpoint through a closest-point solve against both
    /// pieces (#29150: 191 intervals along a wall's top edge). The work grows with the
    /// intervals, not with their square: four times the intervals poll about four times as
    /// often, where it was eleven times (56 polls for 8 intervals, 620 for 32).
    #[test]
    fn splitting_an_edge_under_many_intervals_drops_none_of_them_again() {
        let (few, many) = (
            polls_of_splitting_an_edge_under(8),
            polls_of_splitting_an_edge_under(32),
        );
        assert!(
            many <= 6 * few.max(1),
            "{few} polls for 8 intervals, {many} for 32"
        );
    }

    /// #32351: a curve runs once round a cylinder's rim, a closed edge, in two intervals that
    /// meet a third of the way round. Their other ends are at the rim's own vertex, which is
    /// on the rim at both ends of its parameter range, and each is classified with the
    /// parameter of the other interval's side. The split at the meeting point leaves two
    /// pieces with the same two vertices; each interval is on the piece its middle is on,
    /// not on the piece its end's parameter names.
    #[test]
    fn splitting_a_closed_edge_puts_each_interval_on_the_piece_it_runs_along() {
        let mut k = Kernel::default();
        let mut brep = crate::primitive::api_primitives::create_cylinder(
            &mut k,
            Point3::new(0.0, 0.0, 0.0),
            12.2,
            32.0,
        )
        .expect("cylinder");
        brep.set_editing_enabled(true);
        let rim = crate::topology::brep::p1::edges(&brep, None)
            .expect("edges")
            .into_iter()
            .find(|&e| {
                let start = topo_edge::start_vertex(&brep, e).expect("vertex");
                start.is_some() && start == topo_edge::end_vertex(&brep, e).expect("vertex")
            })
            .expect("a rim");
        let span = topo_edge::interval(&brep, rim).expect("interval");
        let curve = topo_edge::curve(&brep, rim)
            .expect("curve")
            .expect("a curve")
            .copy(&k)
            .expect("copy");
        let meet = span.evaluate(1.0 / 3.0);
        let mut geo = EditedBox {
            brep,
            curve,
            records: crate::topology::topology::NotifyRecords::default(),
            attributes: crate::geom::attribute::AttributeStore::default(),
        };
        let whole = T::Entity(EntityRef::Edge(rim));
        let mut cc = CurveClassification::<T>::new(&k);
        cc.set_curve(Some(T::Curve), false);
        cc.set_size(&k, 2).expect("size");
        let pieces = [(span.min(), meet), (meet, span.max())];
        for (i, (from, to)) in pieces.into_iter().enumerate() {
            let ivl = cc.at_mut(i).expect("interval");
            ivl.interval = Extent1d::from_min_max(from, to);
            let (start, end) = if i == 0 {
                (span.max(), meet)
            } else {
                (meet, span.min())
            };
            for pc in [&mut ivl.start, &mut ivl.mid, &mut ivl.end] {
                pc.set_class_object(PointClassType::Edge, Some(whole));
            }
            ivl.start.set_t_param(start, false);
            ivl.end.set_t_param(end, false);
        }

        cc.merge_point_class_mut(&mut k, &mut geo, 1, None, None)
            .expect("merge");

        for (i, (from, to)) in pieces.into_iter().enumerate() {
            let Some(T::Entity(EntityRef::Edge(piece))) = cc.at(i).expect("interval").mid.object()
            else {
                panic!("interval {i} is on no edge");
            };
            let on = topo_edge::interval(&geo.brep, piece).expect("interval");
            assert!(
                (on.min() - from).abs() < 1e-9 && (on.max() - to).abs() < 1e-9,
                "interval {i}, {from} to {to}, is on the piece from {} to {}",
                on.min(),
                on.max()
            );
        }
    }

    /// The curve `(x1 - len (1 - t), curv (len (1 - t))^2 / 2, 1)` over `[0, 1]`: a parabola
    /// tangent to the box's top edge along x at its end `(x1, 0, 1)`.
    fn parabola_onto_top_edge(x1: f64, len: f64, curv: f64) -> Curve {
        use crate::nurbs::b_spline_curve::BSplineCurve;
        use crate::nurbs::crv_basic::Curve as NurbCurve;
        use crate::nurbs::math::{CPoint, NOW};
        let pw = vec![
            CPoint::new(x1 - len, 0.5 * curv * len * len, 1.0, NOW),
            CPoint::new(x1 - 0.5 * len, 0.0, 1.0, NOW),
            CPoint::new(x1, 0.0, 1.0, NOW),
        ];
        let knots = vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
        Curve::from(BSplineCurve::from_nurb(
            NurbCurve::new(pw, 2, knots).expect("curve"),
            3,
            false,
        ))
    }

    /// A point solution of the classification's curve at `t` against `edge`, as the
    /// intersector gives it: the curve's parameter, the edge's parameter of its drop, and
    /// the distance between the two.
    fn touch_at(
        k: &Kernel,
        geo: &BoxGeo,
        edge: H,
        t: f64,
    ) -> crate::geom::solution_array::Solution<H> {
        let curve = geo
            .curve(H(geo.entities.len(), ClassObjectKind::Curve))
            .expect("curve");
        let crv = edge_curve(geo, edge).expect("edge").expect("curve");
        let p = curve.evaluate_point(k, t).expect("point");
        let (d, s) = drop_onto_edge(k, geo, (edge, crv), p, 1e-5)
            .expect("drop")
            .expect("dropped");
        let mut sol = crate::geom::solution_array::Solution::new();
        sol.solution_type = crate::geom::solution_array::SolutionType::SingleValue;
        *sol.start.param_mut(0).expect("param") = t;
        *sol.start.param_mut(1).expect("param") = s;
        sol.start.solution_value = d;
        sol
    }

    /// #26813: a curve arrives at an edge tangent to it and ends on it; the intersector's
    /// point is 2.6e-4 before the end, 8.5e-9 off the edge. The touch reaches the curve's
    /// end (the curve is within the band, 1e-5, for 8.9e-3 either side of it), so the
    /// solution is the end's: one point on the edge, not two with a piece between them.
    #[test]
    fn a_tangent_touch_that_reaches_the_curve_s_end_is_placed_at_that_end() {
        let (len, curv) = (0.2, 0.25);
        let (k, geo, mut cc, edge) = along_top_edge_by(parabola_onto_top_edge(0.5, len, curv));
        cc.set_interval(&Extent1d::from_min_max(0.0, 1.0))
            .expect("interval");
        let t = 1.0 - 2.6e-4 / len;
        let mut sol = touch_at(&k, &geo, edge, t);
        assert!((sol.start.solution_value - 8.45e-9).abs() < 1e-12);
        snap_tangent_touch_to_end(&k, &geo, &cc, &mut sol, edge, 1e-5).expect("snap");
        assert_eq!(sol.start.param(0).expect("param"), 1.0);
        let on_edge = edge_curve(&geo, edge)
            .expect("edge")
            .expect("curve")
            .evaluate_point(&k, sol.start.param(1).expect("param"))
            .expect("point");
        assert!(
            on_edge.distance(Point3::new(0.5, 0.0, 1.0)) < 1e-12,
            "{on_edge:?}"
        );
        assert!(sol.start.solution_value < 1e-12);
    }

    /// The same curve touched within the tolerance of its end is that end already, and one
    /// touched 0.05 before it (3.1e-4 off the edge there, outside the band) does not reach
    /// it: neither moves.
    #[test]
    fn a_tangent_touch_at_the_end_or_out_of_its_reach_stays_where_it_is() {
        let (len, curv) = (0.2, 0.25);
        let (k, geo, mut cc, edge) = along_top_edge_by(parabola_onto_top_edge(0.5, len, curv));
        cc.set_interval(&Extent1d::from_min_max(0.0, 1.0))
            .expect("interval");
        for before_end in [5e-6, 0.05] {
            let t = 1.0 - before_end / len;
            let mut sol = touch_at(&k, &geo, edge, t);
            let was = sol;
            snap_tangent_touch_to_end(&k, &geo, &cc, &mut sol, edge, 1e-5).expect("snap");
            assert_eq!(sol.start.param(0).expect("param"), t, "{before_end}");
            assert_eq!(
                sol.start.param(1).expect("param"),
                was.start.param(1).expect("param")
            );
            assert_eq!(sol.start.solution_value, was.start.solution_value);
        }
    }

    /// A line that crosses the edge at 1e-6 rad, 2.6e-4 before its end (2.6e-10 past the
    /// edge there): the piece to the end and the one before the crossing are within the
    /// band, and the line is out of it a twentieth of its length away, but the crossing is
    /// on the edge and the end is not. It stays.
    #[test]
    fn a_crossing_at_a_small_angle_near_the_curve_s_end_stays_where_it_is() {
        let (cross, slope) = (0.5, 1e-6);
        let at = |x: f64| Point3::new(x, slope * (cross - x), 1.0);
        let curve = Curve::from(Line::from_points(
            at(cross - 199.99974),
            at(cross + 2.6e-4),
            3,
        ));
        let (k, geo, mut cc, edge) = along_top_edge_by(curve);
        cc.set_interval(&Extent1d::from_min_max(0.0, 1.0))
            .expect("interval");
        let t = 199.99974 / 200.0;
        let mut sol = touch_at(&k, &geo, edge, t);
        assert!(sol.start.solution_value < 1e-12);
        snap_tangent_touch_to_end(&k, &geo, &cc, &mut sol, edge, 1e-5).expect("snap");
        assert_eq!(sol.start.param(0).expect("param"), t);
    }

    /// The same touch on a curve that ends at the edge's vertex (1, 0, 1): that end is the
    /// vertex's, and the solution stays.
    #[test]
    fn a_tangent_touch_before_an_end_at_the_edge_s_vertex_stays_where_it_is() {
        let len = 0.2;
        let (k, geo, mut cc, edge) = along_top_edge_by(parabola_onto_top_edge(1.0, len, 0.25));
        cc.set_interval(&Extent1d::from_min_max(0.0, 1.0))
            .expect("interval");
        let t = 1.0 - 2.6e-4 / len;
        let mut sol = touch_at(&k, &geo, edge, t);
        snap_tangent_touch_to_end(&k, &geo, &cc, &mut sol, edge, 1e-5).expect("snap");
        assert_eq!(sol.start.param(0).expect("param"), t);
    }

    /// The same touch on a curve that ends 5e-4 before the edge's vertex (1, 0, 1): the end
    /// takes the solution while the vertex is exact, and not once the vertex's tolerance
    /// (1e-3) reaches the end, which is then the vertex's.
    #[test]
    fn a_tangent_touch_before_an_end_inside_a_tolerant_vertex_stays_where_it_is() {
        let len = 0.2;
        for (vertex_tol, moved) in [(0.0, true), (1e-3, false)] {
            let (k, mut geo, mut cc, edge) =
                along_top_edge_by(parabola_onto_top_edge(1.0 - 5e-4, len, 0.25));
            let corner = geo.vertex_at(Point3::new(1.0, 0.0, 1.0));
            topo_vertex::set_tolerance(&mut geo.brep, corner, vertex_tol, true, true)
                .expect("tolerance");
            cc.set_interval(&Extent1d::from_min_max(0.0, 1.0))
                .expect("interval");
            let t = 1.0 - 2.6e-4 / len;
            let mut sol = touch_at(&k, &geo, edge, t);
            snap_tangent_touch_to_end(&k, &geo, &cc, &mut sol, edge, 1e-5).expect("snap");
            let at = sol.start.param(0).expect("param");
            assert_eq!(
                at,
                if moved { 1.0 } else { t },
                "vertex tolerance {vertex_tol}"
            );
        }
    }

    /// The same touch on a curve of nearly the edge's curvature (0.01: still 5e-10 off the
    /// edge a twentieth of the curve before the touch) is a stretch of near coincidence, not
    /// a touch: it stays.
    #[test]
    fn a_touch_in_a_long_stretch_of_near_coincidence_stays_where_it_is() {
        let len = 0.2;
        let (k, geo, mut cc, edge) = along_top_edge_by(parabola_onto_top_edge(0.5, len, 0.01));
        cc.set_interval(&Extent1d::from_min_max(0.0, 1.0))
            .expect("interval");
        let t = 1.0 - 2.6e-4 / len;
        let mut sol = touch_at(&k, &geo, edge, t);
        snap_tangent_touch_to_end(&k, &geo, &cc, &mut sol, edge, 1e-5).expect("snap");
        assert_eq!(sol.start.param(0).expect("param"), t);
    }

    /// A curve that comes onto the edge tangentially at x = 0.4 and then runs along it to
    /// its end at x = 0.5: a point of the run 0.09 before the end has the curve within the
    /// band all the way to the end, but 0.09 before that point the curve is 8e-4 off the
    /// edge. That is a run along the edge, which starts where the curve comes into the
    /// band, not a touch: the point stays.
    #[test]
    fn a_point_of_a_run_along_an_edge_is_not_a_touch_that_reaches_its_end() {
        use crate::nurbs::b_spline_curve::BSplineCurve;
        use crate::nurbs::crv_basic::Curve as NurbCurve;
        use crate::nurbs::math::{CPoint, NOW};
        // two quadratic spans, x linear in t: y = 0.125 (0.4 - x)^2 up to x = 0.4, then 0
        let pw = vec![
            CPoint::new(0.3, 1.25e-3, 1.0, NOW),
            CPoint::new(0.35, 0.0, 1.0, NOW),
            CPoint::new(0.45, 0.0, 1.0, NOW),
            CPoint::new(0.5, 0.0, 1.0, NOW),
        ];
        let knots = vec![0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0];
        let curve = Curve::from(BSplineCurve::from_nurb(
            NurbCurve::new(pw, 2, knots).expect("curve"),
            3,
            false,
        ));
        let (k, geo, mut cc, edge) = along_top_edge_by(curve);
        cc.set_interval(&Extent1d::from_min_max(0.0, 1.0))
            .expect("interval");
        let off_edge = |t: f64| {
            geo.curve(H(geo.entities.len(), ClassObjectKind::Curve))
                .expect("curve")
                .evaluate_point(&k, t)
                .expect("point")
                .y
        };
        assert!((off_edge(0.1) - 8e-4).abs() < 1e-12);
        assert!(off_edge(0.55).abs() < 1e-15);
        let mut sol = touch_at(&k, &geo, edge, 0.55);
        snap_tangent_touch_to_end(&k, &geo, &cc, &mut sol, edge, 1e-5).expect("snap");
        assert_eq!(sol.start.param(0).expect("param"), 0.55);
    }

    #[test]
    fn an_unclassified_end_along_an_edge_is_on_that_edge() {
        // 1e-11 off the edge, halfway along it: the interval runs along the edge
        let (k, geo, mut cc, edge) = along_top_edge(Point3::new(0.5, 1e-11, 1.0));
        cc.classify_edge_interval(&k, &geo, 0).expect("classify");
        let ivl = cc.at(0).expect("interval");
        assert_eq!(ivl.mid.point_class(), PointClassType::Edge);
        assert_eq!(ivl.mid.object(), Some(edge));
        assert_eq!(ivl.start.point_class(), PointClassType::Edge);
        assert_eq!(ivl.start.object(), Some(edge));
        assert_eq!(ivl.end.point_class(), PointClassType::Vertex);
        // the start keeps its parameter on the edge: the edge's point there is the start's
        // projection onto it
        assert!(ivl.start.are_parameters_set());
        let on_edge = edge_curve(&geo, edge)
            .expect("edge")
            .expect("curve")
            .evaluate_point(&k, ivl.start.t_param())
            .expect("point");
        let off = on_edge.distance(Point3::new(0.5, 0.0, 1.0));
        assert!(off < 1e-12, "{on_edge:?}");
    }

    #[test]
    fn an_unclassified_end_of_a_curve_that_bows_out_of_the_band_is_left_alone() {
        use crate::nurbs::b_spline_curve::BSplineCurve;
        use crate::nurbs::crv_basic::Curve as NurbCurve;
        use crate::nurbs::math::{CPoint, NOW};
        // y(t) = 1e-6 (1 - t) + 1.25e-3 t (1 - t) (1 - 2 t) from x = 0.5 to the vertex at
        // x = 1: the start is 1e-6 off the edge and the middle 5e-7, both inside the band
        // (1e-5), but at t = 0.25 the curve is 1.179375e-4 off it
        let (k3, y3) = (1.25e-3 / 3.0, 1e-6 / 3.0);
        let pw = vec![
            CPoint::new(0.5, 3.0 * y3, 1.0, NOW),
            CPoint::new(2.0 / 3.0, 2.0 * y3 + k3, 1.0, NOW),
            CPoint::new(5.0 / 6.0, y3 - k3, 1.0, NOW),
            CPoint::new(1.0, 0.0, 1.0, NOW),
        ];
        let knots = vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
        let bezier =
            BSplineCurve::from_nurb(NurbCurve::new(pw, 3, knots).expect("curve"), 3, false);
        let (k, geo, mut cc, edge) = along_top_edge_by(Curve::from(bezier));
        let curve = geo
            .curve(H(geo.entities.len(), ClassObjectKind::Curve))
            .expect("curve");
        let off_edge = |t: f64| curve.evaluate_point(&k, t).expect("point").y.abs();
        assert!((off_edge(0.5) - 5e-7).abs() < 1e-12);
        assert!((off_edge(0.25) - 1.179375e-4).abs() < 1e-12);
        cc.classify_edge_interval(&k, &geo, 0).expect("classify");
        let ivl = cc.at(0).expect("interval");
        assert_eq!(ivl.mid.point_class(), PointClassType::Unknown);
        assert_eq!(ivl.start.point_class(), PointClassType::Unknown);
        assert_ne!(ivl.mid.object(), Some(edge));
    }

    #[test]
    fn a_short_piece_that_crosses_the_edge_into_its_end_is_left_alone() {
        // the line arrives at the corner at 2.9 degrees to the edge (the angle tolerance is
        // 0.5) and starts 5e-6 off it, 1e-4 from the corner: inside the band (1e-5) all
        // along and clear of the vertex, but it crosses the edge, it does not run along it
        // (a cut passing a hair off a sheet metal flange's corner, where classifying such an
        // end onto the edge left an edge whose curve ends 1e-5 from its vertex)
        let (k, geo, mut cc, _) = along_top_edge(Point3::new(1.0 - 1e-4, 5e-6, 1.0));
        cc.classify_edge_interval(&k, &geo, 0).expect("classify");
        let ivl = cc.at(0).expect("interval");
        assert_eq!(ivl.mid.point_class(), PointClassType::Unknown);
        assert_eq!(ivl.start.point_class(), PointClassType::Unknown);
    }

    #[test]
    fn an_edge_without_a_curve_is_skipped_not_an_error() {
        // the start 1e-11 off the edge runs along it (as in
        // `an_unclassified_end_along_an_edge_is_on_that_edge`), but the caller's edge has no
        // curve: it proves nothing, the other edge at the corner does not take the interval,
        // and nothing fails for want of the curve
        let (k, mut geo, mut cc, edge) = along_top_edge(Point3::new(0.5, 1e-11, 1.0));
        let Some(&EntityRef::Edge(e)) = geo.entities.get(edge.0) else {
            panic!("not an edge handle");
        };
        geo.brep.edge_mut(e).expect("edge").curve = None;
        let raise = cc.classify_edge_interval(&k, &geo, 0).expect("classify");
        assert!(raise.is_none());
        let ivl = cc.at(0).expect("interval");
        assert_eq!(ivl.mid.point_class(), PointClassType::Unknown);
        assert_eq!(ivl.start.point_class(), PointClassType::Unknown);
        assert_eq!(ivl.end.point_class(), PointClassType::Vertex);
    }

    #[test]
    fn an_unclassified_end_off_the_edge_or_at_its_vertex_is_left_alone() {
        // 1e-4 off the edge (the band is 1e-5), and 1e-5 from the edge's far vertex
        for from in [Point3::new(0.5, 1e-4, 1.0), Point3::new(1e-5, 0.0, 1.0)] {
            let (k, geo, mut cc, _) = along_top_edge(from);
            cc.classify_edge_interval(&k, &geo, 0).expect("classify");
            let ivl = cc.at(0).expect("interval");
            assert_eq!(ivl.mid.point_class(), PointClassType::Unknown, "{from:?}");
            assert_eq!(ivl.start.point_class(), PointClassType::Unknown, "{from:?}");
        }
    }

    #[test]
    fn a_short_tangent_stub_at_a_vertex_is_classified_on_the_edge() {
        use crate::nurbs::b_spline_curve::BSplineCurve;
        use crate::nurbs::crv_basic::Curve as NurbCurve;
        use crate::nurbs::math::{CPoint, NOW};
        // SolidCraft #45200: a 5e-6 tangent curved stub leaving vertex (1, 0, 1) along the
        // top edge (band 1e-5), 1e-11 off it at its free unclassified start. Because it is
        // shorter than the band, range-collapse drops its curve/edge range, and the stub
        // would fall through to face classification as a dangling interior slit if left
        // unclassified.
        let len = 5e-6;
        let pw = vec![
            CPoint::new(1.0 - len, 1e-11, 1.0, NOW),
            CPoint::new(1.0 - 2.0 * len / 3.0, 1e-11, 1.0, NOW),
            CPoint::new(1.0 - len / 3.0, 0.0, 1.0, NOW),
            CPoint::new(1.0, 0.0, 1.0, NOW),
        ];
        let knots = vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
        let bezier =
            BSplineCurve::from_nurb(NurbCurve::new(pw, 3, knots).expect("curve"), 3, false);
        let (k, geo, mut cc, edge) = along_top_edge_by(Curve::from(bezier));
        cc.classify_edge_interval(&k, &geo, 0).expect("classify");
        let ivl = cc.at(0).expect("interval");
        assert_eq!(ivl.mid.point_class(), PointClassType::Edge);
        assert_eq!(ivl.mid.object(), Some(edge));
        assert_eq!(ivl.start.point_class(), PointClassType::Edge);
        assert_eq!(ivl.start.object(), Some(edge));
        assert_eq!(ivl.end.point_class(), PointClassType::Vertex);
        assert_eq!(k.work_counters.curved_edge_runs(), 1);
        let on_edge = edge_curve(&geo, edge)
            .expect("edge")
            .expect("curve")
            .evaluate_point(&k, ivl.start.t_param())
            .expect("point");
        assert!(
            on_edge.distance(Point3::new(1.0 - len, 0.0, 1.0)) < 1e-12,
            "{on_edge:?}"
        );
    }

    #[test]
    fn a_short_stub_not_tangent_or_past_the_vertex_is_left_alone() {
        // 5e-6 long (< band 1e-5) from vertex (1, 0, 1): leaving at 45 degrees is not
        // tangent, and extending past (1, 0, 1) to x = 1 + 5e-6 clamps onto the vertex
        // rather than projecting inside the edge.
        for from in [
            Point3::new(1.0 - 5e-6, 5e-6, 1.0),
            Point3::new(1.0 + 5e-6, 0.0, 1.0),
        ] {
            let (k, geo, mut cc, _) = along_top_edge(from);
            cc.classify_edge_interval(&k, &geo, 0).expect("classify");
            let ivl = cc.at(0).expect("interval");
            assert_eq!(ivl.mid.point_class(), PointClassType::Unknown, "{from:?}");
            assert_eq!(ivl.start.point_class(), PointClassType::Unknown, "{from:?}");
            assert_eq!(k.work_counters.curved_edge_runs(), 0, "{from:?}");
        }
    }

    #[test]
    fn a_short_tangent_piece_of_a_longer_curve_is_left_alone() {
        use crate::nurbs::b_spline_curve::BSplineCurve;
        use crate::nurbs::crv_basic::Curve as NurbCurve;
        use crate::nurbs::math::{CPoint, NOW};
        // Same 5e-6 tangent piece leaving vertex (1, 0, 1), but split into two intervals so
        // it is an end piece of a longer curve (`size() > 1`) rather than the whole curve.
        // Putting that end piece on the edge would leave the continuing cut open.
        let len = 5e-6;
        let pw = vec![
            CPoint::new(1.0 - len, 1e-11, 1.0, NOW),
            CPoint::new(1.0 - 2.0 * len / 3.0, 1e-11, 1.0, NOW),
            CPoint::new(1.0 - len / 3.0, 0.0, 1.0, NOW),
            CPoint::new(1.0, 0.0, 1.0, NOW),
        ];
        let knots = vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
        let bezier =
            BSplineCurve::from_nurb(NurbCurve::new(pw, 3, knots).expect("curve"), 3, false);
        let (k, geo, mut cc, _) = along_top_edge_by(Curve::from(bezier));
        let end_pt = cc.at(0).expect("interval").end;
        cc.set_size(&k, 2).expect("size");
        cc.at_mut(0).expect("i0").interval = Extent1d::from_min_max(0.0, 0.5);
        let i1 = cc.at_mut(1).expect("i1");
        i1.interval = Extent1d::from_min_max(0.5, 1.0);
        i1.end = end_pt;
        assert_eq!(cc.size(), 2);
        cc.classify_edge_interval(&k, &geo, 1).expect("classify");
        let ivl = cc.at(1).expect("interval");
        assert_eq!(ivl.mid.point_class(), PointClassType::Unknown);
        assert_eq!(ivl.start.point_class(), PointClassType::Unknown);
        assert_eq!(k.work_counters.curved_edge_runs(), 0);
    }

    /// The cubic Bézier from (0.5, y0, 1) to the corner (1, 0, 1) whose control points lie at
    /// x = 0.5, 2/3, 5/6, 1 with heights `ys`, on [`along_top_edge_by`]'s face, its start
    /// classified onto the edge along x.
    fn bezier_with_start_on_the_edge(ys: [f64; 4]) -> (Kernel, BoxGeo, CurveClassification<H>, H) {
        bezier_from_the_edge([0.5, 2.0 / 3.0, 5.0 / 6.0, 1.0], ys)
    }

    /// [`bezier_with_start_on_the_edge`] with control points at `xs` (the last at 1).
    fn bezier_from_the_edge(
        xs: [f64; 4],
        ys: [f64; 4],
    ) -> (Kernel, BoxGeo, CurveClassification<H>, H) {
        use crate::nurbs::b_spline_curve::BSplineCurve;
        use crate::nurbs::crv_basic::Curve as NurbCurve;
        use crate::nurbs::math::{CPoint, NOW};
        let pw = xs
            .into_iter()
            .zip(ys)
            .map(|(x, y)| CPoint::new(x, y, 1.0, NOW))
            .collect();
        let knots = vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
        let bezier =
            BSplineCurve::from_nurb(NurbCurve::new(pw, 3, knots).expect("curve"), 3, false);
        let (k, geo, mut cc, edge) = along_top_edge_by(Curve::from(bezier));
        cc.at_mut(0)
            .expect("interval")
            .start
            .set_class_object(PointClassType::Edge, Some(edge));
        (k, geo, cc, edge)
    }

    #[test]
    fn a_curved_piece_along_the_edge_with_both_ends_on_it_is_on_that_edge() {
        // within 1e-11 of the edge all along (its control points are): the whole piece lies
        // in the band (1e-5), so the interval runs along the edge
        let (k, geo, mut cc, edge) = bezier_with_start_on_the_edge([0.0, 1e-11, 1e-11, 0.0]);
        let curve = geo
            .curve(H(geo.entities.len(), ClassObjectKind::Curve))
            .expect("curve");
        assert!(
            !matches!(curve.kind(), CurveKind::Line(_)),
            "a curved piece"
        );
        cc.classify_edge_interval(&k, &geo, 0).expect("classify");
        let ivl = cc.at(0).expect("interval");
        assert_eq!(ivl.mid.point_class(), PointClassType::Edge);
        assert_eq!(ivl.mid.object(), Some(edge));
        assert_eq!(ivl.start.point_class(), PointClassType::Edge);
        assert_eq!(ivl.start.object(), Some(edge));
        assert_eq!(ivl.end.point_class(), PointClassType::Vertex);
        // by the curved piece's certificate
        assert_eq!(k.work_counters.curved_edge_runs(), 1);
    }

    #[test]
    fn a_curved_piece_with_both_ends_on_the_edge_that_bows_out_of_the_band_is_left_alone() {
        // the curve of `an_unclassified_end_of_a_curve_that_bows_out_of_the_band_is_left_alone`
        // with its start classified onto the edge: both ends and the middle (5e-7 off) lie in
        // the band (1e-5), but at t = 0.25 the curve is 1.179375e-4 off the edge, so it does
        // not run along it. The fork's midpoint test took it as on the edge.
        let (k3, y3) = (1.25e-3 / 3.0, 1e-6 / 3.0);
        let (k, geo, mut cc, edge) =
            bezier_with_start_on_the_edge([3.0 * y3, 2.0 * y3 + k3, y3 - k3, 0.0]);
        let curve = geo
            .curve(H(geo.entities.len(), ClassObjectKind::Curve))
            .expect("curve");
        let off_edge = |t: f64| curve.evaluate_point(&k, t).expect("point").y.abs();
        assert!((off_edge(0.5) - 5e-7).abs() < 1e-12);
        assert!((off_edge(0.25) - 1.179375e-4).abs() < 1e-12);
        cc.classify_edge_interval(&k, &geo, 0).expect("classify");
        let ivl = cc.at(0).expect("interval");
        assert_eq!(ivl.mid.point_class(), PointClassType::Unknown);
        assert_ne!(ivl.mid.object(), Some(edge));
        assert_eq!(k.work_counters.curved_edge_runs(), 0);
    }

    /// A polyline (degree 1) along the top edge ending at `x_end`, by a knot at 0.25 up 4e-6
    /// at 45 degrees, down again and along the edge, over [0.25, 1] with its start on the
    /// edge: the whole piece lies in the band (1e-5) and meets its end along the edge, but
    /// at its start the piece's own direction (the span after the knot) crosses the edge,
    /// and only the span before it, outside the piece, runs along it.
    fn piece_leaving_a_knot_across_the_edge(
        x_end: f64,
    ) -> (Kernel, BoxGeo, CurveClassification<H>, H) {
        use crate::nurbs::b_spline_curve::BSplineCurve;
        use crate::nurbs::crv_basic::Curve as NurbCurve;
        use crate::nurbs::math::{CPoint, NOW};
        let pw = [
            (x_end - 2e-5, 0.0),
            (x_end - 1.5e-5, 0.0),
            (x_end - 1.1e-5, 4e-6),
            (x_end - 7e-6, 0.0),
            (x_end, 0.0),
        ]
        .into_iter()
        .map(|(x, y)| CPoint::new(x, y, 1.0, NOW))
        .collect();
        let knots = vec![0.0, 0.0, 0.25, 0.5, 0.75, 1.0, 1.0];
        let polyline =
            BSplineCurve::from_nurb(NurbCurve::new(pw, 1, knots).expect("curve"), 3, false);
        let (k, geo, mut cc, edge) = along_top_edge_by(Curve::from(polyline));
        let ivl = cc.at_mut(0).expect("interval");
        ivl.interval = Extent1d::from_min_max(0.25, 1.0);
        ivl.start.set_class_object(PointClassType::Edge, Some(edge));
        let curve = geo
            .curve(H(geo.entities.len(), ClassObjectKind::Curve))
            .expect("curve");
        // `from_left` picks the knot span `[U[i], U[i+1])` holding `t` (`Side::Left`), so
        // at a knot `true` reads the span starting there and `false` the span ending there
        let dir = |t: f64, from_left: bool| {
            let d = curve
                .evaluate(&k, t, 1, from_left, true)
                .expect("derivative")[1];
            d.y / d.x
        };
        assert!(
            (dir(0.25, true) - 1.0).abs() < 1e-6,
            "leaves the knot at 45 degrees"
        );
        assert!(
            dir(0.25, false).abs() < 1e-12,
            "the span before runs along the edge"
        );
        assert!(
            dir(1.0, false).abs() < 1e-12,
            "meets its end along the edge"
        );
        (k, geo, cc, edge)
    }

    #[test]
    fn a_piece_leaving_a_knot_across_the_edge_onto_its_vertex_is_on_the_edge() {
        // ending on the edge's corner vertex: both ends are classified, 1.5e-5 apart (more
        // than the band, 1e-5), and the whole piece is proved within 4e-6 of the edge, so the
        // curved piece's certificate accepts it, whatever its direction at the knot
        let (k, geo, mut cc, edge) = piece_leaving_a_knot_across_the_edge(1.0);
        cc.classify_edge_interval(&k, &geo, 0).expect("classify");
        let ivl = cc.at(0).expect("interval");
        assert_eq!(ivl.mid.point_class(), PointClassType::Edge);
        assert_eq!(ivl.mid.object(), Some(edge));
        assert_eq!(k.work_counters.curved_edge_runs(), 1);
    }

    #[test]
    fn an_unclassified_end_of_a_piece_leaving_a_knot_across_the_edge_is_left_alone() {
        // ending unclassified halfway along the edge: the unclassified end's check refuses
        let (k, geo, mut cc, edge) = piece_leaving_a_knot_across_the_edge(0.5);
        cc.at_mut(0)
            .expect("interval")
            .end
            .set_class_object(PointClassType::Unknown, None);
        cc.classify_edge_interval(&k, &geo, 0).expect("classify");
        let ivl = cc.at(0).expect("interval");
        assert_eq!(ivl.mid.point_class(), PointClassType::Unknown);
        assert_eq!(ivl.end.point_class(), PointClassType::Unknown);
        assert_ne!(ivl.mid.object(), Some(edge));
        assert_eq!(k.work_counters.curved_edge_runs(), 0);
    }

    /// The cubic Bézier from the edge to its corner over `x_len`, leaving and meeting the edge
    /// at 45 degrees and at most `x_len / 4` off it (its control points at heights 0,
    /// `x_len / 3`, `x_len / 3`, 0).
    fn lens_to_the_corner(x_len: f64) -> (Kernel, BoxGeo, CurveClassification<H>, H) {
        let (s1, s2) = (x_len / 3.0, 2.0 * x_len / 3.0);
        let (k, geo, cc, edge) =
            bezier_from_the_edge([1.0 - x_len, 1.0 - s2, 1.0 - s1, 1.0], [0.0, s1, s1, 0.0]);
        let curve = geo
            .curve(H(geo.entities.len(), ClassObjectKind::Curve))
            .expect("curve");
        let off_edge = |t: f64| curve.evaluate_point(&k, t).expect("point").y.abs();
        assert!((off_edge(0.5) - 0.25 * x_len).abs() < 1e-15);
        let slope = |t: f64| {
            let d = curve.evaluate(&k, t, 1, false, true).expect("derivative")[1];
            (d.y / d.x).abs()
        };
        assert!((slope(0.0) - 1.0).abs() < 1e-9 && (slope(1.0) - 1.0).abs() < 1e-9);
        (k, geo, cc, edge)
    }

    #[test]
    fn a_curved_piece_whose_ends_are_within_the_band_of_each_other_is_left_alone() {
        // 8e-6 long, from the edge to its corner, at most 2e-6 off it: its ends lie within
        // the band (1e-5) of each other, so they are one point at the tolerance and the piece
        // has no length along the edge to run (a sphere clipping a box corner by about the
        // tolerance, whose arc on a side face cuts across the corner: goldens `tess0033`)
        let (k, geo, mut cc, edge) = lens_to_the_corner(8e-6);
        cc.classify_edge_interval(&k, &geo, 0).expect("classify");
        let ivl = cc.at(0).expect("interval");
        assert_eq!(ivl.mid.point_class(), PointClassType::Unknown);
        assert_ne!(ivl.mid.object(), Some(edge));
        assert_eq!(k.work_counters.curved_edge_runs(), 0);
    }

    #[test]
    fn a_curved_piece_longer_than_the_band_and_within_it_is_on_the_edge() {
        // 1.5e-5 long, at most 3.75e-6 off the edge: its ends are farther apart than the
        // band (1e-5) and the whole piece is proved within it, so it runs along the edge
        // however steeply it leaves it (tangency is not asked of a classified end)
        let (k, geo, mut cc, edge) = lens_to_the_corner(1.5e-5);
        cc.classify_edge_interval(&k, &geo, 0).expect("classify");
        let ivl = cc.at(0).expect("interval");
        assert_eq!(ivl.mid.point_class(), PointClassType::Edge);
        assert_eq!(ivl.mid.object(), Some(edge));
        assert_eq!(k.work_counters.curved_edge_runs(), 1);
    }

    /// The cubic `y = h t^3` over the last 1e-2 of the edge, leaving it tangentially at its
    /// start and ending `h` off the edge's corner vertex, with that vertex's tolerance
    /// `corner_tol` (a round's arc running off a straight edge into its end vertex's ball).
    fn tangent_tail_to_the_corner(
        h: f64,
        corner_tol: f64,
    ) -> (Kernel, BoxGeo, CurveClassification<H>, H) {
        let len = 1e-2;
        let (k, mut geo, cc, edge) = bezier_from_the_edge(
            [1.0 - len, 1.0 - 2.0 * len / 3.0, 1.0 - len / 3.0, 1.0],
            [0.0, 0.0, 0.0, h],
        );
        let corner = geo.vertex_at(Point3::new(1.0, 0.0, 1.0));
        topo_vertex::set_tolerance(&mut geo.brep, corner, corner_tol, true, true)
            .expect("tolerance");
        (k, geo, cc, edge)
    }

    #[test]
    fn a_curved_piece_leaving_the_edge_tangentially_into_its_vertex_ball_raises_the_edge() {
        // 1.5e-5 off the edge at its end, past the band (1e-5) over the last 1.3e-3 of the
        // piece, inside the corner's ball (2e-5): the edge needs the piece's certified
        // distance, past the band and within that ball, and the interval waits for the raise
        let (k, geo, mut cc, edge) = tangent_tail_to_the_corner(1.5e-5, 2e-5);
        let raise = cc
            .classify_edge_interval(&k, &geo, 0)
            .expect("classify")
            .expect("a raise");
        let gap = raise.tolerance;
        assert_eq!((raise.index, raise.edge), (0, edge));
        assert!((1.5e-5..=2e-5).contains(&gap), "{gap}");
        assert_eq!(
            cc.at(0).expect("interval").mid.point_class(),
            PointClassType::Unknown
        );
        cc.set_edge_interval(&raise).expect("set");
        assert_eq!(cc.at(0).expect("interval").mid.object(), Some(edge));
    }

    #[test]
    fn a_curved_piece_leaving_the_edge_past_its_vertex_ball_is_left_alone() {
        // the same piece with the corner's ball no wider than the band: nothing at the edge's
        // end tolerates the 1.5e-5, so the edge is not raised and the interval is left alone
        let (k, geo, mut cc, _) = tangent_tail_to_the_corner(1.5e-5, 1e-5);
        let raise = cc.classify_edge_interval(&k, &geo, 0).expect("classify");
        assert_eq!(raise, None);
        assert_eq!(
            cc.at(0).expect("interval").mid.point_class(),
            PointClassType::Unknown
        );
    }

    #[test]
    fn a_curved_piece_bowing_off_the_edge_farther_than_its_vertex_ball_is_left_alone() {
        // ends 1.5e-5 off the corner, inside its ball (2e-5), but the piece bows about 4e-5
        // off the edge before it (y = 3c t^2 (1-t) + h t^3 at t = 3/4): its certified distance
        // is past that ball, so the edge is not raised and the interval is left alone
        let len = 1e-2;
        let (k, mut geo, mut cc, _) = bezier_from_the_edge(
            [1.0 - len, 1.0 - 2.0 * len / 3.0, 1.0 - len / 3.0, 1.0],
            [0.0, 0.0, 8e-5, 1.5e-5],
        );
        let corner = geo.vertex_at(Point3::new(1.0, 0.0, 1.0));
        topo_vertex::set_tolerance(&mut geo.brep, corner, 2e-5, true, true).expect("tolerance");
        let raise = cc.classify_edge_interval(&k, &geo, 0).expect("classify");
        assert_eq!(raise, None);
        assert_eq!(
            cc.at(0).expect("interval").mid.point_class(),
            PointClassType::Unknown
        );
    }

    /// At the seam of a ring, two parallel pieces can be just inside the band,
    /// but closer to its limit than the rounding allowance on their ends.
    #[test]
    fn a_seam_at_the_rounding_limit_does_not_exhaust_the_subdivision_budget() {
        use crate::curve::crv_on_surf::CrvOnSurf;
        use crate::nurbs::b_spline_curve::BSplineCurve;
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::nurbs::crv_basic::Curve as NurbCurve;
        use crate::nurbs::math::{CPoint, NOW};

        let k = Kernel::default();
        let p = Point3::new;
        let patch = BSplineSurface::create_bilinear_surface(
            p(0.0, 0.0, 48.0276),
            p(1.0, 0.0, 48.0276),
            p(0.0, 1.0, 48.0276),
            p(1.0, 1.0, 48.0276),
        )
        .expect("patch");
        // Two copies of y = x(1-x), traversed in opposite directions.
        let arc = |x, z, dim| {
            let points = vec![
                CPoint::new(x, 0.0, z, NOW),
                CPoint::new(0.5, 0.5, z, NOW),
                CPoint::new(1.0 - x, 0.0, z, NOW),
            ];
            let spline = NurbCurve::new(points, 2, vec![0., 0., 0., 1., 1., 1.]).expect("arc");
            Curve::from(BSplineCurve::from_nurb(spline, dim, false))
        };
        let uv = arc(0.0, 0.0, 2);
        let seam = Curve::from(CrvOnSurf::new(&k, uv, patch.into(), None, 3).expect("seam"));
        let edge = arc(1.0, 48.02758, 3);
        // Each arc bows 1e-6 from its chord. The wider band admits both
        // bows, but even a zero bow cannot prove the narrow one.
        let ivl = Extent1d::from_min_max(0.499, 0.501);
        let tol = 2.0e-5;
        // A single enclosure may itself bisect the trim. Neither query
        // needs to enclose a child of this pair.
        let chord = piece_chord(&k, &Pieces::of(&seam), &ivl)
            .expect("chord")
            .expect("enclosed");
        piece_tube(&k, &seam, &ivl, &chord, tol)
            .expect("tube")
            .expect("enclosed");
        let one = k.work_counters.trim_bisection_pieces();
        let gap = |band| run_along_gap_bound_up_to(&k, &seam, &ivl, &edge, &ivl, band, band);
        assert_eq!(gap(tol).expect("seam check"), Some(f64::INFINITY));
        assert!(!curve_runs_along(&k, &seam, &ivl, &edge, &ivl, tol).expect("run"));
        let pieces = k.work_counters.trim_bisection_pieces() - one;
        assert!(
            one > 0 && pieces <= 2 * one,
            "{pieces} pieces, {one} per enclosure"
        );
        let bound = gap(2.0 * tol).expect("wider band").expect("bound");
        assert!(bound > tol && bound < 2.0 * tol);
        assert!(curve_runs_along(&k, &seam, &ivl, &edge, &ivl, 2.0 * tol).expect("run"));
    }

    /// A curve on the bilinear patch `(u, v, u v)` that starts and ends on the patch's side
    /// along x, a line, and that side. In between it bows off the side: its `v` over `u` in
    /// `[0, 1]` is a quintic Bézier that rises to `bow` at the middle, where the curve is
    /// `sqrt(1.25) bow` from the side.
    fn bow_off_a_line(k: &Kernel, bow: f64) -> (Curve, Curve) {
        use crate::curve::crv_on_surf::CrvOnSurf;
        use crate::nurbs::b_spline_curve::BSplineCurve;
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::nurbs::crv_basic::Curve as NurbCurve;
        use crate::nurbs::math::{CPoint, NOW};
        let patch = BSplineSurface::create_bilinear_surface(
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(1.0, 0.0, 0.0),
            Point3::new(0.0, 1.0, 0.0),
            Point3::new(1.0, 1.0, 1.0),
        )
        .expect("patch");
        let h = 1.6 * bow;
        let pw = [0.0, 0.0, h, h, 0.0, 0.0]
            .into_iter()
            .enumerate()
            .map(|(i, v)| CPoint::new(i as f64 / 5.0, v, 0.0, NOW))
            .collect();
        let knots = [[0.0; 6], [1.0; 6]].concat();
        let uv = BSplineCurve::from_nurb(NurbCurve::new(pw, 5, knots).expect("curve"), 2, false);
        let bowed = CrvOnSurf::new(k, uv.into(), patch.into(), None, 3).expect("curve");
        let side = Line::from_points(Point3::new(0.0, 0.0, 0.0), Point3::new(1.0, 0.0, 0.0), 3);
        (Curve::from(bowed), Curve::from(side))
    }

    /// A curve on a surface that leaves the band of a line between two ends on it is told to
    /// leave it at the first cut, at two points farther apart than the band. It was halved down
    /// to those two points, each half enclosed anew: a cylinder cut 1e-5 inside a 10 mm ball
    /// spent 25 s there.
    #[test]
    fn a_curve_shown_past_the_band_at_a_cut_is_not_halved_further() {
        let tol = 2.0e-5;
        let whole = Extent1d::from_min_max(0.0, 1.0);
        let full = {
            let k = Kernel::default();
            let (curve, side) = bow_off_a_line(&k, 3.0e-5);
            let gap = run_along_gap_bound(&k, &curve, &whole, &side, &whole, tol).expect("bound");
            assert!(gap.is_none_or(|g| g > 3.0e-5), "not shown closer: {gap:?}");
            k.work_counters.trim_bisection_pieces()
        };
        let k = Kernel::default();
        let (curve, side) = bow_off_a_line(&k, 3.0e-5);
        let gap =
            run_along_gap_bound_up_to(&k, &curve, &whole, &side, &whole, tol, tol).expect("bound");
        assert_eq!(gap, Some(f64::INFINITY));
        assert!(!curve_runs_along(&k, &curve, &whole, &side, &whole, tol).expect("run"));
        let pieces = k.work_counters.trim_bisection_pieces();
        assert!(20 * pieces < full, "{pieces} pieces, {full} before");
    }

    /// A bound within `past` is the same as without it, bit for bit, and a curve within the band
    /// still runs along the line.
    #[test]
    fn a_bound_within_the_distance_read_is_the_same() {
        let tol = 2.0e-5;
        let whole = Extent1d::from_min_max(0.0, 1.0);
        for (bow, runs) in [
            (1.0e-6, true),
            (1.0e-5, true),
            (1.5e-5, true),
            (3.0e-5, false),
        ] {
            let bound = |past: f64| {
                let k = Kernel::default();
                let (curve, side) = bow_off_a_line(&k, bow);
                run_along_gap_bound_up_to(&k, &curve, &whole, &side, &whole, tol, past)
                    .expect("bound")
            };
            let (read, whole_bound) = (bound(1.0e-4), bound(f64::INFINITY));
            assert_eq!(read, whole_bound, "bow {bow:e}");
            if runs {
                let within = |g: f64| 0.99 * bow <= g && g <= tol;
                assert!(read.is_some_and(within), "bow {bow:e}: {read:?}");
            }
            let k = Kernel::default();
            let (curve, side) = bow_off_a_line(&k, bow);
            assert_eq!(
                curve_runs_along(&k, &curve, &whole, &side, &whole, tol).expect("run"),
                runs,
                "bow {bow:e}"
            );
        }
    }

    /// The circles of #18065's half-torus seam test: a boss's top circle (its radius as the
    /// design's record round trip left it) overhanging the face's closed circular edge by the
    /// band `tol`, the edge's seam turned away from the overhang.
    fn boss_and_edge(k: &Kernel, cx: f64) -> (Curve, Curve) {
        use crate::curve::ellipse::{Ellipse, EllipseOptions};
        let circle = |c: Point3, x: Vec3, y: Vec3, r: f64| {
            let e = Ellipse::new_circle(
                k,
                c,
                x,
                y,
                Extent1d::from_raw(0.0, 360.0),
                r,
                &EllipseOptions::default(),
            )
            .expect("circle");
            Curve::from(e)
        };
        let boss = circle(
            Point3::new(cx, 0.0, 0.0),
            Vec3::new(0.8178681931579774, 0.5754056122601738, 0.0),
            Vec3::new(-0.5754056122601738, 0.8178681931579774, 0.0),
            0.07000000000000013,
        );
        let edge = circle(
            Point3::ZERO,
            Vec3::new(-1.0, 0.0, 0.0),
            Vec3::new(0.0, -1.0, 0.0),
            2.4,
        );
        (boss, edge)
    }

    /// The circle of radius `r` round (0, 0, `z`) in the plane square to z, starting at `from`
    /// degrees and running on round +z, or round -z where `down`. Its parameter is its NURB's, 0
    /// to 1 with a quarter turn every 0.25, not the angle.
    fn rim(k: &Kernel, r: f64, z: f64, from: f64, down: bool) -> Curve {
        use crate::curve::ellipse::{Ellipse, EllipseOptions};
        let (s, c) = (det::sin(from.to_radians()), det::cos(from.to_radians()));
        let way = if down { -1.0 } else { 1.0 };
        Curve::from(
            Ellipse::new_circle(
                k,
                Point3::new(0.0, 0.0, z),
                Vec3::new(c, s, 0.0),
                Vec3::new(-s * way, c * way, 0.0),
                Extent1d::from_raw(0.0, 360.0),
                r,
                &EllipseOptions::default(),
            )
            .expect("circle"),
        )
    }

    /// A closed curve lies on a closed edge whichever way each runs, from the edge's own vertex
    /// (to rounding too, 1e-9 degrees round it) or from elsewhere on it, and so do its halves and
    /// other pieces, also one over the edge's vertex; one 1e-3 wider or higher does not, nor does
    /// the whole on half the edge.
    #[test]
    fn a_closed_curve_is_on_a_closed_edge_whichever_way_each_runs() {
        let k = Kernel::default();
        let tol = 1e-5;
        let all = Extent1d::from_min_max(0.0, 1.0);
        let edge = rim(&k, 10.0, 0.0, 0.0, false);
        assert_eq!(edge.natural_interval(), all);
        let across = edge.evaluate_point(&k, 0.5).expect("point");
        assert!(across.distance(Point3::new(-10.0, 0.0, 0.0)) < 1e-12);
        let on = |curve: &Curve, piece: &Extent1d| {
            curve_within_edges(&k, (curve, piece), &[(&edge, &all, true)], tol).expect("proof")
        };
        for down in [false, true] {
            for from in [0.0, 1e-9, -1e-9, 90.0, 200.0] {
                let curve = rim(&k, 10.0, 0.0, from, down);
                assert!(on(&curve, &all), "from {from}, down {down}");
                for (a, b) in [(0.0, 0.5), (0.5, 1.0), (0.0, 0.3), (0.3, 0.8)] {
                    let piece = Extent1d::from_min_max(a, b);
                    assert!(on(&curve, &piece), "from {from}, down {down}, {a} to {b}");
                }
                for (r, z) in [(10.001, 0.0), (10.0, 1e-3)] {
                    let off = rim(&k, r, z, from, down);
                    assert!(!on(&off, &all), "from {from}, down {down}, {r} at {z}");
                }
                let half = Extent1d::from_min_max(0.0, 0.5);
                assert!(
                    !curve_within_edges(&k, (&curve, &all), &[(&edge, &half, false)], tol)
                        .expect("proof"),
                    "from {from}, down {down}, on half the edge"
                );
            }
        }
    }

    /// A piece of a closed edge shorter than the tolerance is on it, like a longer one: its ends are
    /// as near each other as a loop's, but it is no loop. A ten-millionth of a turn of radius 10 is
    /// 6.3e-6 long. Away from the edge's vertex, on both sides of it and from it, whichever way the
    /// two run, also 0.5 tol off the edge; not 2 tol off.
    #[test]
    fn a_piece_shorter_than_the_tolerance_is_on_a_closed_edge() {
        let k = Kernel::default();
        let (tol, short) = (1e-5, 1e-7);
        let all = Extent1d::from_min_max(0.0, 1.0);
        let edge = rim(&k, 10.0, 0.0, 0.0, false);
        for down in [false, true] {
            // where the edge's vertex is on a rim that starts a quarter turn round
            let vertex = if down { 0.25 } else { 0.75 };
            for (from, a) in [
                (0.0, 0.3),
                (90.0, 0.3),
                (90.0, vertex - 0.5 * short),
                (0.0, 0.0),
                (0.0, 1.0 - short),
            ] {
                for (up, want) in [(0.0, true), (0.5 * tol, true), (2.0 * tol, false)] {
                    let curve = rim(&k, 10.0, up, from, down);
                    let piece = Extent1d::from_min_max(a, a + short);
                    let edges = [(&edge, &all, true)];
                    let on = curve_within_edges(&k, (&curve, &piece), &edges, tol).expect("proof");
                    assert_eq!(on, want, "from {from}, down {down}, at {a}, {up} up");
                }
            }
        }
    }

    /// `curve`'s NURB as a B-spline of its own, its knots `scale` times as far apart and its
    /// points moved by `by`; with its interval.
    fn respelled(curve: &Curve, scale: f64, by: Vec3) -> (Curve, Extent1d) {
        use crate::nurbs::b_spline_curve::BSplineCurve;
        use crate::nurbs::crv_basic::Curve as NurbCurve;
        use crate::nurbs::math::{CPoint, NOW};
        let nurb = curve
            .b_spline_base()
            .expect("a B-spline")
            .nurb_ref()
            .expect("a NURB");
        let points = nurb.cpts().iter().map(|&p| {
            let w = if p.w == NOW { 1.0 } else { p.w };
            CPoint::new(p.x + w * by.x, p.y + w * by.y, p.z + w * by.z, p.w)
        });
        let knots = nurb.knots().iter().map(|u| u * scale).collect();
        let nurb = NurbCurve::new(points.collect(), nurb.degree(), knots).expect("a NURB");
        let out = Curve::from(BSplineCurve::from_nurb(nurb, 3, false));
        let interval = out.natural_interval();
        (out, interval)
    }

    /// Curves that bend far, on a copy of them with another parameter: a circle of radius 50 round
    /// (0, 0, 0) as a B-spline whose parameter is its length, and a cubic whose twelve control
    /// points zigzag 4 to either side, its parameter 7 times as fast, and one 150 spans long, more
    /// than halving alone could get to the knots of in 1024 pieces. An arc of radius r within
    /// `tol` of its chord is no longer than √(8 r tol), here 0.063, so the circle is some 5000 such
    /// pieces and its chords can't prove it; its control points do, whichever way the two run, and
    /// for a part of it. Moved by 2 tol they are not on their copies, and by tol / 2 they are.
    #[test]
    fn a_curve_that_bends_far_is_on_a_copy_of_it() {
        use crate::nurbs::b_spline_curve::BSplineCurve;
        use crate::nurbs::crv_basic::Curve as NurbCurve;
        use crate::nurbs::math::{CPoint, NOW};
        let k = Kernel::default();
        let tol = 1e-5;
        let on = |curve: (&Curve, &Extent1d), edge: (&Curve, &Extent1d), closed: bool| {
            curve_within_edges(&k, curve, &[(edge.0, edge.1, closed)], tol).expect("proof")
        };
        let unit = Extent1d::from_min_max(0.0, 1.0);
        let edge = rim(&k, 50.0, 0.0, 0.0, false);
        for down in [false, true] {
            let same = rim(&k, 50.0, 0.0, 0.0, down);
            for (up, want) in [(0.0, true), (0.5 * tol, true), (2.0 * tol, false)] {
                let by = Vec3::new(0.0, 0.0, up);
                let (copy, all) = respelled(&same, 100.0 * core::f64::consts::PI, by);
                assert_eq!(
                    on((&copy, &all), (&edge, &unit), true),
                    want,
                    "down {down}, {up}"
                );
                let part = Extent1d::from_min_max(0.3 * all.max(), 0.6 * all.max());
                assert_eq!(
                    on((&copy, &part), (&edge, &unit), true),
                    want,
                    "down {down}, {up}"
                );
            }
        }
        for spans in [9, 150] {
            let points = (0..spans + 3).map(|i| {
                let side = if i % 2 == 0 { 4.0 } else { -4.0 };
                CPoint::new(4.0 * f64::from(i), side, 0.0, NOW)
            });
            let mut knots = vec![0.0; 3];
            knots.extend((0..=spans).map(f64::from));
            knots.extend([f64::from(spans); 3]);
            let nurb = NurbCurve::new(points.collect(), 3, knots).expect("a NURB");
            let wave = Curve::from(BSplineCurve::from_nurb(nurb, 3, false));
            let along = wave.natural_interval();
            for (up, want) in [(0.0, true), (0.5 * tol, true), (2.0 * tol, false)] {
                let (copy, all) = respelled(&wave, 7.0, Vec3::new(0.0, 0.0, up));
                let got = on((&copy, &all), (&wave, &along), false);
                assert_eq!(got, want, "{spans} spans, {up}");
            }
        }
    }

    /// Rims of one circle held as B-splines lie on each other wherever each starts, whichever way
    /// it runs, and so do parts of them: their knots fall at other places, so the pieces between
    /// two of them have the same control points with other weights. Moved by 2 tol they don't. The
    /// circle's length over its longest chord piece, 2 π 10 / √(8 · 10 · tol), is 2221 pieces, too
    /// many for the chords.
    #[test]
    fn rims_of_one_circle_lie_on_each_other_wherever_they_start() {
        let k = Kernel::default();
        let tol = 1e-5;
        let still = Vec3::new(0.0, 0.0, 0.0);
        let (edge, round) = respelled(&rim(&k, 10.0, 0.0, 0.0, false), 1.0, still);
        let on = |curve: &Curve, piece: &Extent1d| {
            curve_within_edges(&k, (curve, piece), &[(&edge, &round, true)], tol).expect("proof")
        };
        for down in [false, true] {
            for from in [1.0, 30.0, 45.0, 90.0, 200.0] {
                let rim = rim(&k, 10.0, 0.0, from, down);
                for (up, want) in [(0.0, true), (0.5 * tol, true), (2.0 * tol, false)] {
                    let (curve, all) = respelled(&rim, 3.0, Vec3::new(0.0, 0.0, up));
                    let said = format!("from {from}, down {down}, {up} up");
                    assert_eq!(on(&curve, &all), want, "{said}");
                    let part = Extent1d::from_min_max(0.9, 2.4);
                    assert_eq!(on(&curve, &part), want, "{said}, a part");
                }
            }
        }
    }

    /// The bound of two arcs by their control points holds where their weights differ: the
    /// quadratics over (-1, 0), (0, 1), (1, 0) with the middle weight 1 and 1.1 are `2 w / (2 + 2 w)`
    /// high in their middle, 0.5 and 1.1 / 2.1, so at least 0.0238 apart; the bound is 0.1 times
    /// their points' largest distance from the first, 2. The same arc is 0 from itself reversed, if
    /// one is read from its other end, and 2 if not; arcs of two degrees are not compared. Weights
    /// taken times 1, k, k² are the same arc with another parameter: 0 as well.
    #[test]
    fn two_arcs_are_no_farther_apart_than_their_control_points_say() {
        let arc = |w: f64| BezierArc {
            points: vec![
                (Point3::new(-1.0, 0.0, 0.0), 1.0),
                (Point3::new(0.0, 1.0, 0.0), w),
                (Point3::new(1.0, 0.0, 0.0), 1.0),
            ],
            slack: 0.0,
            weight_slack: 0.0,
        };
        let bound = arcs_apart_bound(&arc(1.0), &arc(1.1), false).expect("a bound");
        assert!((bound - 0.2).abs() < 1e-12, "{bound}");
        assert!(bound > 1.1 / 2.1 - 0.5);
        let mut back = arc(1.1);
        back.points.reverse();
        let same = arcs_apart_bound(&arc(1.1), &back, true).expect("a bound");
        assert!(same < 1e-12, "{same}");
        let apart = arcs_apart_bound(&arc(1.1), &back, false).expect("a bound");
        assert!((apart - 2.0).abs() < 1e-12, "{apart}");
        for k in [0.01, 3.0] {
            let (mut other, mut power) = (arc(1.1), 1.0);
            for (_, w) in &mut other.points {
                *w *= power;
                power *= k;
            }
            let same = arcs_apart_bound(&arc(1.1), &other, false).expect("a bound");
            assert!(same < 1e-12, "{k}: {same}");
            let apart = arcs_apart_bound(&arc(1.0), &other, false).expect("a bound");
            assert!((apart - 0.2).abs() < 1e-12, "{k}: {apart}");
        }
        let mut line = arc(1.0);
        line.points.pop();
        assert!(arcs_apart_bound(&arc(1.0), &line, false).is_none());
        let mut unsure = arc(1.0);
        unsure.weight_slack = 1.0;
        assert!(arcs_apart_bound(&unsure, &arc(1.0), false).is_none());
    }

    /// A line from 0 to 20 lies on edges that cover it together, in any order and running either
    /// way, one of them reaching past it; not where they leave a gap of 1e-3, stop short of its
    /// end, or cover its two ends only.
    #[test]
    fn a_curve_is_on_edges_together_only_where_they_cover_all_of_it() {
        let k = Kernel::default();
        let line = |a: f64, b: f64| {
            Curve::from(Line::from_points(
                Point3::new(0.0, 0.0, a),
                Point3::new(0.0, 0.0, b),
                3,
            ))
        };
        let unit = Extent1d::from_min_max(0.0, 1.0);
        let curve = line(0.0, 20.0);
        let on = |spans: &[(f64, f64)]| {
            let lines: Vec<Curve> = spans.iter().map(|&(a, b)| line(a, b)).collect();
            let edges: Vec<_> = lines.iter().map(|l| (l, &unit, false)).collect();
            curve_within_edges(&k, (&curve, &unit), &edges, 1e-5).expect("proof")
        };
        let covered: [&[(f64, f64)]; 5] = [
            &[(0.0, 20.0)],
            &[(-5.0, 25.0)],
            &[(0.0, 10.0), (10.0, 20.0)],
            &[(25.0, 10.0), (-5.0, 10.0)],
            &[(12.0, 20.0), (5.0, 0.0), (5.0, 12.0)],
        ];
        for spans in covered {
            assert!(on(spans), "{spans:?}");
        }
        let short: [&[(f64, f64)]; 5] = [
            &[],
            &[(0.0, 10.0)],
            &[(0.0, 10.0), (10.001, 20.0)],
            &[(0.0, 5.0), (15.0, 20.0)],
            &[(-5.0, 10.0), (10.0, 19.0)],
        ];
        for spans in short {
            assert!(!on(spans), "{spans:?}");
        }
    }

    /// The boss's arc about its apex (its point farthest from the edge's centre) and the edge's
    /// parameters at the drops of the arc's ends.
    fn apex_piece(k: &Kernel, boss: &Curve, edge: &Curve, tol: f64) -> (Extent1d, Extent1d) {
        let drop = |c: &Curve, p: Point3| {
            let d = c
                .drop_point(
                    k,
                    &c.natural_interval(),
                    p,
                    None,
                    tol,
                    None,
                    SolverOperation::Minimize,
                )
                .expect("drop");
            assert!(d.success);
            d.parameter
        };
        let apex = drop(boss, Point3::new(3.0, 0.0, 0.0));
        let piece = Extent1d::from_min_max(apex - 0.0016, apex + 0.0016);
        let (s0, s1) = (
            drop(edge, boss.evaluate_point(k, piece.min()).expect("start")),
            drop(edge, boss.evaluate_point(k, piece.max()).expect("end")),
        );
        (piece, Extent1d::from_min_max(s0.min(s1), s0.max(s1)))
    }

    /// #18065: the closed-form gap of the overhanging arc is `cx + ra - re`, above the band by
    /// the stored radius's rounding (`4.2e-16`) and within the coordinates' resolution
    /// `√3 ulp(2.4) = 7.7e-16`; the chord enclosures' certified bound is no lower than it (it is
    /// a bound) and above the band, so only the closed form proves the run.
    #[test]
    fn an_arc_overhanging_a_circular_edge_by_the_band_runs_along_it_in_closed_form() {
        use crate::geom::expansion::{add, sign, sub, to_f64};
        let k = Kernel::default();
        let tol = 2.0e-5;
        let cx = 2.33002;
        let (boss, edge) = boss_and_edge(&k, cx);
        let excess = sub(&add(&add(&[cx], &[0.07000000000000013]), &[-2.4]), &[tol]);
        let resolution = coordinate_resolution(next_up(2.4)).expect("resolution");
        assert_eq!(sign(&excess), 1, "the closed-form gap is above the band");
        assert!(
            to_f64(&excess) < 0.6 * resolution,
            "{:e} within {resolution:e}",
            to_f64(&excess)
        );
        assert!((resolution - 7.69e-16).abs() < 1e-18, "{resolution:e}");
        let (piece, edge_piece) = apex_piece(&k, &boss, &edge, tol);
        let certified = run_along_gap_bound(&k, &boss, &piece, &edge, &edge_piece, tol)
            .expect("bound")
            .expect("certified");
        assert!(
            certified >= tol + to_f64(&excess),
            "the certificate {certified:e} bounds the closed-form gap"
        );
        assert!(certified > tol, "the chords alone refuse: {certified:e}");
        assert!(curve_runs_along(&k, &boss, &piece, &edge, &edge_piece, tol).expect("run"));
    }

    /// The strict form has no allowance: it refuses that arc, whose gap is above the band by less
    /// than the coordinates' resolution, and proves it with a band just above the gap.
    #[test]
    fn an_arc_past_the_band_by_a_rounding_does_not_run_along_strictly() {
        let k = Kernel::default();
        let tol = 2.0e-5;
        let (boss, edge) = boss_and_edge(&k, 2.33002);
        let (piece, edge_piece) = apex_piece(&k, &boss, &edge, tol);
        let strictly = |tol: f64| {
            curve_runs_along_strictly(&k, &boss, &piece, &edge, &edge_piece, tol).expect("run")
        };
        assert!(!strictly(tol));
        assert!(strictly(tol + 1.0e-14));
    }

    /// #18065: the closed form refuses a real defect near the accepted case: the boss's centre
    /// a few units further out puts its gap past the band by more than the resolution.
    #[test]
    fn an_arc_overhanging_a_circular_edge_past_the_resolution_does_not_run_along_it() {
        let k = Kernel::default();
        let tol = 2.0e-5;
        // `+ 1e-15` puts the gap about `1.4e-15` past the band, just past the resolution
        for cx in [
            2.33002 + 1.0e-15,
            2.33002 + 2.0e-15,
            2.33002 + 1.0e-12,
            2.33002 + 1.0e-7,
        ] {
            let (boss, edge) = boss_and_edge(&k, cx);
            let (piece, edge_piece) = apex_piece(&k, &boss, &edge, tol);
            assert!(
                !curve_runs_along(&k, &boss, &piece, &edge, &edge_piece, tol).expect("run"),
                "centre {cx}"
            );
        }
    }

    /// #18065: what is proved is the stored NURB, not the analytic circle: a boss whose circle
    /// lies well within the band but whose NURB is a larger circle's, bulging `1e-9` past the
    /// band, does not run along the edge.
    #[test]
    fn an_arc_whose_nurb_bulges_past_the_band_does_not_run_along_it() {
        use crate::curve::ellipse::{Ellipse, EllipseOptions};
        let k = Kernel::default();
        let tol = 2.0e-5;
        let (cx, ra) = (2.33002 - 1.0e-9, 0.07000000000000013);
        let (x, y) = (
            Vec3::new(0.8178681931579774, 0.5754056122601738, 0.0),
            Vec3::new(-0.5754056122601738, 0.8178681931579774, 0.0),
        );
        let circle = |r: f64, nurb: Option<&crate::nurbs::b_spline_curve::BSplineCurve>| {
            Curve::from(
                Ellipse::new_circle(
                    &k,
                    Point3::new(cx, 0.0, 0.0),
                    x,
                    y,
                    Extent1d::from_raw(0.0, 360.0),
                    r,
                    &EllipseOptions {
                        nurb,
                        ..EllipseOptions::default()
                    },
                )
                .expect("circle"),
            )
        };
        let larger = circle(ra + 2.0e-9, None);
        let boss = circle(ra, larger.b_spline_base());
        let (_, edge) = boss_and_edge(&k, cx);
        let (piece, edge_piece) = apex_piece(&k, &boss, &edge, tol);
        let apex = boss
            .evaluate_point(&k, 0.5 * (piece.min() + piece.max()))
            .expect("apex");
        assert!(
            apex.length() > 2.4 + tol + 5.0e-10,
            "the NURB bulges: {apex:?}"
        );
        let (_, outward) = radial_deviation(
            &boss,
            (Point3::new(cx, 0.0, 0.0), ra),
            (Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0)),
            [piece.min(), piece.max()],
        )
        .expect("a circle's NURB is bounded");
        assert!(outward >= 1.9e-9, "the bulge is counted: {outward:e}");
        assert!(!circle_arcs_within(
            &k,
            &boss,
            &piece,
            &edge,
            [edge_piece.min(), edge_piece.max()],
            tol
        ));
        assert!(!curve_runs_along(&k, &boss, &piece, &edge, &edge_piece, tol).expect("run"));
    }

    /// #18065: a NURB lifted out of its circle's plane is refused: a circle of radius
    /// `sqrt(r² - h²)` at height `h` is at distance `r` from the centre everywhere, so only its
    /// plane tells it apart from the edge it stands `h` away from.
    #[test]
    fn an_arc_whose_nurb_leaves_its_circles_plane_does_not_run_along_it() {
        use crate::curve::ellipse::{Ellipse, EllipseOptions};
        let k = Kernel::default();
        let tol = 2.0e-5;
        let (r, h) = (2.4_f64, 0.01_f64);
        let (x, y) = (Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0));
        let circle =
            |c: Point3, r: f64, nurb: Option<&crate::nurbs::b_spline_curve::BSplineCurve>| {
                Curve::from(
                    Ellipse::new_circle(
                        &k,
                        c,
                        x,
                        y,
                        Extent1d::from_raw(0.0, 360.0),
                        r,
                        &EllipseOptions {
                            nurb,
                            ..EllipseOptions::default()
                        },
                    )
                    .expect("circle"),
                )
            };
        let lifted = circle(Point3::new(0.0, 0.0, h), (r * r - h * h).sqrt(), None);
        let boss = circle(Point3::ZERO, r, lifted.b_spline_base());
        let edge = circle(Point3::ZERO, r, None);
        let piece = Extent1d::from_min_max(0.001, 0.003);
        let mid = boss.evaluate_point(&k, 0.002).expect("mid");
        assert!((mid.z - h).abs() < 1e-12, "the NURB is lifted: {mid:?}");
        assert!(radial_deviation(&boss, (Point3::ZERO, r), (x, y), [0.001, 0.003]).is_none());
        assert!(!circle_arcs_within(
            &k,
            &boss,
            &piece,
            &edge,
            [0.001, 0.003],
            tol
        ));
        assert!(!curve_runs_along(&k, &boss, &piece, &edge, &piece, tol).expect("run"));
    }

    /// #20543: a NURB's equal weights scaled by `2^513` (the same curve) square past the
    /// doubles' range; `W²` overflowing made the radial bound `0` for a NURB bulging `1e-6`
    /// off its circle. It is refused instead.
    #[test]
    fn a_nurb_whose_weights_square_past_the_doubles_is_not_bounded() {
        use crate::curve::ellipse::{Ellipse, EllipseOptions};
        let k = Kernel::default();
        let r = 0.05;
        let (x, y) = (Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0));
        let circle = |r: f64, nurb: Option<&crate::nurbs::b_spline_curve::BSplineCurve>| {
            Curve::from(
                Ellipse::new_circle(
                    &k,
                    Point3::ZERO,
                    x,
                    y,
                    Extent1d::from_raw(0.0, 360.0),
                    r,
                    &EllipseOptions {
                        nurb,
                        ..EllipseOptions::default()
                    },
                )
                .expect("circle"),
            )
        };
        let larger = circle(r + 1.0e-6, None);
        let mut scaled = larger.b_spline_base().expect("a NURB").clone_exact();
        let scale = det::powi(2.0_f64, 513);
        for p in scaled.get_or_create_gw_nurb().expect("nurb").cpts_mut() {
            assert!(
                p.w != crate::nurbs::math::NOW,
                "a circle's NURB is rational"
            );
            p.x *= scale;
            p.y *= scale;
            if p.z != crate::nurbs::math::NOZ {
                p.z *= scale;
            }
            p.w *= scale;
        }
        let range = [0.001, 0.003];
        let unscaled = circle(r, larger.b_spline_base());
        let (_, outward) = radial_deviation(&unscaled, (Point3::ZERO, r), (x, y), range)
            .expect("the unscaled NURB is bounded");
        assert!(outward >= 0.9e-6, "the bulge is counted: {outward:e}");
        let boss = circle(r, Some(&scaled));
        let mid = boss.evaluate_point(&k, 0.002).expect("mid");
        assert!(mid.length() > r + 0.9e-6, "the same curve: {mid:?}");
        match radial_deviation(&boss, (Point3::ZERO, r), (x, y), range) {
            None => {}
            Some((_, outward)) => assert!(outward >= 0.9e-6, "the bulge is lost: {outward:e}"),
        }
    }

    /// #20543: a classification that may not set tolerances (the seam checks) gets no raise
    /// for a piece that would raise its edge: the interval is left for the face classification.
    #[test]
    fn a_classification_that_may_not_set_tolerances_gets_no_raise() {
        let (k, geo, mut cc, _) = tangent_tail_to_the_corner(1.5e-5, 2e-5);
        cc.set_ok_to_set_tolerance(false);
        let raise = cc.classify_edge_interval(&k, &geo, 0).expect("classify");
        assert_eq!(raise, None);
        assert_eq!(
            cc.at(0).expect("interval").mid.point_class(),
            PointClassType::Unknown
        );
    }

    /// #20543: the angle and cosine the circle certificate uses come from basic operations,
    /// within their stated bounds: exact angles, and the platform's values as a cross-check
    /// (within the two bounds together, as the platform's are within a few ulps).
    #[test]
    fn the_enclosed_angle_and_cosine_bound_their_values() {
        use core::f64::consts::{FRAC_PI_2, FRAC_PI_4, PI};
        for (y, x, exact) in [
            (1.0, 1.0, FRAC_PI_4),
            (1.0, 0.0, FRAC_PI_2),
            (0.0, -1.0, PI),
            (-0.0, -1.0, -PI),
            (-3.0, 0.0, -FRAC_PI_2),
            (0.0, 2.0, 0.0),
        ] {
            let a = atan2_enclosed(y, x).expect("an angle");
            assert!((a - exact).abs() <= ATAN2_ERR, "atan2({y}, {x}) = {a}");
        }
        assert_eq!(atan2_enclosed(0.0, 0.0), None);
        assert_eq!(atan2_enclosed(f64::NAN, 1.0), None);
        let mut state = 0x9e37_79b9_7f4a_7c15_u64;
        for _ in 0..10_000 {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            let t = (state >> 11) as f64 / (1_u64 << 53) as f64;
            let (y, x) = (det::sin(t * 7.0) * (1.0 + t), det::cos(t * 7.0) * (2.0 - t));
            let a = atan2_enclosed(y, x).expect("an angle");
            assert!(
                (a - det::atan2(y, x)).abs() <= ATAN2_ERR + 8.0 * ROUNDOFF,
                "{y} {x}"
            );
            let g = t * FRAC_PI_2;
            let c = cos_lower(g).expect("a cosine");
            assert!(
                c <= det::cos(g) + 4.0 * ROUNDOFF,
                "{g}: {c} above {}",
                det::cos(g)
            );
            let pad = ROUNDOFF * (8.0 + 48.0 * g * g);
            assert!(c >= det::cos(g) - pad, "{g}: {c} far below {}", det::cos(g));
        }
        assert_eq!(cos_lower(0.0), Some(1.0 - 3.0 * ROUNDOFF));
        assert_eq!(cos_lower(FRAC_PI_2), None);
        assert_eq!(cos_lower(-1.0), None);
    }

    /// #22137: a circular arc tangent to a planar face's boundary edge, curving outside the face
    /// and clipped at a padded UV domain side within the intersection tolerance, stays
    /// unclassified rather than being promoted onto the edge.
    #[test]
    fn a_tangent_arc_clipped_at_a_padded_face_domain_is_left_alone() {
        use crate::curve::ellipse::{Ellipse, EllipseOptions};
        let mut k = Kernel::default();
        let mut brep = crate::primitive::api_primitives::create_box(
            &mut k,
            Point3::new(0.0, -60.0, -56.0),
            32.0,
            120.0,
            112.0,
        )
        .expect("box");
        let mut entities = Vec::new();
        for v in crate::topology::brep::p1::vertices(&brep, None).expect("vertices") {
            entities.push(EntityRef::Vertex(v));
        }
        for e in crate::topology::brep::p1::edges(&brep, None).expect("edges") {
            entities.push(EntityRef::Edge(e));
        }
        for f in crate::topology::brep::p1::faces(&brep, None).expect("faces") {
            entities.push(EntityRef::Face(f));
        }
        let find_v = |b: &crate::topology::Brep, p: Point3| {
            crate::topology::brep::p1::vertices(b, None)
                .expect("vertices")
                .into_iter()
                .find(|&v| topo_vertex::point(b, v).expect("pt").distance(p) < 1e-9)
                .expect("vertex")
        };
        let v_bot = find_v(&brep, Point3::new(0.0, -60.0, -56.0));
        let v_top = find_v(&brep, Point3::new(0.0, -60.0, 56.0));
        let v_far = find_v(&brep, Point3::new(32.0, -60.0, -56.0));
        let faces_of = |b: &crate::topology::Brep, v| topo_vertex::faces(b, v).expect("faces");
        let side_face = faces_of(&brep, v_bot)
            .into_iter()
            .find(|f| faces_of(&brep, v_top).contains(f) && faces_of(&brep, v_far).contains(f))
            .expect("y = -60 face");
        let edge_id = topo_vertex::edges(&brep, v_bot, Some(side_face))
            .expect("edges")
            .into_iter()
            .find(|&e| {
                [
                    topo_edge::start_vertex(&brep, e),
                    topo_edge::end_vertex(&brep, e),
                ]
                .into_iter()
                .any(|v| v.expect("vertex") == Some(v_top))
            })
            .expect("x = 0 edge");
        let pad = 3.3032e-5;
        let mut padded = brep.face(side_face).expect("face").uv_domain;
        padded.set_u_min(padded.min().x - pad).expect("u_min");
        padded.set_u_max(padded.max().x + pad).expect("u_max");
        padded.set_v_min(padded.min().y - pad).expect("v_min");
        padded.set_v_max(padded.max().y + pad).expect("v_max");
        brep.face_mut(side_face).expect("face").uv_domain = padded;
        topo_edge::set_tolerance(&mut brep, edge_id, 2e-5, true, true).expect("edge tol");

        let radius = 4.5_f64;
        let sweep_deg = det::acos((radius - pad) / radius).to_degrees();
        let arc = Curve::from(
            Ellipse::new_circle(
                &k,
                Point3::new(-radius, -60.0, 45.5),
                Vec3::new(1.0, 0.0, 0.0),
                Vec3::new(0.0, 0.0, 1.0),
                Extent1d::from_raw(0.0, sweep_deg),
                radius,
                &EllipseOptions::default(),
            )
            .expect("arc"),
        );
        let arc_ivl = arc.natural_interval();
        let geo = BoxGeo {
            brep,
            entities,
            curves: vec![arc],
        };
        let mut cc = CurveClassification::<H>::new(&k);
        cc.set_curve(Some(H(geo.entities.len(), ClassObjectKind::Curve)), false);
        cc.set_face(Some(geo.handle(EntityRef::Face(side_face))));
        cc.set_src_zone_tol_3d(4e-5);
        cc.set_size(&k, 1).expect("size");
        let edge_h = geo.handle(EntityRef::Edge(edge_id));
        let ivl = cc.at_mut(0).expect("interval");
        ivl.interval = arc_ivl;
        ivl.start
            .set_class_object(PointClassType::Edge, Some(edge_h));
        let raise = cc.classify_edge_interval(&k, &geo, 0).expect("classify");
        assert_eq!(raise, None);
        let ivl = cc.at(0).expect("interval");
        assert_eq!(ivl.mid.point_class(), PointClassType::Unknown);
        assert_eq!(ivl.end.point_class(), PointClassType::Unknown);
    }

    /// The two classifications of `cleanup_degenerate_interval_*`: a circle arc of radius 5e-4
    /// and sweep 3.6 degrees, split at its middle into two pieces whose ends are
    /// 2 * 5e-4 * sin(0.9 deg) = 1.5707e-5 apart, shorter than `xsect_tol_3d` (the sum of the
    /// zone tolerances) at both tolerances used. `a` lies on a face with an edge, a vertex and an
    /// edge at its boundaries; `b` lies on another face at four distinct UV points. Both
    /// classifications get `zone_tol` and the pair is cleaned (`b` first for `swap`).
    fn cleaned_partner_pair(
        zone_tol: f64,
        swap: bool,
    ) -> (CurveClassification<H>, CurveClassification<H>, Extent1d) {
        use crate::curve::ellipse::{Ellipse, EllipseOptions};
        use crate::math::Point2;
        let mut k = Kernel::default();
        let brep =
            crate::primitive::api_primitives::create_box(&mut k, Point3::ZERO, 1.0, 1.0, 1.0)
                .expect("box");
        let mut entities = Vec::new();
        for v in crate::topology::brep::p1::vertices(&brep, None).expect("vertices") {
            entities.push(EntityRef::Vertex(v));
        }
        for e in crate::topology::brep::p1::edges(&brep, None).expect("edges") {
            entities.push(EntityRef::Edge(e));
        }
        for f in crate::topology::brep::p1::faces(&brep, None).expect("faces") {
            entities.push(EntityRef::Face(f));
        }
        let v0 = crate::topology::brep::p1::vertices(&brep, None).expect("vertices")[0];
        let e0 = crate::topology::brep::p1::edges(&brep, None).expect("edges")[0];
        let f0 = crate::topology::brep::p1::faces(&brep, None).expect("faces")[0];
        let f1 = crate::topology::brep::p1::faces(&brep, None).expect("faces")[1];

        let arc = Curve::from(
            Ellipse::new_circle(
                &k,
                Point3::ZERO,
                Vec3::X,
                Vec3::Y,
                Extent1d::from_raw(0.0, 3.6),
                5.0e-4,
                &EllipseOptions::default(),
            )
            .expect("arc"),
        );
        let nat = arc.natural_interval();
        let mid = nat.mid();
        let geo = BoxGeo {
            brep,
            entities,
            curves: vec![arc],
        };
        let curve_h = H(geo.entities.len(), ClassObjectKind::Curve);
        let v_h = geo.handle(EntityRef::Vertex(v0));
        let e_h = geo.handle(EntityRef::Edge(e0));
        let f0_h = geo.handle(EntityRef::Face(f0));
        let f1_h = geo.handle(EntityRef::Face(f1));

        let mut a = CurveClassification::<H>::new(&k);
        a.set_curve(Some(curve_h), false);
        a.set_face(Some(f0_h));
        a.set_src_zone_tol_3d(zone_tol);
        a.set_size(&k, 2).expect("size");
        a.at_mut(0).expect("i0").interval = Extent1d::from_min_max(nat.min(), mid);
        a.at_mut(0)
            .expect("i0")
            .start
            .set_class_object(PointClassType::Edge, Some(e_h));
        a.at_mut(0)
            .expect("i0")
            .mid
            .set_class_object(PointClassType::Face, Some(f0_h));
        a.at_mut(0)
            .expect("i0")
            .end
            .set_class_object(PointClassType::Vertex, Some(v_h));
        a.at_mut(1).expect("i1").interval = Extent1d::from_min_max(mid, nat.max());
        a.at_mut(1)
            .expect("i1")
            .start
            .set_class_object(PointClassType::Vertex, Some(v_h));
        a.at_mut(1)
            .expect("i1")
            .mid
            .set_class_object(PointClassType::Face, Some(f0_h));
        a.at_mut(1)
            .expect("i1")
            .end
            .set_class_object(PointClassType::Edge, Some(e_h));

        let mut b = CurveClassification::<H>::new(&k);
        b.set_curve(Some(curve_h), false);
        b.set_face(Some(f1_h));
        b.set_src_zone_tol_3d(zone_tol);
        b.set_size(&k, 2).expect("size");
        b.at_mut(0).expect("i0").interval = Extent1d::from_min_max(nat.min(), mid);
        b.at_mut(0)
            .expect("i0")
            .start
            .set_class_object(PointClassType::Face, Some(f1_h));
        b.at_mut(0)
            .expect("i0")
            .start
            .set_uv_param(Point2::new(0.1, 0.2));
        b.at_mut(0)
            .expect("i0")
            .mid
            .set_class_object(PointClassType::Face, Some(f1_h));
        b.at_mut(0)
            .expect("i0")
            .end
            .set_class_object(PointClassType::Face, Some(f1_h));
        b.at_mut(0)
            .expect("i0")
            .end
            .set_uv_param(Point2::new(0.3, 0.4));
        b.at_mut(1).expect("i1").interval = Extent1d::from_min_max(mid, nat.max());
        b.at_mut(1)
            .expect("i1")
            .start
            .set_class_object(PointClassType::Face, Some(f1_h));
        b.at_mut(1)
            .expect("i1")
            .start
            .set_uv_param(Point2::new(0.3, 0.4));
        b.at_mut(1)
            .expect("i1")
            .mid
            .set_class_object(PointClassType::Face, Some(f1_h));
        b.at_mut(1)
            .expect("i1")
            .end
            .set_class_object(PointClassType::Face, Some(f1_h));
        b.at_mut(1)
            .expect("i1")
            .end
            .set_uv_param(Point2::new(0.5, 0.6));

        if swap {
            b.cleanup_and_validate(&k, &geo, &mut a).expect("cleanup");
        } else {
            a.cleanup_and_validate(&k, &geo, &mut b).expect("cleanup");
        }
        (a, b, nat)
    }

    /// tangency-labs/solidcore#3700: at zone tolerances of 1e-5 the two pieces of
    /// `cleaned_partner_pair` are degenerate (1.5707e-5, under the sum 2e-5) but their ends are
    /// two points (farther apart than every tolerance they carry, 1e-5), and their middles lie on
    /// a face in both classifications, so `cleanup_and_validate` keeps both pieces with their
    /// ends where they were ("One point or two", `docs/booleans.md`).
    #[test]
    fn cleanup_degenerate_interval_keeps_matched_partner_end() {
        use crate::math::Point2;
        // The rule's premise in closed form: the pieces' ends lie between the larger tolerance
        // (1e-5) and the sum of the tolerances (2e-5).
        let chord = 2.0 * 5.0e-4 * det::sin(0.9_f64.to_radians());
        assert!(chord > 1.0e-5 && chord < 2.0e-5, "chord {chord}");
        for swap in [false, true] {
            let (a, b, nat) = cleaned_partner_pair(1.0e-5, swap);
            let mid = nat.mid();
            assert_eq!(a.size(), 2);
            assert_eq!(b.size(), 2);
            for cc in [&a, &b] {
                assert_eq!(
                    cc.at(0).expect("i0").interval,
                    Extent1d::from_min_max(nat.min(), mid)
                );
                assert_eq!(
                    cc.at(1).expect("i1").interval,
                    Extent1d::from_min_max(mid, nat.max())
                );
            }
            let a0 = a.at(0).expect("i0");
            let a1 = a.at(1).expect("i1");
            assert_eq!(a0.start.point_class(), PointClassType::Edge);
            assert_eq!(a0.end.point_class(), PointClassType::Vertex);
            assert_eq!(a1.start.point_class(), PointClassType::Vertex);
            assert_eq!(a1.end.point_class(), PointClassType::Edge);
            let b0 = b.at(0).expect("i0");
            let b1 = b.at(1).expect("i1");
            assert_eq!(b0.start.uv_param(), Point2::new(0.1, 0.2));
            assert_eq!(b0.end.uv_param(), Point2::new(0.3, 0.4));
            assert_eq!(b1.start.uv_param(), Point2::new(0.3, 0.4));
            assert_eq!(b1.end.uv_param(), Point2::new(0.5, 0.6));
        }
    }

    /// #30044: when `cleanup_and_validate` collapses a degenerate interval and one side picks
    /// Start or End by strictly lower topology dimension while the partner ties in dimension
    /// (for instance both ends on the same face at two distinct UV points), the tied partner
    /// copies the same end so the surviving boundary stays a matched curve-parameter pair. At
    /// zone tolerances of 2e-5 the pieces' ends (1.5707e-5 apart) are one point, so the squeeze
    /// collapses the first piece (tangency-labs/solidcore#3700).
    #[test]
    fn cleanup_degenerate_interval_one_point_keeps_matched_partner_end() {
        use crate::math::Point2;
        for swap in [false, true] {
            let (a, b, _) = cleaned_partner_pair(2.0e-5, swap);
            assert_eq!(a.size(), 1);
            assert_eq!(b.size(), 1);
            assert_eq!(
                a.at(0).expect("i0").start.point_class(),
                PointClassType::Vertex
            );
            assert_eq!(b.at(0).expect("i0").start.uv_param(), Point2::new(0.3, 0.4));
        }
    }

    /// #43348: SMLib's imprint of a tube on a box gives the trimmed bottom rim as a rational
    /// quadratic NURB circle (here a 271.17 degree arc of radius 28 about (10, 0, 0)). It lies
    /// on the tube's full circle edge, and the closed-form circle check must prove it rather
    /// than giving up at the piece limit.
    #[test]
    fn a_rational_circle_bspline_piece_runs_along_its_circle() {
        use crate::curve::ellipse::{Ellipse, EllipseOptions};
        use crate::math::Point3;
        use crate::nurbs::b_spline_curve::BSplineCurve;
        use crate::nurbs::crv_basic::Curve as NurbCurve;
        use crate::nurbs::math::CPoint;

        let k = Kernel::default();
        let s = std::f64::consts::FRAC_1_SQRT_2;
        let pw = vec![
            CPoint::new(
                25.607268382781623,
                16.726597665151886,
                0.0,
                0.8535756127593874,
            ),
            CPoint::new(18.538934718086075, 23.848983364366, 0.0, 0.8517494058702144),
            CPoint::new(10.0, 28.0, 0.0, 1.0),
            CPoint::new(-12.727922061357857, 19.79898987322333, 0.0, s),
            CPoint::new(-18.0, 0.0, 0.0, 1.0),
            CPoint::new(-12.727922061357857, -19.79898987322333, 0.0, s),
            CPoint::new(10.0, -28.0, 0.0, 1.0),
            CPoint::new(
                18.538934718086075,
                -23.848983364366,
                0.0,
                0.8517494058702144,
            ),
            CPoint::new(
                25.607268382781626,
                -16.726597665151893,
                0.0,
                0.8535756127593875,
            ),
        ];
        let knots = vec![
            21.720253289585404,
            21.720253289585404,
            21.720253289585404,
            43.98229715025711,
            43.98229715025711,
            87.96459430051422,
            87.96459430051422,
            131.94689145077132,
            131.94689145077132,
            154.208935311443,
            154.208935311443,
            154.208935311443,
        ];
        let nurb = NurbCurve::new(pw, 2, knots).expect("nurb");
        let curve = Curve::from(BSplineCurve::from_nurb(nurb, 3, false));
        let circle_pw = vec![
            CPoint::new(38.0, 0.0, 0.0, 1.0),
            CPoint::new(38.0 * s, 28.0 * s, 0.0, s),
            CPoint::new(10.0, 28.0, 0.0, 1.0),
            CPoint::new(-18.0 * s, 28.0 * s, 0.0, s),
            CPoint::new(-18.0, 0.0, 0.0, 1.0),
            CPoint::new(-18.0 * s, -28.0 * s, 0.0, s),
            CPoint::new(10.0, -28.0, 0.0, 1.0),
            CPoint::new(38.0 * s, -28.0 * s, 0.0, s),
            CPoint::new(38.0, 0.0, 0.0, 1.0),
        ];
        let circle_knots = vec![
            0.0,
            0.0,
            0.0,
            43.98229715025711,
            43.98229715025711,
            87.96459430051422,
            87.96459430051422,
            131.94689145077132,
            131.94689145077132,
            175.92918860102841,
            175.92918860102841,
            175.92918860102841,
        ];
        let circle_nurb = NurbCurve::new(circle_pw, 2, circle_knots).expect("circle nurb");
        let circle_base = BSplineCurve::from_nurb(circle_nurb, 3, false);
        let circle = Curve::from(
            Ellipse::new_circle(
                &k,
                Point3::new(10.0, 0.0, 0.0),
                Vec3::new(1.0, 0.0, 0.0),
                Vec3::new(0.0, 1.0, 0.0),
                Extent1d::from_raw(0.0, 360.0),
                28.0,
                &EllipseOptions {
                    nurb: Some(&circle_base),
                    ..EllipseOptions::default()
                },
            )
            .expect("circle"),
        );
        assert!(Ellipse::is_nurb_curve_circle(&k, &curve, None)
            .expect("circles")
            .is_some());
        assert!(CoplanarCircles::prepare(&k, &curve, &circle, 2.0e-4).is_some());
        let iv = Extent1d::from_min_max(21.720253289585404, 154.208935311443);
        assert!(curve_runs_along(&k, &curve, &iv, &circle, &iv, 2.0e-4).expect("run"));
    }
}
