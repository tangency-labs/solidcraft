//! Curve classification against 3D edges and trimmed face boundaries.
//!
//! Upstream: `source/SMLib/src/SmCurveClass.cpp`, `source/SMLib/inc/SmCurveClass.h`.
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`CurveClassification::intersect_edges`] | `SmCurveClassification::IntersectEdges` |
//! | [`CurveClassification::intersect_edges_mut`] | `SmCurveClassification::IntersectEdges` over a mutable adapter |
//! | [`CurveClassification::intersect_ts_bound`] | `SmCurveClassification::IntersectTSBound` |
//! | [`CurveClassification::ts_bound_edgeuse_hits`], [`CurveClassification::insert_edgeuse_hits_mut`] | one edge use of `IntersectTSBound`, inserted over a mutable adapter |
//!
//! Deviations: topology is supplied as borrowed views resolved from arena ids, and
//! the caller supplies the face's trim cache (in its own handle space, mapped to the
//! caller's by [`BoundaryFace::cache_handle`]). The cached branch claims and locks a
//! context mark as upstream's `SmNewMarkAndLock` does ([`crate::geom::context::Context::claim_mark`]);
//! the vertex uses and edge uses it marks are a local ordered list of visited
//! handles. No input-driven recursion is added. Temporary surface-owner
//! clearing is represented by a private copy for a lifted 2D source. Concrete
//! curve-on-surface dispatch is preserved; [`CurveClassification::intersect_edges`]
//! inserts through a read-only adapter (its mutable edits defer) and
//! [`CurveClassification::intersect_edges_mut`] through a mutable one.
//! [`CurveClassification::intersect_ts_bound`] also inserts through a read-only
//! adapter; a caller that holds the face's B-rep mutably solves each edge use with
//! [`CurveClassification::ts_bound_edgeuse_hits`] and inserts with
//! [`CurveClassification::insert_edgeuse_hits_mut`]. Each target
//! edge's curve cache is built at that edge's live zone tolerance, as upstream's
//! `SmTol::GetApproxTol3d(&m_crCurve)` reads it from the curve's owning edge; the
//! classification curve's cache has no owner in reach through the caller's geometry and
//! still builds on the system tolerance. An edge's circle and the source circle that
//! overlap past touching by less than [`contact_tol_3d`] touch at one point (WR-787,
//! #15429), and so do a line and a circle, either one the edge's (#14599). A blend's rail
//! along an edge meets the vertices it passes or does not run along the edge
//! ([`super::refused_vertex_run`], #32350). Ignored native
//! evaluation and drop statuses preserve initialized outputs; unported errors propagate. The
//! native checked-drop guess aliases its output and is reset to zero before solving;
//! the Rust call explicitly uses that zero guess. A 3D trim-boundary source returns
//! `InvalidInput` instead of upstream's debug-only assertion.

use super::p1::{cull_or_refine_cci_in_3d, in_reach_region, src_zone_tol_3d_of, SourceReach};
use super::p5::{insert_solutions, insert_solutions_mut, ClassGeometryMut};
use super::CurveClassification;
use crate::curve::contact::NativeSupport;
use crate::curve::crv_on_surf::CrvOnSurf;
use crate::curve::curve::p5::make_curve_cache;
use crate::curve::curve::p6::DroppedPoint;
use crate::curve::curve::p8::CurveIntersectOptions;
use crate::curve::curve::{Curve, CurveKind};
use crate::curve::curve_cache::CurveCache;
use crate::error::{ignored, Result, SolidError};
use crate::geom::context::ALL_MARKS;
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::geom::geom_utility::p1::segment_point_distance;
use crate::geom::global_solver::SolverOperation;
use crate::geom::line_query::closest_params;
use crate::geom::object::ObjectRef;
use crate::geom::solution_array::{
    ObjectKind, Solution, SolutionArray, SolutionEnd, SolutionObject, SolutionType,
};
use crate::geom::tol::{
    coincidence_tol_3d, contact_tol_3d, within_coincidence_tol, xsect_tol3d,
    xsect_tol_3d_from_zones,
};
use crate::intersect::point_class::{
    ClassGeometry, ClassObject, PointClassType, PointClassification,
};
use crate::kernel::Kernel;
use crate::math::{max2, min2, Point2, Point3, Vec2, Vec3, BIG_DOUBLE, EFF_ZERO, EFF_ZERO_SQRT};
use crate::surface::surface::p1::{map_to_2d, map_to_2d_dir, map_to_2d_on_curve};
use crate::surface::surface::Surface;
use crate::surface::surface_cache::p1::FaceContainment;
use crate::surface::trim_srf_cache::TrimSrfCache;
use crate::surface::volume::Volume;
use crate::topology::{Brep, BrepId};
use crate::EntityRef;
use std::cell::OnceCell;

use super::p1::missing_defect;
use crate::error::intersect::IntersectFailure;
use crate::error::Failure;

const OP: &str = "intersect::curve_class::p9";

/// Why the source curve's cache, just built, has no tree.
const CURVE_CACHE_TREE: &str = "the source curve's cache, just built, has no tree or no top \
     node, though the build makes the tree with its top node";

/// An item of the face's surface cache with no handle or no record on the boundary given
/// (upstream's `NER`, `SM_ERR_NULL_POINTER`).
fn not_on_boundary() -> SolidError {
    SolidError::intersect(OP, IntersectFailure::CacheItemNotOnBoundary)
}

/// Read-only `SmEdge` data, resolved through its owning B-rep.
#[derive(Debug, Clone, Copy)]
pub struct BoundaryEdge<O> {
    /// Edge classification handle.
    pub edge: O,
    /// Handle of the edge's actual curve (preserves pointer identity).
    pub curve: O,
    /// Edge parameter interval.
    pub interval: Extent1d,
    /// Stored edge zone tolerance (`SmEdge::GetTolerance`).
    pub zone_tol_3d: f64,
    /// Maximum gap for this face's edgeuse; `None` means no such edgeuse.
    pub face_gap: Option<f64>,
    /// Not upstream: `Some` where the face lies on both sides of the edge (a seam,
    /// [`crate::topology::edge::face_on_both_sides`]). The edge bounds no material, so a
    /// curve meets it only where the curve's own reach does (docs/booleans.md, "Seams and
    /// poles"). The seam's ends that do bound material (a vertex with an edge that is no
    /// seam of the face; not a pole) are given, each with its point and its tolerance: a
    /// curve meets such a vertex within both tolerances.
    pub seam: Option<SeamEnds>,
}

/// Not upstream: the two ends of a seam edge that bound material, each with its point
/// and its tolerance; `None` for an end that is a pole or missing
/// ([`BoundaryEdge::seam`]).
pub type SeamEnds = [Option<(Point3, f64)>; 2];

/// A vertexuse and its vertex, with its computed UV point.
#[derive(Debug, Clone, Copy)]
pub struct BoundaryVertex<O> {
    /// Vertexuse identity, used to deduplicate cached node lists.
    pub vertexuse: O,
    /// Vertex classification handle.
    pub vertex: O,
    /// `ComputeUVPoint` (fallback) or the cached UV point.
    pub uv: Point2,
    /// Vertex position (`SmVertex::GetPoint`).
    pub point: Point3,
    /// Stored vertex zone tolerance (`SmVertex::GetTolerance`).
    pub zone_tol_3d: f64,
}

/// Read-only edgeuse data, with the real UV trim curve.
#[derive(Debug, Clone, Copy)]
pub struct BoundaryEdgeuse<O> {
    /// Edgeuse identity, used to deduplicate cached node lists.
    pub edgeuse: O,
    /// Edge and its 3D curve.
    pub edge: BoundaryEdge<O>,
    /// UV trim curve handle. A missing lazy trim defers to its owning unit.
    pub trim_curve: Option<O>,
}

/// One upward loopuse's children in native traversal order.
#[derive(Debug, Clone)]
pub struct BoundaryLoop<O> {
    /// `GetVertexuses`, in native order (may repeat across loops).
    pub vertices: Vec<BoundaryVertex<O>>,
    /// `GetEdgeuses`, in native order.
    pub edges: Vec<BoundaryEdgeuse<O>>,
}

/// Resolved upward faceuse traversal and the face's actual surface and trim cache.
/// These views borrow geometry; they do not replace the B-rep arenas.
pub struct BoundaryFace<'a, O, C = O> {
    /// Face surface.
    pub surface: &'a Surface,
    /// Upward loopuses, in native order.
    pub loops: &'a [BoundaryLoop<O>],
    /// The face surface's trimmed surface cache (`smsurf_GetSurfaceCache`), whose
    /// vertex use and edge use handles are `C`.
    pub cache: &'a TrimSrfCache<C>,
    /// The caller's handle of a vertex use or edge use the cache's leaf nodes name
    /// (`None`: not one of the face's).
    pub cache_handle: &'a dyn Fn(C) -> Option<O>,
}

/// What the cached branch of `IntersectTSBound` visits
/// ([`CurveClassification::ts_bound_cached_visits`]).
#[derive(Debug, Clone)]
pub struct CachedVisits<O> {
    /// No cache node meets the source curve's UV box: nothing to do, and no mark is
    /// claimed.
    pub no_nodes: bool,
    /// The vertex uses of the leaf nodes, each once, with the cache's UV points.
    pub vertices: Vec<BoundaryVertex<O>>,
    /// The edge uses of the leaf nodes, each once.
    pub edgeuses: Vec<BoundaryEdgeuse<O>>,
}

/// `IntersectEdges` flags. `has_big_gaps` is required upstream; this Rust options
/// struct defaults it to false. `uv_space_okay` has the native default true.
#[derive(Debug, Clone, Copy)]
pub struct IntersectEdgesOptions {
    /// Increase intersection tolerance for known edge/face gaps.
    pub has_big_gaps: bool,
    /// Permit UV-space intersection; false lifts a 2D source onto the surface.
    pub uv_space_okay: bool,
}
impl Default for IntersectEdgesOptions {
    fn default() -> Self {
        Self {
            has_big_gaps: false,
            uv_space_okay: true,
        }
    }
}

/// The source and target curves of a curve/curve intersection here, with their
/// natural intervals (upstream's objects are the curves, whose natural intervals
/// `IdenticalSolutions` reads).
#[derive(Clone, Copy, PartialEq)]
enum Side {
    Source(Extent1d),
    Target(Extent1d),
}
impl SolutionObject for Side {
    fn kind(&self) -> ObjectKind {
        ObjectKind::Curve
    }
    fn natural_interval(&self) -> Option<Extent1d> {
        match self {
            Self::Source(ivl) | Self::Target(ivl) => Some(*ivl),
        }
    }
}

fn curve<O: ClassObject>(g: &impl ClassGeometry<O>, handle: O) -> Result<&Curve> {
    g.curve(handle)
        .ok_or_else(|| SolidError::intersect(OP, IntersectFailure::CurveHandleUnresolved))
}
pub(super) fn lifted(k: &Kernel, uv: &Curve, surface: &Surface) -> Result<Curve> {
    Ok(Curve::from(CrvOnSurf::new(
        k,
        uv.clone_for_evaluation()?,
        surface.clone_for_evaluation()?,
        Some(surface.natural_uv_domain_with_nurb(k)?),
        0,
    )?))
}
fn checked_vertex_drop(
    k: &Kernel,
    lift: &Curve,
    interval: &Extent1d,
    point: Point3,
    tolerance: f64,
) -> Result<DroppedPoint> {
    // IntersectTSBound passes &dParam as the guess and dParam as the output.
    // SmCrvOnSurf::DropPoint initializes its output to 0 before reading that
    // aliased guess. Preserve the observed zero seed, not the earlier UV result.
    Ok(ignored(lift.drop_point(
        k,
        interval,
        point,
        None,
        tolerance,
        Some(0.0),
        SolverOperation::Intersect,
    ))?
    .unwrap_or_default())
}
fn named<O: Copy>(s: &Solution<Side>, source: O, target: O) -> Solution<O> {
    let mut out = Solution::new();
    out.solution_type = s.solution_type;
    out.num_variables = s.num_variables;
    out.num_objects = s.num_objects;
    out.start = s.start;
    out.end = s.end;
    out.nodes = s.nodes;
    for (to, from) in out.objects.iter_mut().zip(s.objects) {
        *to = from.map(|x| match x {
            Side::Source(_) => source,
            Side::Target(_) => target,
        });
    }
    out
}

/// A run's end gaps must reach this share of the tolerance for the run to be a touch: a
/// run whose curves stay closer than that is an overlap, whatever its gap profile.
const TOUCH_END_SHARE: f64 = 0.1;
/// A touch's closest approach is at most this share of the smaller end gap.
const TOUCH_DIP_SHARE: f64 = 0.25;
/// A touch's closest approach is at most this share of the tolerance: the curves meet.
const TOUCH_FLOOR_SHARE: f64 = 0.01;
/// How far (as a ratio) a touch's end gaps may be from the ones its tangents and
/// curvatures predict.
const TOUCH_FIT: f64 = 1.25;
/// The bound on the golden-section steps of [`golden_touch`].
const TOUCH_SECTION_STEPS: usize = 80;

/// The distance from the source point at `t` to `target` over `target_interval`, and the
/// target parameter of its foot, from a local drop near `guess`; `None` where the drop
/// reports no foot. A foot within `snap` of an end of the interval is snapped to it.
fn touch_gap(
    k: &Kernel,
    source: &Curve,
    target: &Curve,
    target_interval: &Extent1d,
    t: f64,
    guess: f64,
    snap: f64,
) -> Result<Option<(f64, f64)>> {
    let point = source.evaluate_point(k, t)?;
    let dropped = target.drop_point(
        k,
        target_interval,
        point,
        None,
        snap,
        Some(guess),
        SolverOperation::Minimize,
    )?;
    if !dropped.success || !dropped.parameter.is_finite() {
        return Ok(None);
    }
    let foot = target.evaluate_point(k, dropped.parameter)?;
    let gap = point.distance(foot);
    Ok(gap.is_finite().then_some((gap, dropped.parameter)))
}

/// Not upstream: the curve-curve solve reports two curves that run tangent to each other
/// and touch at one point (a chamfer's rail meeting a rim from below) as a range: the
/// stretch over which they are within `tolerance`. Classified as a stretch along the
/// edge, the range then shrinks to one of its ends, so the vertex that splits the edge
/// lands away from the touch, as far off the face as the end's gap. A range whose curves
/// are apart by a good share of the tolerance at both ends and come closest inside, by
/// far, and whose width is the window the curves' tangents and curvatures give a touch
/// ([`fits_a_touch`]), is such a touch: it becomes the single point of closest approach
/// (a golden-section search over exact drops onto the target), so the vertex is on the
/// source and within [`TOUCH_FLOOR_SHARE`] of the tolerance of the target. Curves that
/// run together along the range (an overlap), cross at an angle, even twice within the
/// range, or only come near each other keep it.
///
/// Whether the range is a touch is decided from the geometry alone: curves that have no
/// second derivative ([`has_curvature`]) are not tried, and every evaluation and drop is
/// at a parameter inside the solve's own range on the source, or inside
/// `target_interval` on the target, where the solve has evaluated both curves already.
/// A drop that reports no foot (at an end or halfway to one; inside the search it only
/// rules that point out), or a tangent that vanishes or is not finite, are outcomes of
/// the geometry (no touch can be shown there), not errors, and keep the range.
///
/// # Errors
///
/// Those of the curves' evaluations and drops, which this does not turn into a kept
/// range.
#[allow(clippy::too_many_arguments)]
fn collapse_tangent_touch<S>(
    k: &Kernel,
    source: &Curve,
    target: &Curve,
    target_interval: &Extent1d,
    tolerance: f64,
    s: &mut Solution<S>,
) -> Result<()> {
    if s.solution_type != SolutionType::RangeOfValues
        || tolerance.is_nan()
        || tolerance <= 0.0
        || !has_curvature(source)
        || !has_curvature(target)
    {
        return Ok(());
    }
    let (t0, t1) = (s.start.param(0)?, s.end.param(0)?);
    let (u0, u1) = (s.start.param(1)?, s.end.param(1)?);
    if !(t0.is_finite() && t1.is_finite() && u0.is_finite() && u1.is_finite()) || t0 == t1 {
        return Ok(());
    }
    let snap = tolerance;
    let (Some((g0, _)), Some((g1, _))) = (
        touch_gap(k, source, target, target_interval, t0, u0, snap)?,
        touch_gap(k, source, target, target_interval, t1, u1, snap)?,
    ) else {
        return Ok(());
    };
    let ends = min2(g0, g1);
    if ends < tolerance * TOUCH_END_SHARE {
        return Ok(());
    }
    let (start, guess) = if g0 <= g1 { (t0, u0) } else { (t1, u1) };
    let mut best = (start, ends, guess);
    golden_touch(
        k,
        source,
        target,
        target_interval,
        min2(t0, t1),
        max2(t0, t1),
        snap,
        &mut best,
    )?;
    let (t, gap, u) = best;
    if gap > ends * TOUCH_DIP_SHARE {
        return Ok(());
    }
    // The gap must fall from each end to the closest approach: halfway there it lies
    // between the two, as on a touch, not on curves that wander about each other.
    for (end, end_gap, end_u) in [(t0, g0, u0), (t1, g1, u1)] {
        let Some((half, _)) = touch_gap(
            k,
            source,
            target,
            target_interval,
            0.5 * (t + end),
            0.5 * (u + end_u),
            snap,
        )?
        else {
            return Ok(());
        };
        if !(half >= gap && half <= end_gap) {
            return Ok(());
        }
    }
    if !fits_a_touch(
        k,
        source,
        target,
        (t, gap, u),
        [(t0, g0, u0), (t1, g1, u1)],
        tolerance,
    )? {
        return Ok(());
    }
    s.solution_type = SolutionType::SingleValue;
    *s.start.param_mut(0)? = t;
    *s.start.param_mut(1)? = u;
    s.start.solution_value = gap;
    s.end = SolutionEnd::new();
    Ok(())
}

/// Not upstream (solidcraft#29806): the curve-curve solve reports a line that crosses another
/// as a range when the whole of its piece lies within `tolerance` (the sum of the two
/// `zones`) of the other, though a longer piece of the same line crosses it at a point. Taken
/// for a run along the edge, both ends of the piece are on the edge, and two crossings of it
/// are one. Such a range becomes the point of closest approach where
/// - it is the whole of the source interval, and that is no longer than twice `tolerance`: a
///   longer piece inside the band meets the edge at under 30 degrees and keeps its range;
/// - by the coincidence rule ([`within_coincidence_tol`], the larger of the `zones`) one end
///   of the piece is on the edge and the other is off it.
///
/// Of a line that runs beside the edge both ends are on it or both are off it, and the range
/// stays: 1.5e-5 from the edge with zones of 1e-5 it is along it, as before.
///
/// Each curve of a crossing is asked on its own, and where the two edges are not square to each
/// other's faces their answers may differ, so this is done only in an operation that failed
/// without it ([`ContactReadings::crossing_short_lines`]); elsewhere it is only noted.
///
/// [`ContactReadings::crossing_short_lines`]: crate::kernel::ContactReadings::crossing_short_lines
///
/// # Errors
///
/// Those of the lines' evaluations.
#[allow(clippy::too_many_arguments)] // the two pieces, how well each is known, the solution
fn crossing_of_a_short_line<S>(
    k: &Kernel,
    source: &Curve,
    source_interval: &Extent1d,
    target: &Curve,
    target_interval: &Extent1d,
    zones: [f64; 2],
    tolerance: f64,
    s: &mut Solution<S>,
) -> Result<()> {
    let lines = matches!(
        (source.kind(), target.kind()),
        (CurveKind::Line(_), CurveKind::Line(_))
    );
    if !lines || s.solution_type != SolutionType::RangeOfValues {
        return Ok(());
    }
    let (t0, t1) = (s.start.param(0)?, s.end.param(0)?);
    if !Extent1d::from_min_max(min2(t0, t1), max2(t0, t1)).are_same(source_interval) {
        return Ok(());
    }
    let (u0, u1) = (target_interval.min(), target_interval.max());
    let (a, b) = (source.evaluate_point(k, t0)?, source.evaluate_point(k, t1)?);
    let (c, d) = (target.evaluate_point(k, u0)?, target.evaluate_point(k, u1)?);
    let short = a.distance(b) <= 2.0 * tolerance;
    if !short {
        return Ok(());
    }
    let size = [a, b, c, d]
        .iter()
        .fold(0.0_f64, |m, p| max2(m, p.max_dimension()));
    let on = |p: Point3| {
        let (gap, _) = segment_point_distance(c, d, p);
        within_coincidence_tol(k, gap, zones[0], zones[1], size)
    };
    if on(a) == on(b) {
        return Ok(());
    }
    let Some((v, _)) = closest_params(a, b - a, c, d - c) else {
        return Ok(());
    };
    let mut v = v.clamp(0.0, 1.0);
    let (mut gap, w) = segment_point_distance(c, d, a + (b - a) * v);
    // where the edge ends before the two lines meet, the piece is closest to that end
    if w <= 0.0 || w >= 1.0 {
        (gap, v) = segment_point_distance(a, b, c + (d - c) * w);
    }
    let crosses = gap <= tolerance;
    if !crosses {
        return Ok(());
    }
    if !k.contact_readings().crosses_short_lines() {
        k.contact_readings().note_short_line();
        return Ok(());
    }
    s.solution_type = SolutionType::SingleValue;
    *s.start.param_mut(0)? = t0 + (t1 - t0) * v;
    *s.start.param_mut(1)? = u0 + (u1 - u0) * w;
    s.start.solution_value = gap;
    s.end = SolutionEnd::new();
    Ok(())
}

/// Whether `curve` evaluates its second derivative, so a touch on it can be told from a
/// crossing by curvature ([`evaluable_derivs`]). A range on any other curve stays a
/// range.
fn has_curvature(curve: &Curve) -> bool {
    evaluable_derivs(curve) >= 2
}

/// The highest derivative order `curve` evaluates, by its kind and the curves it is
/// built on: a composite curve has no evaluation of its own (its pieces do), a tangent
/// field gives its first derivative and a conic its second, an offset curve one fewer
/// than its base (it takes one more of the base's), and a projected curve, a curve in a
/// volume and a curve on a surface as many as the curve they carry.
fn evaluable_derivs(curve: &Curve) -> usize {
    match curve.kind() {
        CurveKind::Composite(_) => 0,
        CurveKind::TangentField(_) => 1,
        CurveKind::Conic(_) => 2,
        CurveKind::Offset(c) => c
            .base_curve()
            .map_or(0, |base| evaluable_derivs(base).saturating_sub(1)),
        CurveKind::Projected(c) => evaluable_derivs(c.curve()),
        CurveKind::CrvInVolume(c) => evaluable_derivs(c.curve()),
        CurveKind::CrvOnSurf(c) => evaluable_derivs(c.uv_curve()),
        _ => crate::curve::MAX_EVAL_DERIVS,
    }
}

/// The unit tangent and the curvature vector of `curve` at `t`, from the left or the
/// right of `t` (they differ at a knot); `None` where the derivatives are missing or
/// the tangent vanishes.
fn tangent_and_curvature(
    k: &Kernel,
    curve: &Curve,
    t: f64,
    from_left: bool,
) -> Result<Option<(Vec3, Vec3)>> {
    let d = curve.evaluate(k, t, 2, from_left, false)?;
    let (Some(&d1), Some(&d2)) = (d.get(1), d.get(2)) else {
        return Ok(None);
    };
    let speed2 = d1.length_squared();
    if !speed2.is_finite() || speed2 <= EFF_ZERO * EFF_ZERO || !d2.length_squared().is_finite() {
        return Ok(None);
    }
    let tangent = d1 * (1.0 / speed2.sqrt());
    let normal_part = d2 - tangent * d2.dot(tangent);
    Ok(Some((tangent, normal_part * (1.0 / speed2))))
}

/// Whether the range around the closest approach `(t, gap, u)` is the tolerance window
/// of one tangential touch. The minimum must be well under the tolerance (at most
/// [`TOUCH_FLOOR_SHARE`] of it). From there, along the source's tangent by a signed
/// distance `s`, the curves part as `s a + s^2 b / 2`, `a` the difference of their unit
/// tangents and `b` of their curvature vectors (the mean of those at the closest point,
/// on the end's side, and halfway to the end, as they jump at a knot), both across the
/// source's tangent. At each end
/// of the range (`(t, gap, u)` of the end) the curvature term must outweigh the tangent
/// term, so the curves are tangent rather than crossing at an angle, and the gap must
/// have risen by that model's separation to within a factor [`TOUCH_FIT`]: the range is
/// as wide as the curvature difference makes the window of a touch. The model's
/// separation `s a + s^2 b / 2` dips by at most `|a|^2 / (2 |b|)` below its value at the
/// closest point (its least value over `s`); that dip must be under the floor too, as on
/// curves that cross twice, close together, the tangent term cuts a lens that deep
/// between the crossings, and the closest point found is one of them.
fn fits_a_touch(
    k: &Kernel,
    source: &Curve,
    target: &Curve,
    (t, gap, u): (f64, f64, f64),
    ends: [(f64, f64, f64); 2],
    tolerance: f64,
) -> Result<bool> {
    if gap > tolerance * TOUCH_FLOOR_SHARE {
        return Ok(false);
    }
    let at = source.evaluate_point(k, t)?;
    for (end, end_gap, end_u) in ends {
        let (Some((ts, ks)), Some((tt, kt))) = (
            tangent_and_curvature(k, source, t, end < t)?,
            tangent_and_curvature(k, target, u, end_u < u)?,
        ) else {
            return Ok(false);
        };
        // The curvatures halfway to the end too: a knot at the closest point makes the
        // one there stand for only part of the way.
        let (Some((_, ks_half)), Some((_, kt_half))) = (
            tangent_and_curvature(k, source, 0.5 * (t + end), end < t)?,
            tangent_and_curvature(k, target, 0.5 * (u + end_u), end_u < u)?,
        ) else {
            return Ok(false);
        };
        let tt = if tt.dot(ts) < 0.0 { tt * -1.0 } else { tt };
        let across = |v: Vec3| v - ts * v.dot(ts);
        let a = across(tt - ts);
        let b = across((kt + kt_half) * 0.5 - (ks + ks_half) * 0.5);
        let s = (source.evaluate_point(k, end)? - at).dot(ts);
        let (linear, curved) = (s.abs() * a.length(), 0.5 * s * s * b.length());
        let predicted = (a * s + b * (0.5 * s * s)).length();
        let rise = end_gap - gap;
        let cut = a.length_squared() <= 2.0 * b.length() * tolerance * TOUCH_FLOOR_SHARE;
        let fits = curved.is_finite()
            && cut
            && linear <= curved
            && rise > 0.0
            && predicted > 0.0
            && rise <= TOUCH_FIT * predicted
            && predicted <= TOUCH_FIT * rise;
        if !fits {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Golden-section search of the gap over `[a, b]`, keeping the best point in `best`.
#[allow(clippy::too_many_arguments)]
fn golden_touch(
    k: &Kernel,
    source: &Curve,
    target: &Curve,
    target_interval: &Extent1d,
    mut a: f64,
    mut b: f64,
    snap: f64,
    best: &mut (f64, f64, f64),
) -> Result<()> {
    const PHI: f64 = 0.618_033_988_749_895;
    let gap_at = |t: f64, guess: f64, best: &mut (f64, f64, f64)| -> Result<f64> {
        Ok(
            match touch_gap(k, source, target, target_interval, t, guess, snap)? {
                Some((g, f)) => {
                    if g < best.1 {
                        *best = (t, g, f);
                    }
                    g
                }
                None => BIG_DOUBLE,
            },
        )
    };
    let mut c = b - PHI * (b - a);
    let mut d = a + PHI * (b - a);
    let mut gc = gap_at(c, best.2, best)?;
    let mut gd = gap_at(d, best.2, best)?;
    for _ in 0..TOUCH_SECTION_STEPS {
        if (b - a).abs() <= EFF_ZERO * (1.0 + a.abs().max(b.abs())) {
            break;
        }
        if gc < gd {
            b = d;
            d = c;
            gd = gc;
            c = b - PHI * (b - a);
            gc = gap_at(c, best.2, best)?;
        } else {
            a = c;
            c = d;
            gc = gd;
            d = a + PHI * (b - a);
            gd = gap_at(d, best.2, best)?;
        }
    }
    Ok(())
}

/// (not upstream) A [`ClassGeometryMut`] that hands every call on to `geometry` and records
/// in `wrote` whether any call could have written a curve: every mutable curve, every
/// mutable B-rep entity but a vertex, and every edge curve set. A mutable vertex is not
/// counted: the insertion writes a vertex only to raise its tolerance
/// (`Mutable::set_vertex_tolerance` in `p5`), which no curve depends on. `wrote` is set
/// when the access is handed out, written to or not, so it never misses a write.
struct WriteWatch<'g, G> {
    geometry: &'g mut G,
    wrote: bool,
}

impl<O, G: ClassGeometry<O>> ClassGeometry<O> for WriteWatch<'_, G> {
    fn curve(&self, o: O) -> Option<&Curve> {
        self.geometry.curve(o)
    }
    fn intersect_curve(&self, o: O) -> Option<&Curve> {
        self.geometry.intersect_curve(o)
    }
    fn surface(&self, o: O) -> Option<&Surface> {
        self.geometry.surface(o)
    }
    fn volume(&self, o: O) -> Option<&Volume> {
        self.geometry.volume(o)
    }
    fn point(&self, o: O) -> Option<Point3> {
        self.geometry.point(o)
    }
    fn classification_vertex_point(&self, vertex: O) -> Option<Point3> {
        self.geometry.classification_vertex_point(vertex)
    }
    fn topology_zone_tol_3d(&self, object: O) -> Option<f64> {
        self.geometry.topology_zone_tol_3d(object)
    }
    fn vertex_face_gap(&self, vertex: O, surface: &Surface, face: Option<O>) -> Option<f64> {
        self.geometry.vertex_face_gap(vertex, surface, face)
    }
    fn topology_entity(&self, object: O) -> Option<(&Brep, EntityRef)> {
        self.geometry.topology_entity(object)
    }
    fn topology_handle(&self, entity: EntityRef) -> Option<O> {
        self.geometry.topology_handle(entity)
    }
    fn topology_handle_in(&self, brep: &Brep, entity: EntityRef) -> Option<O> {
        self.geometry.topology_handle_in(brep, entity)
    }
    fn topology_intersector_mate(&self, ti: O, entity: O) -> Option<Option<O>> {
        self.geometry.topology_intersector_mate(ti, entity)
    }
    fn brep_id(&self, brep: &Brep) -> Option<BrepId> {
        self.geometry.brep_id(brep)
    }
    fn owner_entity(&self, owner: ObjectRef) -> Option<(&Brep, EntityRef)> {
        self.geometry.owner_entity(owner)
    }
    fn owner_of(&self, owner: ObjectRef) -> Option<ObjectRef> {
        self.geometry.owner_of(owner)
    }
}

impl<O, G: ClassGeometryMut<O>> ClassGeometryMut<O> for WriteWatch<'_, G> {
    fn curve_mut(&mut self, o: O) -> Option<&mut Curve> {
        self.wrote = true;
        self.geometry.curve_mut(o)
    }
    fn topology_entity_mut(&mut self, o: O) -> Option<(&mut Brep, EntityRef)> {
        let r = self.geometry.topology_entity_mut(o);
        if !matches!(r, Some((_, EntityRef::Vertex(_)))) {
            self.wrote = true;
        }
        r
    }
    fn set_filleting_edge_curve(&mut self, edge: O, curve: Curve) -> Result<()> {
        self.wrote = true;
        self.geometry.set_filleting_edge_curve(edge, curve)
    }
    fn topology_entity_for_query(&mut self, o: O) -> Option<(&mut Brep, EntityRef)> {
        let r = self.geometry.topology_entity_for_query(o);
        if !matches!(r, Some((_, EntityRef::Vertex(_)))) {
            self.wrote = true;
        }
        r
    }
}

impl<O: ClassObject> CurveClassification<O> {
    /// Intersects the source curve with each edge, appending classifications in order.
    /// A shared curve uses the exact interval-overlap shortcut before insertion.
    ///
    /// # Errors
    /// Missing geometry fails; unavailable surface evaluation or mutable edge
    /// insertion defers to its dependency. Earlier successful insertions are retained.
    pub fn intersect_edges(
        &mut self,
        k: &Kernel,
        geometry: &impl ClassGeometry<O>,
        edges: &[BoundaryEdge<O>],
        surface: &Surface,
        options: IntersectEdgesOptions,
    ) -> Result<()> {
        let source_handle = self
            .curve()
            .ok_or_else(|| SolidError::intersect(OP, IntersectFailure::NoSourceCurve))?;
        let source = curve(geometry, source_handle)?;
        let lift;
        let working = if !options.uv_space_okay && source.dim() == 2 {
            let mut unowned = surface.clone_for_evaluation()?;
            let _ = unowned.set_owner(None);
            lift = lifted(k, source, &unowned)?;
            &lift
        } else {
            // (not upstream: a seam's ruling in the seam's place, the same curve,
            // `ClassGeometry::intersect_curve`)
            geometry.intersect_curve(source_handle).unwrap_or(source)
        };
        let source_zone = src_zone_tol_3d_of(k, Some(self));
        // the source curve's cache and native support, kept across the edges (see
        // `edge_solutions`)
        let mut source_cache = None;
        let mut source_support = OnceCell::new();
        let mut source_hull = OnceCell::new();
        for edge in edges {
            if edge.seam.is_some() && self.source_reach().is_none() {
                // read once, for the first seam
                let reach = self.source_reach_in(k, geometry, working)?;
                self.set_source_reach(reach);
            }
            let had_cache = source_cache.is_some();
            let (mut solutions, tolerance) = self.edge_solutions(
                k,
                geometry,
                working,
                source_handle,
                source_zone,
                edge,
                options,
                &mut source_cache,
                &mut source_support,
                &mut source_hull,
            )?;
            if !had_cache && source_cache.is_some() {
                k.work_counters.add_edge_source_cache_built();
            }
            if !solutions.is_empty() {
                // (the source curve's cache and native support stay: this insertion reads
                // the geometry only, its edits deferred, so the curve and the interval they
                // were built on are the same for the next edge)
                insert_solutions(
                    k,
                    geometry,
                    self,
                    &mut solutions,
                    edge.edge,
                    Some(tolerance),
                )?;
            }
        }
        Ok(())
    }

    /// [`CurveClassification::intersect_edges`] over a mutable adapter: the solutions
    /// are inserted with [`insert_solutions_mut`], whose surface/surface/surface
    /// refinement may edit the classification curve and the edges in place; each edge
    /// is intersected with the curve as it is then (upstream's `m_cpCurve` pointer).
    /// `surface` (the face's surface) is needed only to lift a 2D source when
    /// `options.uv_space_okay` is off.
    ///
    /// # Errors
    /// As [`CurveClassification::intersect_edges`]; [`SolidError::InvalidInput`] for a 2D
    /// source to lift without `surface`.
    pub fn intersect_edges_mut(
        &mut self,
        k: &Kernel,
        geometry: &mut impl ClassGeometryMut<O>,
        edges: &[BoundaryEdge<O>],
        surface: Option<&Surface>,
        options: IntersectEdgesOptions,
    ) -> Result<()> {
        let _ = self.intersect_edges_mut_in(k, geometry, edges, surface, options, false)?;
        Ok(())
    }

    /// [`CurveClassification::intersect_edges_mut`] stopping immediately after the first
    /// edge whose insertion writes to non-vertex geometry (`WriteWatch`), returning
    /// `Ok(Some(idx))` at that edge's slice index so a pre-pruned caller can finish remaining
    /// face edges against the possibly edited curve or edges. Returns `Ok(None)` when no
    /// insertion wrote to non-vertex geometry.
    pub(crate) fn intersect_edges_mut_stopping_on_write(
        &mut self,
        k: &Kernel,
        geometry: &mut impl ClassGeometryMut<O>,
        edges: &[BoundaryEdge<O>],
        surface: Option<&Surface>,
        options: IntersectEdgesOptions,
    ) -> Result<Option<usize>> {
        self.intersect_edges_mut_in(k, geometry, edges, surface, options, true)
    }

    fn intersect_edges_mut_in(
        &mut self,
        k: &Kernel,
        geometry: &mut impl ClassGeometryMut<O>,
        edges: &[BoundaryEdge<O>],
        surface: Option<&Surface>,
        options: IntersectEdgesOptions,
        stop_on_write: bool,
    ) -> Result<Option<usize>> {
        let source_handle = self
            .curve()
            .ok_or_else(|| SolidError::intersect(OP, IntersectFailure::NoSourceCurve))?;
        let lift = {
            let source = curve(&*geometry, source_handle)?;
            if !options.uv_space_okay && source.dim() == 2 {
                let surface = surface.ok_or(SolidError::invalid_input(
                    OP,
                    "a 2D source to lift without the face's surface",
                ))?;
                let mut unowned = surface.clone_for_evaluation()?;
                let _ = unowned.set_owner(None);
                Some(lifted(k, source, &unowned)?)
            } else {
                None
            }
        };
        let source_zone = src_zone_tol_3d_of(k, Some(self));
        // the source curve's cache and native support, kept across the edges (see
        // `edge_solutions`)
        let mut source_cache = None;
        let mut source_support = OnceCell::new();
        let mut source_hull = OnceCell::new();
        for (idx, edge) in edges.iter().enumerate() {
            let (mut solutions, tolerance) = {
                let working = match &lift {
                    Some(l) => l,
                    // (not upstream: a seam's ruling in the seam's place, the same
                    // curve, `ClassGeometry::intersect_curve`)
                    None => match geometry.intersect_curve(source_handle) {
                        Some(c) => c,
                        None => curve(&*geometry, source_handle)?,
                    },
                };
                if edge.seam.is_some() && self.source_reach().is_none() {
                    // read once, for the first seam
                    let reach = self.source_reach_in(k, &*geometry, working)?;
                    self.set_source_reach(reach);
                }
                let had_cache = source_cache.is_some();
                let (mut solutions, tolerance) = self.edge_solutions(
                    k,
                    &*geometry,
                    working,
                    source_handle,
                    source_zone,
                    edge,
                    options,
                    &mut source_cache,
                    &mut source_support,
                    &mut source_hull,
                )?;
                if !had_cache && source_cache.is_some() {
                    k.work_counters.add_edge_source_cache_built();
                }
                // not upstream (WR-647, #18064): a face/face curve's tangency range at an
                // end vertex of the edge is the one contact at that vertex
                if self.tangency_partner().is_some() {
                    for solution in &mut solutions {
                        // the witness only ever adds evidence: where it cannot run, the
                        // classifier's own range stands; a cancellation stops the work
                        match super::witness::tangency_point(
                            k,
                            &*geometry,
                            self,
                            working,
                            source_handle,
                            edge,
                            solution,
                            tolerance,
                        ) {
                            Ok(Some(point)) => *solution = point,
                            Err(err) if err.is_cancelled() => return Err(err),
                            Ok(None) | Err(_) => {}
                        }
                    }
                }
                // not upstream (#15417): a run of the face's own edge along a neighbour
                // edge to the vertex the two share is the contact they have at that vertex
                if self.own_edge().is_some() {
                    for solution in &mut solutions {
                        if let Some(point) = super::shared_vertex_run::contact_at_shared_vertex(
                            k,
                            &*geometry,
                            self,
                            working,
                            source_handle,
                            edge,
                            solution,
                            tolerance,
                        )? {
                            *solution = point;
                        }
                    }
                }
                // not upstream (#32350): a blend's rail along an edge whose vertex it was
                // too far off to meet either meets that vertex or does not run along it
                super::refused_vertex_run::settle_runs(
                    k,
                    &*geometry,
                    self,
                    working,
                    edge,
                    &mut solutions,
                )?;
                (solutions, tolerance)
            };
            if !solutions.is_empty() {
                // the insertion's surf/surf/surf refinement may edit the source curve,
                // so the cache built on it goes when the insertion wrote to the
                // geometry; when it only read it, the next edge reuses the cache (on a
                // swept STEP seam, rebuilding it was most of the import check, #25640)
                // the native support borrows the curve from the geometry the insertion
                // writes to, so it goes here whatever the insertion does
                source_support = OnceCell::new();
                let mut watched = WriteWatch {
                    geometry: &mut *geometry,
                    wrote: false,
                };
                insert_solutions_mut(
                    k,
                    &mut watched,
                    self,
                    &mut solutions,
                    edge.edge,
                    Some(tolerance),
                )?;
                if watched.wrote {
                    source_cache = None;
                    source_hull = OnceCell::new();
                    if stop_on_write {
                        return Ok(Some(idx));
                    }
                }
            }
        }
        Ok(None)
    }

    /// The solutions of one edge of `IntersectEdges` and their intersection tolerance.
    /// `source_cache` keeps the source curve `working`'s cache across the edges, as
    /// upstream keeps it on the curve; the caller drops it whenever an insertion may
    /// have edited the curve. `source_support` keeps the native support of `working` over
    /// the classification's interval (its hull points for a B-spline) the same way: both
    /// are read only from the curve and that interval, so a kept one is the one a fresh
    /// read would build.
    #[allow(clippy::too_many_arguments)]
    fn edge_solutions<'w>(
        &self,
        k: &Kernel,
        geometry: &impl ClassGeometry<O>,
        working: &'w Curve,
        source_handle: O,
        source_zone: f64,
        edge: &BoundaryEdge<O>,
        options: IntersectEdgesOptions,
        source_cache: &mut Option<CurveCache<Side>>,
        source_support: &mut OnceCell<Option<NativeSupport<'w>>>,
        source_hull: &mut OnceCell<Option<(Point3, Point3)>>,
    ) -> Result<(Vec<Solution<O>>, f64)> {
        let target = curve(geometry, edge.curve)?;
        let edge_zone = edge.zone_tol_3d;
        // Not upstream: a seam is where the face's parametrisation ends, not a boundary of
        // material, so its tolerance adds nothing; a curve meets a seam edge only within
        // its own reach (docs/booleans.md, "Seams and poles").
        let unwidened = xsect_tol_3d_from_zones(k, edge_zone, source_zone);
        let summed = match self.source_edge_zone {
            Some(z) if z > source_zone => xsect_tol_3d_from_zones(k, edge_zone, z),
            _ => unwidened,
        };
        let reach = if edge.seam.is_some() {
            self.source_reach_in(k, geometry, working)?
        } else {
            SourceReach::Boundary
        };
        let mut tolerance = reach.contact_tolerance(xsect_tol3d(k, source_zone), summed);
        let narrowed = tolerance < summed;
        if options.has_big_gaps {
            if let Some(gap) = edge.face_gap {
                if gap > tolerance {
                    tolerance = gap * 1.1;
                }
            }
        }
        // Certified 3D hull-box separation over each curve's active interval avoids
        // building caches or running global curve-curve intersection for disjoint edges.
        if !core::ptr::eq(target, working) && working.dim() == target.dim() {
            let max_reach = max2(max2(tolerance, summed), contact_tol_3d(k));
            let s_box = *source_hull.get_or_init(|| working.interval_hull_box(k, &self.interval()));
            if let (Some((s_lo, s_hi)), Some((e_lo, e_hi))) =
                (s_box, target.interval_hull_box(k, &edge.interval))
            {
                if crate::curve::curve::p6::boxes_apart(s_lo, s_hi, e_lo, e_hi, max_reach) {
                    return Ok((Vec::new(), tolerance));
                }
            }
        }
        // Certified native supports can separate ordinary material contacts.
        let ordinary = !options.has_big_gaps && !self.doing_fillets();
        let native_pair = matches!(
            (working.kind(), target.kind()),
            (
                CurveKind::Ellipse(_),
                CurveKind::Ellipse(_) | CurveKind::BSpline(_)
            ) | (CurveKind::BSpline(_), CurveKind::Ellipse(_))
        );
        if ordinary && edge.seam.is_none() && native_pair {
            let source = source_support
                .get_or_init(|| NativeSupport::curve(working, &self.interval()))
                .as_ref();
            if let (Some(source), Some(target)) =
                (source, NativeSupport::curve(target, &edge.interval))
            {
                // Both are pure proofs; the curves' own separation is the cheaper one and
                // settles most edges (a plate's holes against a new hole's curve), so the
                // band test runs only for an edge it leaves open.
                let foreign = || {
                    source.zone(source_zone).is_some_and(|source_zone| {
                        self.native_foreign_support()
                            .is_some_and(|(support, zone)| {
                                target.outside_surface(k, edge_zone, support, zone.max(source_zone))
                            })
                    })
                };
                if source.disjoint(k, source_zone, &target, edge_zone) || foreign() {
                    return Ok((Vec::new(), tolerance));
                }
            }
        }
        // A chart endpoint proved off the source must not replace an interior CCI root.
        let mut excluded_target_ends = [false; 2];
        if ordinary && edge.seam.is_some() {
            if let (Some(ends), Some((brep, EntityRef::Edge(native_edge)))) =
                (edge.seam, geometry.topology_entity(edge.edge))
            {
                let (start, end) = crate::topology::edge::start_end_vertices(brep, native_edge)?;
                for (((slot, end), vertex), parameter) in excluded_target_ends
                    .iter_mut()
                    .zip(ends)
                    .zip([start, end])
                    .zip([edge.interval.min(), edge.interval.max()])
                {
                    let (Some((point, zone)), Some(vertex)) = (end, vertex) else {
                        continue;
                    };
                    if !zone.is_finite() || !edge_zone.is_finite() || zone < 0.0 || edge_zone < 0.0
                    {
                        continue;
                    }
                    let Some(at_end) = ignored(target.evaluate_point(k, parameter))? else {
                        continue;
                    };
                    let size = point.max_dimension().max(at_end.max_dimension());
                    if within_coincidence_tol(k, point.distance(at_end), zone, edge_zone, size) {
                        let Some(vertex) =
                            geometry.topology_handle_in(brep, EntityRef::Vertex(vertex))
                        else {
                            continue;
                        };
                        let Some(marker) = crate::intersect::point_class::periodic_trim_witness(
                            k, geometry, vertex,
                        )?
                        else {
                            continue;
                        };
                        let Some(source) = source_support
                            .get_or_init(|| NativeSupport::curve(working, &self.interval()))
                        else {
                            continue;
                        };
                        let end_apart = source.disjoint(
                            k,
                            source_zone,
                            &NativeSupport::point(at_end),
                            zone.max(edge_zone),
                        ) || source.zone(source_zone).is_some_and(|source_zone| {
                            self.native_foreign_support()
                                .is_some_and(|(support, foreign_zone)| {
                                    NativeSupport::point(at_end).outside_surface(
                                        k,
                                        zone.max(edge_zone),
                                        support,
                                        foreign_zone.max(source_zone),
                                    )
                                })
                        });
                        *slot = end_apart
                            && marker.excluded_by(
                                k,
                                source,
                                source_zone,
                                zone.max(edge_zone),
                                self.native_foreign_support(),
                            );
                    }
                }
            }
        }
        let mut solutions = Vec::new();
        if core::ptr::eq(target, working) {
            let lo = max2(edge.interval.min(), self.interval().min());
            let hi = min2(edge.interval.max(), self.interval().max());
            if lo < hi {
                let mut sol = Solution::new();
                sol.solution_type = SolutionType::RangeOfValues;
                sol.num_variables = 2;
                sol.num_objects = 2;
                for slot in sol.objects.iter_mut().take(2) {
                    *slot = Some(edge.curve);
                }
                for i in 0..2 {
                    *sol.start.param_mut(i)? = lo;
                    *sol.end.param_mut(i)? = hi;
                }
                solutions.push(sol);
            }
        } else {
            // `GlobalCurveIntersect` caches the edge's own curve object, whose cache is
            // built at `SmTol::GetApproxTol3d(&m_crCurve)`: half the edge's tolerance
            // (`SmCurveCache.cpp:1496`, through the curve's owner). The caller's handle
            // geometry is not that owned object, so the live edge tolerance is supplied
            // to the lazy build; a cache is still built only where the solve needs it.
            let mut find = |within: f64| {
                working.global_curve_intersect_cached_with_zone_tols(
                    k,
                    &self.interval(),
                    target,
                    &edge.interval,
                    within,
                    &CurveIntersectOptions {
                        handles: [
                            Some(Side::Source(working.natural_interval())),
                            Some(Side::Target(target.natural_interval())),
                        ],
                        ..CurveIntersectOptions::default()
                    },
                    source_cache,
                    &mut None,
                    [None, Some(edge_zone)],
                    // rims, or a rim and a line, a hair less than tangent touch at one point
                    // (WR-787, #15429, #14599)
                    contact_tol_3d(k),
                    excluded_target_ends,
                )
            };
            let found = find(tolerance)?;
            for s in found.as_slice() {
                let mut s = *s;
                crossing_of_a_short_line(
                    k,
                    working,
                    &self.interval(),
                    target,
                    &edge.interval,
                    [source_zone, edge_zone],
                    tolerance,
                    &mut s,
                )?;
                collapse_tangent_touch(k, working, target, &edge.interval, tolerance, &mut s)?;
                solutions.push(named(&s, source_handle, edge.curve));
            }
            // Not upstream (#13645): the copied edge's own tolerance finds where it crosses
            // the face's edges along it. Its ends are its face's vertices, which meet those
            // edges within the faces' tolerance as before: a point there met only in the
            // wider band is a neighbouring edge passing the vertex, not a crossing.
            if summed > unwidened && tolerance <= summed {
                let ivl = self.interval();
                let ends = [
                    working.evaluate_point(k, ivl.min())?,
                    working.evaluate_point(k, ivl.max())?,
                ];
                let mut kept = Vec::new();
                for s in solutions {
                    if s.solution_type == SolutionType::SingleValue {
                        let at = working.evaluate_point(k, s.start.param(0)?)?;
                        let on_edge = target.evaluate_point(k, s.start.param(1)?)?;
                        if at.distance(on_edge) > unwidened
                            && ends.iter().any(|end| end.distance(at) <= unwidened)
                        {
                            continue;
                        }
                    }
                    kept.push(s);
                }
                solutions = kept;
            }
            if reach.has_region() {
                // A point the intersector found within the reach across the curve is a
                // contact only inside the curve's region: the reach counts across the
                // curve, its own tolerance along it (a curve ending just short of the seam
                // is short of it by its own tolerance, whatever the surfaces' angle).
                // Near a non-material seam endpoint (a pole, where `SeamEnds` has `None`),
                // localize the crossing reach at `on_seam` to match `intersect_vertices_in`
                // and `edge_end_vertex_snap`, so a curve that bends toward tangency
                // elsewhere (e.g. a Viviani equator) does not widen seam contacts at an
                // orthogonal pole while smooth interior seams keep the whole-curve reach.
                let own = xsect_tol3d(k, source_zone);
                let mut pole_ends = [None; 2];
                if let Some(seam_ends) = edge.seam {
                    for ((slot, end), param) in pole_ends
                        .iter_mut()
                        .zip(seam_ends)
                        .zip([edge.interval.min(), edge.interval.max()])
                    {
                        if end.is_none() {
                            *slot = Some(target.evaluate_point(k, param)?);
                        }
                    }
                }
                let mut kept = Vec::new();
                for s in solutions {
                    let inside = s.solution_type != SolutionType::SingleValue || {
                        let on_seam = target.evaluate_point(k, s.start.param(1)?)?;
                        let near_pole = pole_ends
                            .iter()
                            .flatten()
                            .any(|pole| pole.distance(on_seam) <= tolerance);
                        let across = if near_pole {
                            let local_reach =
                                self.source_reach_at_point(k, geometry, working, on_seam)?;
                            let mut local_tol = local_reach.contact_tolerance(own, summed);
                            if options.has_big_gaps {
                                if let Some(gap) = edge.face_gap {
                                    if gap > local_tol {
                                        local_tol = gap * 1.1;
                                    }
                                }
                            }
                            min2(tolerance, local_tol)
                        } else {
                            tolerance
                        };
                        in_reach_region(k, working, s.start.param(0)?, on_seam, own, across)?
                    };
                    if inside {
                        kept.push(s);
                    }
                }
                solutions = kept;
            }
            if let (true, Some(seam_ends)) = (narrowed, edge.seam) {
                // A stretch along the seam that the intersector reports only within the
                // band of both tolerances stands where an enclosure proves every point of
                // it within the curve's reach of the seam, or on a vertex at which the seam
                // ends on a boundary of material. Not upstream: a point is on the vertex
                // by the coincidence rule (`coincidence_tol_3d`, the larger of the two
                // tolerances and the contact tolerance), as a point is on a proto vertex
                // (docs/booleans.md, "One point or two"), not within their sum: a curve
                // leaving a cylinder's seam 2.2e-5 from the seam's end vertex otherwise ran
                // "along" the seam to a point the proto vertices hold apart from the
                // vertex, and the cut that crosses there came out empty.
                let balls: Vec<(Point3, f64)> = seam_ends
                    .iter()
                    .flatten()
                    .map(|&(p, zone)| (p, coincidence_tol_3d(k, source_zone, zone)))
                    .collect();
                let wide = find(summed)?;
                for run in wide.as_slice() {
                    if run.solution_type != SolutionType::RangeOfValues {
                        continue;
                    }
                    let (a, b) = (run.start.param(0)?, run.end.param(0)?);
                    let stretch = Extent1d::from_min_max(min2(a, b), max2(a, b));
                    let known = solutions.iter().any(|s| {
                        s.solution_type == SolutionType::RangeOfValues
                            && s.start
                                .param(0)
                                .is_ok_and(|t| stretch.contains_value(t, 0.0))
                    });
                    if known
                        || !working.proved_near(
                            k,
                            &stretch,
                            target,
                            &edge.interval,
                            tolerance,
                            &balls,
                        )?
                    {
                        continue;
                    }
                    solutions.retain(|s| {
                        s.solution_type != SolutionType::SingleValue
                            || !s
                                .start
                                .param(0)
                                .is_ok_and(|t| stretch.contains_value(t, 0.0))
                    });
                    solutions.push(named(run, source_handle, edge.curve));
                }
            }
        }
        Ok((solutions, tolerance))
    }

    /// Intersects a 2D source with a face's trim vertices and curves. A valid trim
    /// cache restricts work to intersecting leaf nodes; otherwise all loopuses run.
    /// `do_check_3d` also verifies vertex hits in 3D. Trim-curve hits always refine in 3D.
    ///
    /// # Errors
    /// Missing geometry/cache records fail; generic surface lifting and mutable
    /// edge insertion retain their existing dependency deferrals.
    pub fn intersect_ts_bound<C: Copy + PartialEq>(
        &mut self,
        k: &Kernel,
        geometry: &impl ClassGeometry<O>,
        face: &BoundaryFace<'_, O, C>,
        do_check_3d: bool,
    ) -> Result<()> {
        let source_handle = self
            .curve()
            .ok_or_else(|| SolidError::intersect(OP, IntersectFailure::NoSourceCurve))?;
        let source = curve(geometry, source_handle)?;
        if source.dim() != 2 {
            return Err(SolidError::invalid_input(
                OP,
                "trim boundary source must be 2D",
            ));
        }
        let Some(visits) = self.ts_bound_cached_visits(k, geometry, face)? else {
            for lp in face.loops {
                for vertex in &lp.vertices {
                    self.p9_vertex(k, geometry, source, face.surface, *vertex, do_check_3d)?;
                }
                for edgeuse in &lp.edges {
                    self.p9_edgeuse(k, geometry, source_handle, face.surface, *edgeuse, false)?;
                }
            }
            return Ok(());
        };
        // no work - curve is outside of the domain of the surface
        if visits.no_nodes {
            return Ok(());
        }
        // increment the mark on the context by 1 (the vertex uses and edge uses it
        // marks are the ordered visit lists)
        let _mark_lock = k.context.claim_mark(ALL_MARKS);
        for vertex in &visits.vertices {
            self.ts_bound_vertex(k, geometry, face.surface, *vertex, do_check_3d)?;
        }
        for edgeuse in &visits.edgeuses {
            self.ts_bound_edgeuse(k, geometry, face.surface, *edgeuse)?;
        }
        Ok(())
    }

    /// The cached branch of `IntersectTSBound`, up to its traversals: `None` when the
    /// face's trimmed cache is not up to date (the loop-use branch runs instead), else
    /// the vertex uses (with the cache's UV points) and then the edge uses of the
    /// cache's leaf nodes that meet the source curve's UV box, each once, in the order
    /// upstream visits (marks) them. The caller claims the context mark when there are
    /// nodes ([`CachedVisits::no_nodes`] is false), then intersects them with
    /// [`Self::ts_bound_vertex`] and [`Self::ts_bound_edgeuse`] (or, holding the B-rep
    /// mutably, [`Self::ts_bound_edgeuse_hits`] and [`Self::insert_edgeuse_hits_mut`]).
    ///
    /// # Errors
    /// Missing geometry or cache records; a source curve whose curve cache cannot be
    /// built (`SM_ERR_NULL_POINTER`).
    pub fn ts_bound_cached_visits<C: Copy + PartialEq>(
        &self,
        k: &Kernel,
        geometry: &impl ClassGeometry<O>,
        face: &BoundaryFace<'_, O, C>,
    ) -> Result<Option<CachedVisits<O>>> {
        let source_handle = self
            .curve()
            .ok_or_else(|| SolidError::intersect(OP, IntersectFailure::NoSourceCurve))?;
        let source = curve(geometry, source_handle)?;
        let base = face.cache.base();
        if base.face_was_modified
            || !base.have_t_surface_cache
            || base.face_containment_done == FaceContainment::NotDone
        {
            return Ok(None);
        }
        // `GetOrCreateObjectCache(SM_OC_CURVE, ..)` then `NER(pCC)`: a failed cache
        // build (e.g. a degenerate source) is a NULL cache, SM_ERR_NULL_POINTER.
        let cache = match make_curve_cache::<Side>(
            k,
            source,
            Some(Side::Source(source.natural_interval())),
        ) {
            Ok(c) => c,
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Err(e) => {
                return Err(Failure::new(OP, IntersectFailure::CurveCacheNotBuilt)
                    .caused_by(e)
                    .into_error())
            }
        };
        let tree = cache
            .tree()
            .ok_or_else(|| missing_defect(OP, CURVE_CACHE_TREE))?;
        let top = tree
            .top_node()
            .ok_or_else(|| missing_defect(OP, CURVE_CACHE_TREE))?;
        let mut domain = Extent2d::from_extent3d(&tree.node(top)?.bbox);
        domain.expand_absolute(EFF_ZERO_SQRT);
        let nodes = base.find_uv_nodes_built(k, &domain, false)?;
        let mut visits = CachedVisits {
            no_nodes: nodes.is_empty(),
            vertices: Vec::new(),
            edgeuses: Vec::new(),
        };
        if visits.no_nodes {
            return Ok(Some(visits));
        }

        let tree = base.tree().ok_or_else(|| {
            missing_defect(
                OP,
                "the face's trimmed surface cache has no tree, though its uv nodes were just \
                 found in it",
            )
        })?;
        for &id in &nodes {
            // skip all but the leaf nodes
            if tree.node(id)?.child1.is_some() {
                continue;
            }
            for item in &base.aux(id)?.vertex_list {
                let vu = item.vertexuse.ok_or_else(|| {
                    missing_defect(
                        OP,
                        "a vertex item of the face's surface cache has no vertex use, though \
                         the cache implants each vertex use as its item",
                    )
                })?;
                let vu = (face.cache_handle)(vu).ok_or_else(not_on_boundary)?;
                // skip vertices that have already been processed
                if visits.vertices.iter().any(|v| v.vertexuse == vu) {
                    continue;
                }
                let mut vertex = face
                    .loops
                    .iter()
                    .flat_map(|lp| &lp.vertices)
                    .find(|v| v.vertexuse == vu)
                    .copied()
                    .ok_or_else(not_on_boundary)?;
                vertex.uv = item.uv_point;
                visits.vertices.push(vertex);
            }
        }
        for &id in &nodes {
            if tree.node(id)?.child1.is_some() {
                continue;
            }
            for &eu in &base.aux(id)?.edgeuse_list {
                let eu = (face.cache_handle)(eu).ok_or_else(not_on_boundary)?;
                // skip edgeuses already processed
                if visits.edgeuses.iter().any(|e| e.edgeuse == eu) {
                    continue;
                }
                let edgeuse = face
                    .loops
                    .iter()
                    .flat_map(|lp| &lp.edges)
                    .find(|e| e.edgeuse == eu)
                    .copied()
                    .ok_or_else(not_on_boundary)?;
                visits.edgeuses.push(edgeuse);
            }
        }
        Ok(Some(visits))
    }

    /// One vertex use of the cached branch of `IntersectTSBound` (see
    /// [`Self::ts_bound_cached_visits`]).
    ///
    /// # Errors
    /// As [`Self::intersect_ts_bound`].
    pub fn ts_bound_vertex(
        &mut self,
        k: &Kernel,
        geometry: &impl ClassGeometry<O>,
        surface: &Surface,
        vertex: BoundaryVertex<O>,
        do_check_3d: bool,
    ) -> Result<()> {
        let source_handle = self
            .curve()
            .ok_or_else(|| SolidError::intersect(OP, IntersectFailure::NoSourceCurve))?;
        let source = curve(geometry, source_handle)?;
        self.p9_vertex(k, geometry, source, surface, vertex, do_check_3d)
    }

    /// One edge use of the cached branch of `IntersectTSBound` (see
    /// [`Self::ts_bound_cached_visits`]); its UV trim curve (`GetOrCreateUVTrimCurve`)
    /// must be in `edgeuse`.
    ///
    /// # Errors
    /// As [`Self::intersect_ts_bound`].
    pub fn ts_bound_edgeuse(
        &mut self,
        k: &Kernel,
        geometry: &impl ClassGeometry<O>,
        surface: &Surface,
        edgeuse: BoundaryEdgeuse<O>,
    ) -> Result<()> {
        let source_handle = self
            .curve()
            .ok_or_else(|| SolidError::intersect(OP, IntersectFailure::NoSourceCurve))?;
        self.p9_edgeuse(k, geometry, source_handle, surface, edgeuse, true)
    }

    /// The hits of one edge use of `IntersectTSBound`, without their insertion: those of
    /// [`Self::ts_bound_edgeuse`] when `cached`, else those of the loop-use branch of
    /// [`Self::intersect_ts_bound`]. A caller that holds the face's B-rep mutably inserts
    /// them with [`Self::insert_edgeuse_hits_mut`], so the insertion's edit (an edge-end
    /// vertex raised to its edge's tolerance) is made on that B-rep.
    ///
    /// # Errors
    /// As [`Self::intersect_ts_bound`].
    pub fn ts_bound_edgeuse_hits(
        &self,
        k: &Kernel,
        geometry: &impl ClassGeometry<O>,
        surface: &Surface,
        edgeuse: BoundaryEdgeuse<O>,
        cached: bool,
    ) -> Result<EdgeuseHits<O>> {
        let source_handle = self
            .curve()
            .ok_or_else(|| SolidError::intersect(OP, IntersectFailure::NoSourceCurve))?;
        self.p9_edgeuse_hits(k, geometry, source_handle, surface, edgeuse, cached)
    }

    /// `sm_InsertSolutions` of [`Self::ts_bound_edgeuse_hits`] through a mutable adapter
    /// ([`insert_solutions_mut`]), with upstream's edits that the read-only adapter
    /// defers: an edge-end vertex whose tolerance is below its edge's is raised to the
    /// edge's (`SmVertex::SetTolerance`, when [`Self::ok_to_set_tolerance`]), and a hit
    /// with large gaps is refined onto the surfaces, rewriting the curves through it
    /// (`sm_RefineCCIToSurfaces`), as upstream's `IntersectTSBound` does.
    ///
    /// # Errors
    /// As [`insert_solutions_mut`].
    pub fn insert_edgeuse_hits_mut(
        &mut self,
        k: &Kernel,
        geometry: &mut impl ClassGeometryMut<O>,
        hits: EdgeuseHits<O>,
    ) -> Result<()> {
        let Some(mut solutions) = hits.solutions else {
            return Ok(());
        };
        insert_solutions_mut(
            k,
            geometry,
            self,
            &mut solutions,
            hits.edge,
            Some(hits.tol2d),
        )
    }

    fn p9_vertex(
        &mut self,
        k: &Kernel,
        geometry: &impl ClassGeometry<O>,
        source: &Curve,
        surface: &Surface,
        vertex: BoundaryVertex<O>,
        do_check_3d: bool,
    ) -> Result<()> {
        let source_zone = src_zone_tol_3d_of(k, Some(self));
        let zone = vertex.zone_tol_3d;
        let summed = xsect_tol_3d_from_zones(k, source_zone, zone);
        let singular = surface
            .is_singularity(k, vertex.uv, EFF_ZERO, false)?
            .singular;
        let pole = !self.face_known_seam_free()
            && super::p5::pole_of_face(geometry, vertex.vertex, self.face())?;
        let mut lift = if singular || pole {
            Some(lifted(k, source, surface)?)
        } else {
            None
        };
        // A pole vertex bounds no material: its tolerance adds nothing, so a curve meets
        // it only within the curve's own local reach there (docs/booleans.md, "Seams and poles").
        let tolerance = if pole {
            let working = lift.as_ref().unwrap_or(source);
            let reach = self.source_reach_at_point(k, geometry, working, vertex.point)?;
            reach.contact_tolerance(xsect_tol3d(k, source_zone), summed)
        } else {
            summed
        };
        let (drop_curve, point, distance_tol) = if singular {
            let drop_curve = lift.as_ref().unwrap_or(source);
            let point = ignored(surface.evaluate_point(k, vertex.uv))?.unwrap_or(Point3::UNDEF);
            (drop_curve, point, tolerance)
        } else {
            (
                source,
                Point3::from(vertex.uv),
                xsect_tol3d(k, map_to_2d(k, tolerance, vertex.uv, surface)?),
            )
        };
        // (not upstream) on a face known to have no seam, a vertex whose UV point lies
        // farther from the source's certified hull than the drop's tolerance cannot be met:
        // the drop below accepts only a point closer than that ([`uv_far_from_curve`])
        if !singular
            && self.face_known_seam_free()
            && uv_far_from_curve(k, source, &self.interval(), point, distance_tol)
        {
            return Ok(());
        }
        let mut found = drop_curve.drop_point(
            k,
            &self.interval(),
            point,
            None,
            distance_tol,
            None,
            SolverOperation::Intersect,
        )?;
        if !found.success {
            return Ok(());
        }
        let mut distance_3d = 0.0;
        if do_check_3d {
            let lift_ref = match lift.as_ref() {
                Some(c) => c,
                None => lift.insert(lifted(k, source, surface)?),
            };
            let point = vertex.point;
            // Native ignores the status, but DropPoint initializes success to false.
            // A failed checked solve must not retain the earlier UV success.
            found = checked_vertex_drop(k, lift_ref, &self.interval(), point, tolerance)?;
            let on_surface =
                ignored(lift_ref.evaluate_point(k, found.parameter))?.unwrap_or(Point3::UNDEF);
            distance_3d = point.distance(on_surface);
        }
        if found.success && (!do_check_3d || distance_3d < tolerance) {
            let mut pc = PointClassification::new(source_zone);
            pc.set_class_object(PointClassType::Vertex, Some(vertex.vertex));
            pc.set_gap_3d(found.distance);
            pc.set_src_zone_tol_3d(source_zone);
            pc.set_pre_snap_param(found.parameter);
            self.insert_point_class(k, geometry, &pc, found.parameter, BIG_DOUBLE, false)?;
        }
        Ok(())
    }

    fn p9_edgeuse(
        &mut self,
        k: &Kernel,
        geometry: &impl ClassGeometry<O>,
        source_handle: O,
        surface: &Surface,
        eu: BoundaryEdgeuse<O>,
        cached: bool,
    ) -> Result<()> {
        let hits = self.p9_edgeuse_hits(k, geometry, source_handle, surface, eu, cached)?;
        let Some(mut solutions) = hits.solutions else {
            return Ok(());
        };
        insert_solutions(
            k,
            geometry,
            self,
            &mut solutions,
            hits.edge,
            Some(hits.tol2d),
        )
    }

    fn p9_edgeuse_hits(
        &self,
        k: &Kernel,
        geometry: &impl ClassGeometry<O>,
        source_handle: O,
        surface: &Surface,
        eu: BoundaryEdgeuse<O>,
        cached: bool,
    ) -> Result<EdgeuseHits<O>> {
        let trim_handle = eu.trim_curve.ok_or_else(|| {
            if !cached {
                return SolidError::intersect(OP, IntersectFailure::EdgeuseWithoutTrimCurve);
            }
            // UNPORTED(topology.edgeuse_p3): SmEdgeuse::GetOrCreateUVTrimCurve (justified: findings.md topology.edgeuse_p3)
            // the boundary views are read-only `ClassGeometry` handles built from a
            // borrowed `&Brep` (`query::face::p2::curve_on_classify`), so a trim curve
            // created here could be neither stored nor resolved
            // Proof (unreachable): only for an uncached trim curve met in a read-only
            // boundary view; 0 hits in the green difftest sweep.
            SolidError::unported("SmEdgeuse::GetOrCreateUVTrimCurve", "topology.edgeuse_p3")
        })?;
        let trim = curve(geometry, trim_handle)?;
        let source = curve(geometry, source_handle)?;
        let source_zone = src_zone_tol_3d_of(k, Some(self));
        let edge_zone = eu.edge.zone_tol_3d;
        let (tol3d, tol2d) = if !cached && self.doing_cross_hatch() {
            let tol = xsect_tol_3d_from_zones(k, source_zone, source_zone);
            (tol, tol)
        } else {
            let tol = xsect_tol_3d_from_zones(k, source_zone, edge_zone);
            (
                tol,
                xsect_tol3d(
                    k,
                    map_to_2d_on_curve(
                        k,
                        tol,
                        trim.natural_interval().evaluate(0.5),
                        trim,
                        surface,
                    )?,
                ),
            )
        };
        // (not upstream) on a face known to have no seam, a trim curve whose certified hull
        // lies farther from the source's than `tol2d` meets nothing: every solution of the
        // curve/curve intersection pairs points of the two curves within `tol2d`
        // ([`uv_hulls_apart`])
        if self.face_known_seam_free()
            && uv_hulls_apart(
                k,
                source,
                &self.interval(),
                trim,
                &trim.natural_interval(),
                tol2d,
            )
        {
            return Ok(EdgeuseHits {
                solutions: None,
                edge: eu.edge.edge,
                tol2d,
            });
        }
        let edge_curve = curve(geometry, eu.edge.curve)?;
        let hits_within = |tol2d: f64| -> Result<(usize, SolutionArray<Side>)> {
            let mut solutions = source.global_curve_intersect(
                k,
                &self.interval(),
                trim,
                &trim.natural_interval(),
                tol2d,
                &CurveIntersectOptions {
                    handles: [
                        Some(Side::Source(source.natural_interval())),
                        Some(Side::Target(trim.natural_interval())),
                    ],
                    ..CurveIntersectOptions::default()
                },
            )?;
            let found = solutions.len();
            if found > 0 {
                cull_or_refine_cci_in_3d(
                    k,
                    surface,
                    source,
                    &self.interval(),
                    edge_curve,
                    &eu.edge.interval,
                    tol3d,
                    &mut solutions,
                )?;
            }
            Ok((found, solutions))
        };
        let (found, mut solutions) = hits_within(tol2d)?;
        let met = found > 0;
        // (not upstream) `tol2d` is the tolerance along the trim curve. Where the surface is
        // longer across it (a cylinder's angle against its height), two curves that far apart in
        // UV are a run there and not in 3D: the cull drops the run, and with it a crossing inside
        // it. The crossing is found at the tolerance of the surface's longest direction, where
        // what is within it in UV is within it in 3D.
        if solutions.len() < found {
            let tight = tightest_tol_2d(k, tol3d, trim, surface)?;
            if tight > 0.0 && tight < tol2d {
                let (_, closer) = hits_within(tight)?;
                for hit in closer.as_slice() {
                    if !holds_hit(solutions.as_slice(), hit)? {
                        solutions.add(hit);
                    }
                }
            }
        }
        Ok(EdgeuseHits {
            solutions: met.then(|| {
                solutions
                    .as_slice()
                    .iter()
                    .map(|s| named(s, source_handle, trim_handle))
                    .collect()
            }),
            edge: eu.edge.edge,
            tol2d,
        })
    }
}

/// Not upstream: the smallest UV length `tol_3d` maps to in any direction at the ends and the
/// middle of the UV curve `trim` on `surface` (a cone's angle is longer at one end than the
/// other).
fn tightest_tol_2d(k: &Kernel, tol_3d: f64, trim: &Curve, surface: &Surface) -> Result<f64> {
    let interval = trim.natural_interval();
    let mut tightest = f64::INFINITY;
    for at in [0.0, 0.5, 1.0] {
        let p = trim.evaluate_point(k, interval.evaluate(at))?;
        let here = map_to_2d_dir(k, tol_3d, Point2::new(p.x, p.y), Vec2::ZERO, surface)?;
        tightest = min2(tightest, here);
    }
    Ok(xsect_tol3d(k, tightest))
}

/// Not upstream: whether one of `solutions` already holds `hit`: its start lies in that
/// solution's range on both curves, up to the solver's rounding.
fn holds_hit<O: SolutionObject>(solutions: &[Solution<O>], hit: &Solution<O>) -> Result<bool> {
    for s in solutions {
        let end = if s.solution_type == SolutionType::RangeOfValues {
            &s.end
        } else {
            &s.start
        };
        let mut held = true;
        for i in 0..2 {
            let (a, b, t) = (s.start.param(i)?, end.param(i)?, hit.start.param(i)?);
            held &= t >= min2(a, b) - EFF_ZERO_SQRT && t <= max2(a, b) + EFF_ZERO_SQRT;
        }
        if held {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Not upstream: the u and v ranges `(lo_u, lo_v, hi_u, hi_v)` of the certified hull box
/// of the 2D curve `curve` over `interval` (which holds every point of the curve there),
/// when the interval and every bound are finite and no larger than `1e140` (a 2D curve's
/// third coordinate is not read: rational 2D trims carry `NOZ = f64::MAX` there).
fn uv_hull(k: &Kernel, curve: &Curve, interval: &Extent1d) -> Option<[f64; 4]> {
    use crate::nurbs::math::NOW;
    if curve.dim() != 2 {
        return None;
    }
    let (t0, t1) = (interval.min(), interval.max());
    if !(t0.is_finite() && t1.is_finite() && t0 <= t1) {
        return None;
    }
    let mut lo_u = f64::INFINITY;
    let mut lo_v = f64::INFINITY;
    let mut hi_u = f64::NEG_INFINITY;
    let mut hi_v = f64::NEG_INFINITY;
    let mut add = |u: f64, v: f64| -> bool {
        if !(u.is_finite() && v.is_finite() && u.abs() <= 1e140 && v.abs() <= 1e140) {
            return false;
        }
        lo_u = lo_u.min(u);
        lo_v = lo_v.min(v);
        hi_u = hi_u.max(u);
        hi_v = hi_v.max(v);
        true
    };
    match curve.kind() {
        CurveKind::Line(_) => {
            for t in [t0, t1] {
                let p = curve.evaluate_point(k, t).ok()?;
                if !add(p.x, p.y) {
                    return None;
                }
            }
        }
        CurveKind::BSpline(c) => {
            let nurb = c.nurb.as_ref()?;
            let (c_lo, c_hi) = nurb.active_cpts_range(t0, t1)?;
            let active = nurb.cpts().get(c_lo..=c_hi)?;
            if active.is_empty() {
                return None;
            }
            for cp in active {
                let (u, v) = if cp.w == NOW {
                    (cp.x, cp.y)
                } else if cp.w > 0.0 && cp.w.is_finite() {
                    (cp.x / cp.w, cp.y / cp.w)
                } else {
                    return None;
                };
                if !add(u, v) {
                    return None;
                }
            }
        }
        _ => return None,
    }
    (lo_u <= hi_u && lo_v <= hi_v).then_some([lo_u, lo_v, hi_u, hi_v])
}

/// Not upstream: the margin past `tol` by which two UV boxes, or a UV point and a box, must
/// be apart for [`uv_far_from_curve`] and [`uv_hulls_apart`]: matches `boxes_apart`'s
/// conservative evaluation-rounding slack at the coordinates' scale and span. `None` for a
/// tolerance that is not finite, is negative or above `1e140`.
fn uv_apart_margin(tol: f64, span: f64, scale: f64) -> Option<f64> {
    if !(tol.is_finite() && (0.0..=1e140).contains(&tol)) {
        return None;
    }
    let pad = tol + 2.0e-6 * (1.0 + span + scale + tol);
    pad.is_finite().then_some(pad)
}

/// Not upstream: whether the UV point `point` lies, in u or in v, farther than `tol` (and
/// the margin of [`uv_apart_margin`]) from the certified hull of the 2D curve `curve` over
/// `interval`. Then every point of the curve, and every curve point a drop evaluates (inside
/// the hull up to rounding far below the margin), is farther than `tol` from it, so
/// `Curve::drop_point` with [`SolverOperation::Intersect`] at `tol` (which accepts only a
/// solution closer than `tol`) finds none. `false` whenever this is not shown (no finite
/// hull, a point or tolerance that is not finite).
fn uv_far_from_curve(
    k: &Kernel,
    curve: &Curve,
    interval: &Extent1d,
    point: Point3,
    tol: f64,
) -> bool {
    if !(point.x.is_finite()
        && point.y.is_finite()
        && point.x.abs() <= 1e140
        && point.y.abs() <= 1e140)
    {
        return false;
    }
    let Some([lo_u, lo_v, hi_u, hi_v]) = uv_hull(k, curve, interval) else {
        return false;
    };
    let span = (hi_u - lo_u).max(hi_v - lo_v).max(0.0);
    let scale = [lo_u, lo_v, hi_u, hi_v, point.x, point.y]
        .iter()
        .fold(0.0_f64, |m, v| m.max(v.abs()));
    let Some(pad) = uv_apart_margin(tol, span, scale) else {
        return false;
    };
    lo_u - point.x > pad || point.x - hi_u > pad || lo_v - point.y > pad || point.y - hi_v > pad
}

/// Not upstream: whether the certified hulls of the 2D curves `a` over `a_interval` and `b`
/// over `b_interval` lie, in u or in v, farther apart than `tol` (and the margin of
/// [`uv_apart_margin`]). Then no point of one curve is within `tol` of a point of the
/// other, so their curve/curve intersection at `tol`, every solution of which pairs points
/// of the two curves within `tol`, finds none. `false` whenever this is not shown.
fn uv_hulls_apart(
    k: &Kernel,
    a: &Curve,
    a_interval: &Extent1d,
    b: &Curve,
    b_interval: &Extent1d,
    tol: f64,
) -> bool {
    let (Some([a_lo_u, a_lo_v, a_hi_u, a_hi_v]), Some([b_lo_u, b_lo_v, b_hi_u, b_hi_v])) =
        (uv_hull(k, a, a_interval), uv_hull(k, b, b_interval))
    else {
        return false;
    };
    let span = (a_hi_u - a_lo_u)
        .max(a_hi_v - a_lo_v)
        .max(b_hi_u - b_lo_u)
        .max(b_hi_v - b_lo_v)
        .max(0.0);
    let scale = [
        a_lo_u, a_lo_v, a_hi_u, a_hi_v, b_lo_u, b_lo_v, b_hi_u, b_hi_v,
    ]
    .iter()
    .fold(0.0_f64, |m, v| m.max(v.abs()));
    let Some(pad) = uv_apart_margin(tol, span, scale) else {
        return false;
    };
    b_lo_u - a_hi_u > pad || a_lo_u - b_hi_u > pad || b_lo_v - a_hi_v > pad || a_lo_v - b_hi_v > pad
}

/// The hits of one edge use's UV trim curve with the 2D source of `IntersectTSBound`
/// ([`CurveClassification::ts_bound_edgeuse_hits`]), for `sm_InsertSolutions`.
#[derive(Debug, Clone)]
pub struct EdgeuseHits<O> {
    /// The solutions, culled or refined in 3D and named by the source and the trim
    /// curve; `None` when the trim curve met nothing in 2D (nothing is inserted).
    /// When the 3D cull removes every hit the list is empty but still inserted, as
    /// upstream calls `sm_InsertSolutions` after the cull either way.
    solutions: Option<Vec<Solution<O>>>,
    /// The edge use's edge, the insertion's target.
    edge: O,
    /// The 2D intersection tolerance the solutions were found at.
    tol2d: f64,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::curve::line::{BoundedLineOptions, Line};
    use crate::intersect::point_class::ClassObjectKind;
    use crate::kernel::ContactReadings;
    use crate::math::Vec3;
    use crate::surface::plane::Plane;
    use crate::surface::surface_cache::p1::SurfaceCacheOptions;
    use crate::surface::volume::Volume;

    #[derive(Clone, Copy, Debug, PartialEq)]
    enum H {
        Source,
        Target,
        Edge,
    }
    impl ClassObject for H {
        fn class_kind(&self) -> ClassObjectKind {
            if *self == Self::Edge {
                ClassObjectKind::Edge
            } else {
                ClassObjectKind::Curve
            }
        }
    }
    struct Geometry {
        source: Curve,
        target: Curve,
    }
    impl ClassGeometry<H> for Geometry {
        fn topology_zone_tol_3d(&self, h: H) -> Option<f64> {
            (h == H::Edge).then_some(1e-6)
        }
        fn curve(&self, h: H) -> Option<&Curve> {
            match h {
                H::Source => Some(&self.source),
                H::Target => Some(&self.target),
                H::Edge => None,
            }
        }
        fn surface(&self, _: H) -> Option<&Surface> {
            None
        }
        fn volume(&self, _: H) -> Option<&Volume> {
            None
        }
        fn point(&self, _: H) -> Option<Point3> {
            None
        }
    }
    fn geometry() -> Geometry {
        let line = |a: Vec3, dir: Vec3| {
            Curve::from(Line::bounded(
                a,
                dir,
                &Extent1d::from_min_max(0., 1.),
                &BoundedLineOptions {
                    scale: 1.,
                    dim: 3,
                    ..Default::default()
                },
            ))
        };
        Geometry {
            source: line(Vec3::ZERO, Vec3::new(1., 0., 0.)),
            target: line(Vec3::new(0.5, -0.5, 2.1e-6), Vec3::new(0., 1., 0.)),
        }
    }
    fn classification(k: &Kernel) -> CurveClassification<H> {
        CurveClassification::with_curve_interval(k, H::Source, Extent1d::from_min_max(0., 1.), 1e-6)
    }
    #[test]
    fn face_gap_threshold_changes_the_intersection_tolerance() {
        let k = Kernel::default();
        let geometry = geometry();
        let surface = Surface::from(Plane::from_normal(Vec3::ZERO, Vec3::new(0., 0., 1.)));
        let mut edge = BoundaryEdge {
            edge: H::Edge,
            curve: H::Target,
            interval: Extent1d::from_min_max(0., 1.),
            face_gap: Some(2e-6),
            zone_tol_3d: 1e-6,
            seam: None,
        };
        let options = IntersectEdgesOptions {
            has_big_gaps: true,
            ..Default::default()
        };
        let mut cc = classification(&k);
        let original = cc.intervals().to_vec();
        cc.intersect_edges(&k, &geometry, &[edge], &surface, options)
            .unwrap();
        assert_eq!(cc.intervals(), original);
        edge.face_gap = Some(2.01e-6);
        let error = cc
            .intersect_edges(&k, &geometry, &[edge], &surface, options)
            .unwrap_err();
        assert!(
            matches!(
                error,
                SolidError::Unported {
                    upstream: "SmEdge::GetCurve",
                    unit: "topology.edge",
                }
            ),
            "{error:?}"
        );
        assert_eq!(cc.intervals(), original);
    }
    #[test]
    fn missing_trim_does_not_mean_lazy_creation_in_the_fallback() {
        let k = Kernel::default();
        let mut geometry = geometry();
        geometry.source = Curve::from(Line::bounded(
            Vec3::ZERO,
            Vec3::new(1., 0., 0.),
            &Extent1d::from_min_max(0., 1.),
            &BoundedLineOptions {
                dim: 2,
                ..Default::default()
            },
        ));
        let surface = Surface::from(Plane::from_normal(Vec3::ZERO, Vec3::new(0., 0., 1.)));
        let cache = TrimSrfCache::new(surface.clone(), SurfaceCacheOptions::default());
        let loops = [BoundaryLoop {
            vertices: Vec::new(),
            edges: vec![BoundaryEdgeuse {
                edgeuse: H::Edge,
                edge: BoundaryEdge {
                    edge: H::Edge,
                    curve: H::Target,
                    interval: Extent1d::from_min_max(0., 1.),
                    face_gap: None,
                    zone_tol_3d: 1e-6,
                    seam: None,
                },
                trim_curve: None,
            }],
        }];
        let mut cc = classification(&k);
        assert!(matches!(
            cc.intersect_ts_bound(
                &k,
                &geometry,
                &BoundaryFace {
                    surface: &surface,
                    loops: &loops,
                    cache: &cache,
                    cache_handle: &Some,
                },
                false
            ),
            Err(ref e) if e.intersect_failure()
                == Some(&IntersectFailure::EdgeuseWithoutTrimCurve)
                && e.sm_status() == Some(crate::error::SM_ERR_NULL_POINTER)
        ));
    }
    #[test]
    fn checked_drop_preserves_the_native_aliased_zero_guess() {
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::nurbs::math::{CPoint, NOW};
        use crate::nurbs::srf_basic::Surface as NlSurface;
        let k = Kernel::default();
        let net = (0..2)
            .map(|u| {
                (0..2)
                    .map(|v| CPoint::new(1e6 * f64::from(u), 1e6 * f64::from(v), 0., NOW))
                    .collect()
            })
            .collect();
        let knots = vec![0., 0., 1., 1.];
        let surface = Surface::from(BSplineSurface::from_nurb(
            NlSurface::new(net, 1, 1, knots.clone(), knots).unwrap(),
            false,
        ));
        let source = Curve::from(Line::from_points(
            Vec3::new(0.2, 0.5, 0.),
            Vec3::new(0.8, 0.5, 0.),
            2,
        ));
        let lift = lifted(&k, &source, &surface).unwrap();
        // Native aliased-call probes return these exact parameter/gap pairs.
        // Keeping the UV guess instead returns gap 0 for both points.
        for (u, parameter) in [
            (0.6315271935871615, 0.7192119893119358),
            (0.7485310025864422, 0.9142183376440705),
        ] {
            let found = checked_vertex_drop(
                &k,
                &lift,
                &Extent1d::from_min_max(0., 1.),
                Vec3::new(1e6 * u, 5e5, 0.),
                0.19999999999999998,
            )
            .unwrap();
            assert!(found.success);
            assert_eq!(found.parameter, parameter);
            assert_eq!(found.distance, 1.1641532182693481e-10);
        }
    }

    /// Handles of [`a_kept_source_cache_intersects_edges_as_fresh_caches`].
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum E {
        Source,
        Target(usize),
        Edge(usize),
    }
    impl ClassObject for E {
        fn class_kind(&self) -> ClassObjectKind {
            match self {
                Self::Edge(_) => ClassObjectKind::Edge,
                _ => ClassObjectKind::Curve,
            }
        }
    }
    struct Edges {
        source: Curve,
        targets: Vec<Curve>,
    }
    impl ClassGeometry<E> for Edges {
        fn topology_zone_tol_3d(&self, h: E) -> Option<f64> {
            matches!(h, E::Edge(_)).then_some(1e-6)
        }
        fn curve(&self, h: E) -> Option<&Curve> {
            match h {
                E::Source => Some(&self.source),
                E::Target(i) => self.targets.get(i),
                E::Edge(_) => None,
            }
        }
        fn surface(&self, _: E) -> Option<&Surface> {
            None
        }
        fn volume(&self, _: E) -> Option<&Volume> {
            None
        }
        fn point(&self, _: E) -> Option<Point3> {
            None
        }
    }

    impl ClassGeometryMut<E> for Edges {
        fn curve_mut(&mut self, h: E) -> Option<&mut Curve> {
            match h {
                E::Source => Some(&mut self.source),
                E::Target(i) => self.targets.get_mut(i),
                E::Edge(_) => None,
            }
        }
        fn topology_entity_mut(&mut self, _: E) -> Option<(&mut Brep, EntityRef)> {
            None
        }
    }

    /// The watch the mutable edge loop puts around the geometry for an insertion (#25640)
    /// hands every read on as it is and records nothing for it; it records a possible write
    /// for a mutable curve and for a mutable entity that is not a vertex (one it cannot
    /// resolve counted too, so a write is never missed), and for an edge curve set.
    #[test]
    fn the_write_watch_records_every_way_a_curve_could_be_written() {
        let line = |a: Vec3| {
            Curve::from(Line::bounded(
                a,
                Vec3::new(1., 0., 0.),
                &Extent1d::from_min_max(0., 1.),
                &BoundedLineOptions {
                    scale: 1.,
                    dim: 3,
                    ..Default::default()
                },
            ))
        };
        let mut geometry = Edges {
            source: line(Vec3::ZERO),
            targets: vec![line(Vec3::new(0., 1., 0.))],
        };
        let read = |g: &WriteWatch<'_, Edges>| {
            (
                g.curve(E::Source).is_some(),
                g.curve(E::Target(0)).is_some(),
                g.topology_zone_tol_3d(E::Edge(0)),
            )
        };
        let mut watched = WriteWatch {
            geometry: &mut geometry,
            wrote: false,
        };
        assert_eq!(read(&watched), (true, true, Some(1e-6)));
        assert!(!watched.wrote, "a read writes nothing");
        assert!(watched.curve_mut(E::Target(0)).is_some());
        assert!(watched.wrote, "a mutable curve");

        let mut watched = WriteWatch {
            geometry: &mut geometry,
            wrote: false,
        };
        assert!(watched.topology_entity_mut(E::Edge(0)).is_none());
        assert!(watched.wrote, "an entity it cannot resolve");

        let mut watched = WriteWatch {
            geometry: &mut geometry,
            wrote: false,
        };
        let _ = watched.set_filleting_edge_curve(E::Edge(0), line(Vec3::ZERO));
        assert!(watched.wrote, "an edge curve set");
    }

    /// The source curve's cache kept across the edges (and dropped after an edge with
    /// hits, as the edge loops do) gives the solutions of a fresh cache for each edge.
    #[test]
    fn a_kept_source_cache_intersects_edges_as_fresh_caches() {
        use crate::nurbs::b_spline_curve::BSplineCurve;
        use crate::nurbs::math::{CPoint, NOW};
        use crate::nurbs::nurbs_crv::allocate_nurb_curve;

        let k = Kernel::default();
        // a planar cubic B-spline (not analytic, so the intersection reads the caches)
        let pts = [[0.0, 0.0], [1.0, 2.0], [3.0, -1.0], [4.0, 1.0], [6.0, 0.0]];
        let mut nurb = allocate_nurb_curve(4, 3, 8).unwrap();
        for (d, s) in nurb.cpts_mut().iter_mut().zip(pts) {
            *d = CPoint::new(s[0], s[1], 0.0, NOW);
        }
        nurb.knots_mut()
            .copy_from_slice(&[0.0, 0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0, 1.0]);
        let source = Curve::from(BSplineCurve::from_nurb(nurb, 3, false));
        let line = |a: Vec3, dir: Vec3, len: f64| {
            Curve::from(Line::bounded(
                a,
                dir,
                &Extent1d::from_min_max(0., len),
                &BoundedLineOptions {
                    scale: 1.,
                    dim: 3,
                    ..Default::default()
                },
            ))
        };
        let up = Vec3::new(0., 1., 0.);
        // Misses inside `source`'s control-point box `[0, 6] x [-1, 2]` so certified
        // hull-box culling leaves them to the global solve and exercises cache reuse.
        let near_miss = |x: f64| line(Vec3::new(x, 1.9, 0.), Vec3::new(1., 0., 0.), 0.5);
        // A disjoint edge outside `source`'s hull box is culled without building a cache.
        let far = line(Vec3::new(-10., 20., 0.), Vec3::new(1., 0., 0.), 1.);
        // misses and crossings in turn: reuse after misses, a rebuild after each hit
        let targets = vec![
            far,
            near_miss(0.5),
            line(Vec3::new(1., -5., 0.), up, 10.),
            near_miss(2.0),
            near_miss(3.5),
            line(Vec3::new(2.5, -5., 0.), up, 10.),
            line(Vec3::new(4., -5., 0.), up, 10.),
            near_miss(4.5),
        ];
        let geometry = Edges { source, targets };
        let cc = CurveClassification::with_curve_interval(
            &k,
            E::Source,
            Extent1d::from_min_max(0., 1.),
            1e-6,
        );
        let source_zone = src_zone_tol_3d_of(&k, Some(&cc));
        let working = &geometry.source;
        let mut kept = None;
        let mut kept_support = OnceCell::new();
        let (mut hits, mut reused) = (0, 0);
        for (i, target) in geometry.targets.iter().enumerate() {
            let interval = target.natural_interval();
            let edge = BoundaryEdge {
                edge: E::Edge(i),
                curve: E::Target(i),
                interval,
                face_gap: None,
                zone_tol_3d: 1e-6,
                seam: None,
            };
            let solve = |cache: &mut Option<CurveCache<Side>>, support: &mut OnceCell<_>| {
                cc.edge_solutions(
                    &k,
                    &geometry,
                    working,
                    E::Source,
                    source_zone,
                    &edge,
                    IntersectEdgesOptions::default(),
                    cache,
                    support,
                    &mut OnceCell::new(),
                )
                .unwrap()
            };
            let fresh = solve(&mut None, &mut OnceCell::new());
            if kept.is_some() {
                reused += 1;
            }
            let with_kept = solve(&mut kept, &mut kept_support);
            if i == 0 {
                assert!(kept.is_none(), "disjoint edge must not build source cache");
            } else {
                assert!(kept.is_some(), "edge {i} inside hull should build cache");
            }
            assert_eq!(format!("{with_kept:?}"), format!("{fresh:?}"), "edge {i}");
            if !with_kept.0.is_empty() {
                hits += 1;
                kept = None;
                kept_support = OnceCell::new();
            }
        }
        assert_eq!(hits, 3);
        assert!(reused >= 3);
    }

    /// A circle of radius 10 resting on a line touches it at one point. The range the solve
    /// reports around the touch, where the two are within tolerance, becomes that point; a
    /// range along a parallel line as near as the tolerance allows, or around a line
    /// crossing it at a small angle, stays a range.
    #[test]
    fn a_tangential_touch_is_the_point_of_closest_approach() {
        use crate::curve::ellipse::Ellipse;
        use crate::geom::axis2_placement::Axis2Placement;
        use crate::math::det;
        let k = Kernel::default();
        let frame = Axis2Placement::new(
            Vec3::new(0., 10., 0.),
            Vec3::new(0., 1., 0.),
            Vec3::new(-1., 0., 0.),
        );
        let Ok(circle) = Ellipse::create_canonical_circle(&k, &frame, 10., None, None) else {
            panic!("a circle of radius 10");
        };
        let circle = Curve::from(circle);
        // The line from `a` along the unit `dir`, its parameter the distance from `a`.
        let line = |a: Vec3, dir: Vec3, length: f64| {
            Curve::from(Line::bounded(
                a,
                dir,
                &Extent1d::from_min_max(0., length),
                &BoundedLineOptions {
                    scale: 1.,
                    dim: 3,
                    ..Default::default()
                },
            ))
        };
        let range = |t: [f64; 2], u: [f64; 2]| {
            let mut s = Solution::<H>::new();
            s.solution_type = SolutionType::RangeOfValues;
            s.num_variables = 2;
            s.start.parameters[0] = t[0];
            s.start.parameters[1] = u[0];
            s.end.parameters[0] = t[1];
            s.end.parameters[1] = u[1];
            s
        };
        // The circle touches y = 0 at (0, 0, 0). The point at angle a from there is
        // (10 sin a, 10 (1 - cos a)): 2.0e-5 above the line at a = 0.002, 5.0e-6 at
        // a = -0.001. Its circle parameter is found by an exact drop, whatever the
        // circle's parameterisation.
        let tangent = line(Vec3::new(-5., 0., 0.), Vec3::new(1., 0., 0.), 10.);
        let span = Extent1d::from_min_max(0., 10.);
        let on_circle = |a: f64| {
            let p = Vec3::new(10. * det::sin(a), 10. * (1. - det::cos(a)), 0.);
            let dropped = circle
                .drop_point(
                    &k,
                    &circle.natural_interval(),
                    p,
                    None,
                    1e-12,
                    None,
                    SolverOperation::Minimize,
                )
                .unwrap();
            assert!(dropped.success);
            dropped.parameter
        };
        let (a, b) = (-0.001_f64, 0.002_f64);
        let mut s = range(
            [on_circle(a), on_circle(b)],
            [5. + 10. * det::sin(a), 5. + 10. * det::sin(b)],
        );
        collapse_tangent_touch(&k, &circle, &tangent, &span, 4e-5, &mut s).unwrap();
        assert_eq!(s.solution_type, SolutionType::SingleValue);
        let (t, u) = (s.start.parameters[0], s.start.parameters[1]);
        let touch = circle.evaluate_point(&k, t).unwrap();
        assert!(touch.length() < 1e-4, "touch at {touch:?}");
        assert!((u - 5.).abs() < 1e-4, "line parameter {u}");
        let gap = circle
            .evaluate_point(&k, t)
            .unwrap()
            .distance(tangent.evaluate_point(&k, u).unwrap());
        assert!(gap < 1e-9, "gap {gap}");
        // Two parallel lines 3e-5 apart overlap within the tolerance: no touch.
        let near = line(Vec3::new(-5., 3e-5, 0.), Vec3::new(1., 0., 0.), 10.);
        let mut s = range([2., 8.], [2., 8.]);
        let before = s;
        collapse_tangent_touch(&k, &near, &tangent, &span, 4e-5, &mut s).unwrap();
        assert_eq!(s, before);
        // A line crossing it at a small angle, 3e-5 off at the range's ends: it meets the
        // line, but crossing, not touching.
        let slope = 1e-5_f64;
        let length = 10. * (1. + slope * slope).sqrt();
        let crossing = line(
            Vec3::new(-5., -5. * slope, 0.),
            Vec3::new(10., 10. * slope, 0.) * (1. / length),
            length,
        );
        let mut s = range([2. * length / 10., 8. * length / 10.], [2., 8.]);
        let before = s;
        collapse_tangent_touch(&k, &crossing, &tangent, &span, 4e-5, &mut s).unwrap();
        assert_eq!(s, before);
        // A line just above the touch, at height h, cuts the circle twice, at
        // x = +-sqrt(20 h) (the circle's height there is x^2 / 20, to first order): two
        // crossings, not a touch, though the curves stay within the tolerance over the
        // whole range. The range runs to where the circle is 4e-5 above the line, at angle
        // a with 10 (1 - cos a) = h + 4e-5 either side. Between the crossings the line
        // cuts a lens of depth h, above the floor of a touch (4e-7) for every h here.
        for h in [5e-7_f64, 1e-6, 2e-6, 5e-6, 1e-5, 2e-5, 3.5e-5] {
            let secant = line(Vec3::new(-5., h, 0.), Vec3::new(1., 0., 0.), 10.);
            let a = det::acos(1. - (h + 4e-5) / 10.);
            let mut s = range(
                [on_circle(-a), on_circle(a)],
                [5. - 10. * det::sin(a), 5. + 10. * det::sin(a)],
            );
            let before = s;
            collapse_tangent_touch(&k, &circle, &secant, &span, 4e-5, &mut s).unwrap();
            assert_eq!(s, before, "a secant at height {h} collapsed to a point");
        }
        // Below the floor the lens is no deeper than a touch's own gap may be: the curves
        // stay within 2e-7 of each other between the crossings, and the range is a touch.
        let h = 2e-7_f64;
        let shallow = line(Vec3::new(-5., h, 0.), Vec3::new(1., 0., 0.), 10.);
        let a = det::acos(1. - (h + 4e-5) / 10.);
        let mut s = range(
            [on_circle(-a), on_circle(a)],
            [5. - 10. * det::sin(a), 5. + 10. * det::sin(a)],
        );
        collapse_tangent_touch(&k, &circle, &shallow, &span, 4e-5, &mut s).unwrap();
        assert_eq!(s.solution_type, SolutionType::SingleValue);
    }

    /// solidcraft#29806: a line whose whole piece lies within the sum of two tolerances of an
    /// edge (2e-5 for zones of 1e-5) crosses the edge when one end is on it and the other
    /// past the larger of the two, and runs along it when both ends are on it or both off.
    #[test]
    fn a_short_line_that_leaves_an_edge_crosses_it() {
        let mut k = Kernel::default();
        k.set_contact_readings(ContactReadings::default().crossing_short_lines());
        let segment = |a: Vec3, b: Vec3| {
            Curve::from(Line::create_line_segment(3, a, b, None).expect("a segment"))
        };
        let edge = segment(Vec3::new(-5., 0., 0.), Vec3::new(5., 0., 0.));
        let edge_span = edge.natural_interval();
        // the solution left of the range over a part of the line from (x0, y0, 0) to
        // (x1, y1, 0), with where it is on the line, as `k` reads it
        let solve_from = |k: &Kernel, [x0, y0]: [f64; 2], [x1, y1]: [f64; 2], part: f64| {
            let source = segment(Vec3::new(x0, y0, 0.), Vec3::new(x1, y1, 0.));
            let span = source.natural_interval();
            let mut s = Solution::<H>::new();
            s.solution_type = SolutionType::RangeOfValues;
            s.num_variables = 2;
            s.start.parameters[0] = span.min();
            s.end.parameters[0] = span.min() + (span.max() - span.min()) * part;
            let before = s;
            let zones = [1e-5; 2];
            crossing_of_a_short_line(k, &source, &span, &edge, &edge_span, zones, 2e-5, &mut s)
                .unwrap();
            if s == before {
                return None;
            }
            assert_eq!(s.solution_type, SolutionType::SingleValue);
            let at = source.evaluate_point(k, s.start.parameters[0]).unwrap();
            let on = edge.evaluate_point(k, s.start.parameters[1]).unwrap();
            assert!((at.distance(on) - s.start.solution_value).abs() < 1e-14);
            Some(at)
        };
        let solve = |y0: f64, x1: f64, y1: f64, part: f64| solve_from(&k, [0., y0], [x1, y1], part);
        let near = |p: Option<Vec3>, x: f64, y: f64| {
            p.is_some_and(|p| p.distance(Vec3::new(x, y, 0.)) < 1e-14)
        };
        // from the edge to 1.7e-5 off it: a crossing at its end on the edge
        assert!(near(solve(0., 1.2e-5, 1.7e-5, 1.), 0., 0.));
        // through the edge, from 5e-6 on one side to 1.5e-5 on the other: where they meet
        assert!(near(solve(-5e-6, 2e-5, 1.5e-5, 1.), 5e-6, 0.));
        // beside the edge at 1.5e-5: both ends off it, along it as before
        assert_eq!(solve(1.5e-5, 2e-5, 1.5e-5, 1.), None);
        // both ends within 1e-5: on it
        assert_eq!(solve(0., 1.2e-5, 9e-6, 1.), None);
        // longer than twice the sum: under 30 degrees to the edge, along it as before
        assert_eq!(solve(0., 5e-5, 1.7e-5, 1.), None);
        // a range over a part of the line only: the solve found where it leaves the edge
        assert_eq!(solve(0., 1.2e-5, 1.7e-5, 0.5), None);
        // past the edge's end at (5, 0): it meets the edge's line beyond the end, and comes
        // closest to the end 1e-6 past it and 2e-6 above
        let past = ([5. - 5e-6, 5e-6], [5. + 2.5e-5, -1e-5]);
        assert!(near(solve_from(&k, past.0, past.1, 1.), 5. + 1e-6, 2e-6));
        // unless short lines are to cross, it is along the edge, and that there was one is noted
        let usual = Kernel::default();
        assert_eq!(solve_from(&usual, [0., 0.], [1.2e-5, 9e-6], 1.), None);
        assert!(!usual.contact_readings().had_short_line());
        assert_eq!(solve_from(&usual, [0., 0.], [1.2e-5, 1.7e-5], 1.), None);
        assert!(usual.contact_readings().had_short_line());
    }

    /// #32800: when a curve's whole-curve reach is unbounded (e.g. a Viviani curve near-tangent
    /// at the equator), `edge_solutions` on a sphere's seam edge must still localize the crossing
    /// reach at `on_seam` so a curve passing `2e-5` past an orthogonal sphere pole does not
    /// register a spurious seam-edge contact, while a curve passing within `1e-5` does.
    #[test]
    fn seam_edge_solutions_localize_crossing_reach_near_sphere_pole() {
        use crate::intersect::curve_class::ClassificationInit;
        use crate::math::Point3;
        use crate::primitive::api_primitives::{create_cylinder, create_sphere};
        use crate::topology::{Brep, EdgeId, FaceId};

        #[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
        enum TestObj {
            Curve,
            EdgeCurve,
            SphereFace,
            CylFace,
            SeamEdge,
        }

        impl ClassObject for TestObj {
            fn class_kind(&self) -> ClassObjectKind {
                match self {
                    Self::Curve | Self::EdgeCurve => ClassObjectKind::Curve,
                    Self::SphereFace | Self::CylFace => ClassObjectKind::Face,
                    Self::SeamEdge => ClassObjectKind::Edge,
                }
            }
        }

        struct TwoBodyGeom<'a> {
            sphere: &'a Brep,
            sphere_face: FaceId,
            seam_edge: EdgeId,
            cyl: &'a Brep,
            cyl_face: FaceId,
            source: &'a Curve,
        }

        impl ClassGeometry<TestObj> for TwoBodyGeom<'_> {
            fn curve(&self, handle: TestObj) -> Option<&Curve> {
                match handle {
                    TestObj::Curve => Some(self.source),
                    TestObj::EdgeCurve => self.sphere.edge(self.seam_edge).ok()?.curve.as_ref(),
                    _ => None,
                }
            }
            fn surface(&self, _handle: TestObj) -> Option<&Surface> {
                None
            }
            fn volume(&self, _handle: TestObj) -> Option<&Volume> {
                None
            }
            fn point(&self, _handle: TestObj) -> Option<Point3> {
                None
            }
            fn topology_entity(&self, handle: TestObj) -> Option<(&Brep, EntityRef)> {
                match handle {
                    TestObj::SphereFace => Some((self.sphere, EntityRef::Face(self.sphere_face))),
                    TestObj::CylFace => Some((self.cyl, EntityRef::Face(self.cyl_face))),
                    TestObj::SeamEdge => Some((self.sphere, EntityRef::Edge(self.seam_edge))),
                    _ => None,
                }
            }
            fn topology_handle(&self, _entity: EntityRef) -> Option<TestObj> {
                None
            }
        }

        let mut k = Kernel::default();
        let sphere = create_sphere(&mut k, Point3::ZERO, 10_000.0).unwrap();
        let sphere_face = sphere.faces().ids().next().unwrap();
        let seam_edge = sphere.edges().ids().next().unwrap();
        let cyl = create_cylinder(
            &mut k,
            Point3::new(4999.99998, 0.0, -15_000.0),
            5000.0,
            30_000.0,
        )
        .unwrap();
        let cyl_face = cyl
            .faces()
            .ids()
            .find(|&f| {
                !matches!(
                    cyl.face(f).unwrap().surface.as_ref().map(Surface::kind),
                    Some(crate::surface::surface::p2::SurfaceKind::Plane(_))
                )
            })
            .unwrap();
        let edge_ivl = sphere.edge(seam_edge).unwrap().interval;
        let edge_zone = sphere.edge(seam_edge).unwrap().tolerance;
        let boundary_edge = BoundaryEdge {
            edge: TestObj::SeamEdge,
            curve: TestObj::EdgeCurve,
            interval: edge_ivl,
            zone_tol_3d: edge_zone,
            face_gap: None,
            seam: Some([None, None]),
        };

        for (x_off, expect_hit) in [(-2.0e-5_f64, false), (-5.0e-6_f64, true)] {
            let source = Curve::from(Line::from_points(
                Point3::new(x_off, -1.0, -10_000.0),
                Point3::new(x_off, 1.0, -10_000.0),
                3,
            ));
            let geom = TwoBodyGeom {
                sphere: &sphere,
                sphere_face,
                seam_edge,
                cyl: &cyl,
                cyl_face,
                source: &source,
            };
            let init = ClassificationInit {
                curve: Some(TestObj::Curve),
                interval: source.natural_interval(),
                uv_curve: None,
                src_zone_tol_3d: 1.0e-5,
                opt_data_size: 0,
                is_curve_owned: false,
                is_curve_current: true,
                surface1: None,
                surface2: None,
                uv_curve2: None,
                ti: None,
            };
            let mut cc = CurveClassification::with_curve(&k, &init).unwrap();
            cc.set_face(Some(TestObj::SphereFace));
            cc.set_tangency_partner(Some(TestObj::CylFace));
            cc.set_source_reach(SourceReach::Unbounded);

            let mut cache = None;
            let mut support = OnceCell::new();
            let mut hull = OnceCell::new();
            let (sols, _) = cc
                .edge_solutions(
                    &k,
                    &geom,
                    &source,
                    TestObj::Curve,
                    1.0e-5,
                    &boundary_edge,
                    IntersectEdgesOptions::default(),
                    &mut cache,
                    &mut support,
                    &mut hull,
                )
                .unwrap();
            assert_eq!(
                !sols.is_empty(),
                expect_hit,
                "x_off={x_off}: expected hit={expect_hit}, got {} solution(s)",
                sols.len()
            );
        }
    }

    #[test]
    fn uv_hull_and_apart_pruning_handle_rational_arcs_boundaries_and_non_finite() {
        use crate::nurbs::b_spline_curve::BSplineCurve;
        use crate::nurbs::crv_basic::Curve as NlCurve;
        use crate::nurbs::math::{CPoint, NOZ};

        let k = Kernel::default();
        let iso = Curve::from(
            BSplineCurve::create_line_segment(
                2,
                Point3::new(0.5, 0.0, 0.0),
                Point3::new(0.5, 10.0, 0.0),
            )
            .unwrap(),
        );
        let iso_ivl = iso.natural_interval();

        // Rational degree-2 2D quarter-circle arc with `NOZ = f64::MAX` in z and weight < 1:
        // `uv_hull` must succeed without overflowing `NOZ / w`.
        let w = std::f64::consts::FRAC_1_SQRT_2;
        let arc_nl = NlCurve::new(
            vec![
                CPoint::new(5.0, 2.0, NOZ, 1.0),
                CPoint::new(5.0 * w, 3.0 * w, NOZ, w),
                CPoint::new(4.0, 3.0, NOZ, 1.0),
            ],
            2,
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        )
        .unwrap();
        let arc = Curve::from(BSplineCurve::from_nurb(arc_nl, 2, false));
        let arc_ivl = arc.natural_interval();
        assert_eq!(uv_hull(&k, &arc, &arc_ivl), Some([4.0, 2.0, 5.0, 3.0]));
        assert!(uv_hulls_apart(&k, &iso, &iso_ivl, &arc, &arc_ivl, 1e-4));
        assert!(!uv_hulls_apart(&k, &iso, &iso_ivl, &arc, &arc_ivl, 3.5));

        // Near-boundary point and non-finite / negative / huge tolerances never falsely prune.
        assert!(uv_far_from_curve(
            &k,
            &iso,
            &iso_ivl,
            Point3::new(2.0, 5.0, 0.0),
            1e-4
        ));
        assert!(!uv_far_from_curve(
            &k,
            &iso,
            &iso_ivl,
            Point3::new(0.5 + 1e-4, 5.0, 0.0),
            1e-4
        ));
        for bad_tol in [-1.0, f64::NAN, f64::INFINITY, 1e200] {
            assert!(!uv_far_from_curve(
                &k,
                &iso,
                &iso_ivl,
                Point3::new(100.0, 5.0, 0.0),
                bad_tol
            ));
            assert!(!uv_hulls_apart(&k, &iso, &iso_ivl, &arc, &arc_ivl, bad_tol));
        }
        assert!(!uv_far_from_curve(
            &k,
            &iso,
            &iso_ivl,
            Point3::new(f64::NAN, 5.0, 0.0),
            1e-4
        ));
        // Uninitialized / inverted interval (`Extent1d::new()`) returns None -> conservative false.
        let empty = Extent1d::new();
        assert_eq!(uv_hull(&k, &iso, &empty), None);
        assert!(!uv_far_from_curve(
            &k,
            &iso,
            &empty,
            Point3::new(100.0, 5.0, 0.0),
            1e-4
        ));
    }

    /// A flat patch 2500 mm wide across its u from 0 to 1 and as long as its v, as an imported
    /// cylinder is far longer a unit of its angle than of its height. A trim curve leans from
    /// u = 0.5016 to 0.4984 (4 mm each way) while it climbs from v = 10 to 20, across the upright
    /// line at u = 0.5, which it meets at v = 15, its middle by symmetry. In UV the two are nowhere
    /// farther apart than the tolerance along the trim curve (over 0.002, a height), so they are a
    /// run there, which 3D refuses at 4 mm: the crossing inside the run is still found, once. A
    /// trim curve that stays 0.0016 beside the line meets it nowhere.
    #[test]
    fn a_crossing_inside_a_run_the_3d_cull_refuses_is_found() {
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::nurbs::math::{CPoint, NOW};
        use crate::nurbs::srf_basic::Surface as NlSurface;

        struct OnPatch {
            source: Curve,
            trim: Curve,
            edge: Curve,
        }
        impl ClassGeometry<H> for OnPatch {
            fn topology_zone_tol_3d(&self, h: H) -> Option<f64> {
                (h == H::Edge).then_some(2e-3)
            }
            fn curve(&self, h: H) -> Option<&Curve> {
                Some(match h {
                    H::Source => &self.source,
                    H::Target => &self.trim,
                    H::Edge => &self.edge,
                })
            }
            fn surface(&self, _: H) -> Option<&Surface> {
                None
            }
            fn volume(&self, _: H) -> Option<&Volume> {
                None
            }
            fn point(&self, _: H) -> Option<Point3> {
                None
            }
        }

        let k = Kernel::default();
        let net = [0.0, 2500.0]
            .map(|x| [0.0, 40.0].map(|y| CPoint::new(x, y, 0.0, NOW)).to_vec())
            .to_vec();
        let (across, up) = (vec![0.0, 0.0, 1.0, 1.0], vec![0.0, 0.0, 40.0, 40.0]);
        let surface = Surface::from(BSplineSurface::from_nurb(
            NlSurface::new(net, 1, 1, across, up).unwrap(),
            false,
        ));
        let line = |a: [f64; 2], b: [f64; 2]| {
            Curve::from(Line::from_points(
                Vec3::new(a[0], a[1], 0.0),
                Vec3::new(b[0], b[1], 0.0),
                2,
            ))
        };
        let crossings = |from: f64, to: f64| -> Vec<Point3> {
            let u = 0.5;
            let source = line([u, 0.0], [u, 40.0]);
            let trim = line([u + from, 10.0], [u + to, 20.0]);
            let edge = lifted(&k, &trim, &surface).unwrap();
            let interval = edge.natural_interval();
            let span = source.natural_interval();
            let geometry = OnPatch { source, trim, edge };
            let cc = CurveClassification::with_curve_interval(&k, H::Source, span, 2e-3);
            let edgeuse = BoundaryEdgeuse {
                edgeuse: H::Edge,
                edge: BoundaryEdge {
                    edge: H::Edge,
                    curve: H::Edge,
                    interval,
                    face_gap: None,
                    zone_tol_3d: 2e-3,
                    seam: None,
                },
                trim_curve: Some(H::Target),
            };
            let hits = cc
                .ts_bound_edgeuse_hits(&k, &geometry, &surface, edgeuse, true)
                .unwrap();
            assert!(hits.tol2d > 0.0016, "no run in UV at {}", hits.tol2d);
            hits.solutions
                .unwrap_or_default()
                .iter()
                .map(|s| {
                    assert_eq!(s.solution_type, SolutionType::SingleValue);
                    let at = s.start.parameters[0];
                    geometry.source.evaluate_point(&k, at).unwrap()
                })
                .collect()
        };
        let leaning = crossings(0.0016, -0.0016);
        assert_eq!(leaning.len(), 1, "{leaning:?}");
        assert!((leaning[0].y - 15.0).abs() < 1e-6, "{leaning:?}");
        assert_eq!(crossings(0.0016, 0.0016), Vec::new());
    }
}
