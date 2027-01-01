//! The fillet intersector (`SmFilletIntersector`): the advanced surface intersector
//! tracing the intersection of the two offset surfaces of a fillet solver (the fillet
//! centre line), stepping through the solver's own Newton solves and flushing the
//! traced points into the centre line, the two rail curves, their UV curves and the
//! fillet surface.
//!
//! Upstream: `source/SMLib/src/SmFilletIntersector.cpp`,
//! `source/SMLib/inc/SmFilletIntersector.h`.
//!
//! | Rust                                                    | Upstream                                        |
//! |---------------------------------------------------------|-------------------------------------------------|
//! | [`FilletIntersector`], [`FilletIntersector::new`]       | `SmFilletIntersector`, its constructor          |
//! | `Drop` (implicit)                                       | `~SmFilletIntersector`                          |
//! | [`FilletIntersector::compute_point_values`]             | `ComputePointValues`                            |
//! | [`FilletIntersector::compute_point_values_delta`]       | `ComputePointValuesDelta`                       |
//! | [`FilletIntersector::test_span_accuracy`]               | `TestSpanAccuracy`                              |
//! | [`FilletIntersector::compute_next_point`]               | `ComputeNextPoint`                              |
//! | [`flush_crv`]                                           | `sm_FlushCrv` (static)                          |
//! | [`find_guess_mid_tsect_pnt`]                            | `sm_FindGuessMidTsectPnt` (static)              |
//! | [`FilletIntersector::flush_curve`]                      | `FlushCurve`                                    |
//! | [`FilletIntersector::evaluate_law_point`]               | `EvaluateLawPoint`                              |
//! | [`FilletIntersector::do_point_intersection`], [`FilletIntersector::do_law_intersection`], [`FilletDispatch`] | `DoPointIntersection`, `DoLawIntersection` (inherited) run on `*this` |
//! | [`FilletIntersector::curr_fillet_geom`], [`FilletIntersector::curr_fillet_touch_boundary`], [`FilletIntersector::is_curr_fillet_touch_boundary`], [`FilletIntersector::self_intersect`] | `GetCurrFilletGeom`, `GetCurrFilletTouchBoundary`, `IsCurrFilletTouchBoundary`, `GetSelfIntersect` |
//! | [`FilletIntersector::set_self_intersect`]               | `SetSelfIntersect`                              |
//! | [`FilletIntersector::is_kind_of`], [`TYPE`]             | `IsKindOf`, `SmFilletIntersector_TYPE`          |
//! | [`FilletSolverOps`], [`StepSolve`] (CO-PORTED interface) | the `SmFilletSolver` virtuals and members these methods call |
//! | `FilletSolverOps for ConstantRadiusAssistedFs`          | delegates to the `SmFilletSolver` base of unit `blend.fillet_solver_p1`: `ComputeSurfaceValues`, `ComputeUVVectors`, `SetSurfacesToZeroOffset`, `ReloadSurfaceOffsets`, `SetStatus`, `GetLastFilletGeom`, `GetSelfIntersectionHandler`, `GetFilletSurfaceGenerator`, `m_pFSG->CreateSurface` |
//! | [`FilStatus`] (re-export of `blend.fillet_geom_p1`'s)   | `SmFilStatus`                                   |
//! | [`HandlingAlgorithmType`] (CO-PORTED)                   | `SmHandlingAlgorithmType`                       |
//! | `one_sided_tangents` (private)                          | `sm_OneSidedTangents` (the fork's 6eecf04)      |
//!
//! Deviations:
//! - **Solver.** Upstream holds the solver by reference (`m_rFilletSolver`); here every
//!   method that uses it takes it as an argument (`solver: &mut S`), so a solver can
//!   own the surfaces it hands the intersector. `GetFilletSolver` is dropped. The
//!   solver is any [`FilletSolverOps`]: the trait gathers the `SmFilletSolver`
//!   virtuals and members (and the `SmFilletGeom` and self-intersection handler calls
//!   reached through it) that this file calls. The methods of the base
//!   `SmFilletSolver` (unit `blend.fillet_solver_p1`) are required; the defaults of
//!   the others return [`SolidError::Unported`], tagged with the unit owning each
//!   upstream symbol, so the solver units implement them as they are ported. The
//!   implementation for the co-ported [`ConstantRadiusAssistedFs`] delegates to the
//!   base [`FilletSolver`] (`m_dSavedOffsets` is the base's, uninitialised upstream,
//!   starts at `0`). The fillet geometry pointer (`SmFilletGeom*`, unit
//!   `blend.fillet_geom_p1`) is the solver's handle type
//!   [`FilletSolverOps::FilletGeom`] (a [`FilletGeomId`] of the executive's pseudo
//!   B-rep for that solver); `m_pCurrFilletGeom` is an `Option` of it. The writes
//!   `FlushCurve` makes to the geometry, its rails and their mate edge uses go to
//!   the pseudo B-rep ([`FilletBrep`]) its caller passes (upstream reaches it through
//!   the geometry pointer).
//! - **Flush outcome (not upstream, tangency-labs/solidcraft#16686).** `FlushCurve`
//!   notes what it did to its fillet geometry in [`FlushOutcome`], which the solver's
//!   trace reads after each pass ([`FilletIntersector::take_flush_outcome`]): `made`
//!   once it saved the surface, centre line and rails, `unmade` on any error exit
//!   (where upstream leaves the geometry without curves, or partly written, and only
//!   notes a skinning or smoothing failure in the solver's status).
//! - **Virtual overrides.** `ComputeNextPoint`, `FlushCurve`, `ComputePointValues`,
//!   `ComputePointValuesDelta`, `EvaluateLawPoint` and `TestSpanAccuracy` are
//!   inherent methods here that take the solver; [`FilletDispatch`] implements the
//!   base drivers' hook trait (`intersect::surface_intersector::p4::IntersectorVirtuals`)
//!   with them, so [`FilletIntersector::do_point_intersection`] and
//!   [`FilletIntersector::do_law_intersection`] run the base drivers on the overrides.
//!   A driver run directly on a [`FilletIntersector`]'s `base` calls the basic
//!   intersector's versions.
//! - **Surfaces.** Upstream every caller builds `SmFilletIntersector` over the
//!   solver's own `SmOffsetSurface`s, so `SetSurfacesToZeroOffset` changes the
//!   intersector's `m_cpSurface` too (the span tests and `ComputeNextPoint` rely on
//!   it). Here the intersector borrows its two [`Surface`]s; zeroing the solver's
//!   offsets does not change them. A solver must therefore hand the intersector the
//!   surfaces it means to be evaluated (or a solver-backed surface accessor must be
//!   added); the difftest builds both sides over plain base surfaces, so the
//!   offset-surface configuration is not compared here.
//! - **Context.** `m_cpContext = rFilletSolver.GetContext()` is dropped (no contexts).
//! - **Points.** As in the base intersector (`intersect.surface_intersector_p1..p4`),
//!   the points of `ComputeNextPoint` and `TestSpanAccuracy` are arena ids
//!   ([`TsectId`]); `ComputePointValues`, `ComputePointValuesDelta` take the points by
//!   reference. `FlushCurve`'s new mid-span points are owned locally (upstream
//!   allocates and deletes them).
//! - **Outputs.** Out-params become return values ([`NextPoint`], [`SpanAccuracy`],
//!   the curve parameter and UV points of `EvaluateLawPoint`). `FlushCurve` appends
//!   to the `rCurveTypes` and `rDeviations` of a [`TsectCurves`] (its curve arrays
//!   are unused upstream too).
//! - **Statuses.** `StepSolve`'s status is turned into "no answer" as upstream; its
//!   clip and boundary flags (an out-param of [`FilletSolverOps::step_solve`]) keep
//!   whatever it set before failing, and its in/out step size is honoured.
//!   Statuses upstream ignores are ignored, except [`SolidError::Unported`], which
//!   always propagates.
//! - **Curves on surfaces.** Span tests map Hermite UV curves through [`CrvOnSurf`]
//!   on an exact evaluation copy of the concrete [`Surface`]. Plane and offset
//!   overrides are retained; a surface of revolution evaluates as its B-spline
//!   base, as upstream.
//! - **Dead code.** Step 11 of `FlushCurve` (the self-intersection blending) is
//!   guarded by the constant `bTempTrySelfIntHandler = FALSE` and never runs; it is
//!   not ported.
//! - **Skin between stations.** (not upstream, #15256) Upstream accepts a span on its
//!   rails alone, so a skin of balls' touch circles is unbounded between stations.
//!   Where the solver's surface is the exact touch circles of balls whose radius varies
//!   ([`FilletSolverOps::skins_varying_balls`]), `FlushCurve` holds the built skin to the
//!   tolerance over every span (`skin_splits`): nine samples of the span's middle
//!   iso-curve against the solved middle section's envelope steer, and a span they pass
//!   is kept only on a proved bound over its whole rectangle of the skin against the
//!   interpolated ball family `R` through the solved sections about it (`skin_bound`,
//!   Bernstein enclosures with their rounding; with "Certify geometry" off the samples alone
//!   keep it), not against the round's true balls; a span
//!   over the tolerance, or not proved, takes its middle section as a station, and the
//!   skin is built again. That `R` is the round's true family between its solved sections
//!   is argued, not bounded, and the kept span is not marked certified: a peak or kink of
//!   the radius law strictly inside a span, narrower than about a quarter of it, is not
//!   seen (radius corners are found only at stations). The certified forms are #15657 (the
//!   round as its definition) and #16446 (interval Newton on the section equations). The geometry builder of steps 5b to 10 is
//!   `build_flush_geometry`, step 5 `equalise_spans` and step 5a `solve_mid_point`; the
//!   pieces a round whose law has corners keeps are handed to the solver once, for the
//!   final skin ([`FilletSolverOps::keep_law_corner_pieces`]).
//! - **A ride's contact lines.** (not upstream, #45191) Where a ball of one radius rides an edge up
//!   to a point ([`FilletSolverOps::refines_ride`]), `FlushCurve` adds stations where the built
//!   centre line or a contact line leaves the section solved between two stations
//!   (`refine_ride`). It keeps the nearest build and refuses nothing: whether the edge holds the
//!   balls is judged afterwards, as without it (`fillet_solver::p5::edge_ride`).
//! - **Loops.** `FlushCurve`'s span equalisation stops once the knot count exceeds
//!   three times its start, as upstream; each pass at most doubles it. The skin's
//!   stations are added in at most `SKIN_ROUNDS` rounds and to at most
//!   `SKIN_STATION_FACTOR` times the stations the curve starts with; past either, or at a
//!   round after the first that leaves some span unmeasured, the round is refused. No
//!   recursion.
//! - **Not ported.** `Dump` and the `SM_DEBUG_CODE` drawing blocks; `SM_ASSERT`s.

mod skin_bound;
pub(crate) use skin_bound::round_within_radius;

use crate::blend::fillet_custom_solver::{offset_evaluate_1st, ConstantRadiusAssistedFs};
use crate::blend::fillet_geom::p1::{set_rail_curve, FilletBrep, FilletGeomId};
use crate::blend::fillet_solver::p1::{compute_uv_vectors, FilletSolver};
use crate::blend::fillet_solver::p3::StepSolveOutcome;
use crate::blend::fillet_standard_solver::p1::FilletLaw;
use crate::blend::law_corners::LawCornerPieces;
use crate::curve::crv_on_surf::CrvOnSurf;
use crate::curve::curve::p3::PointSolveOptions;
use crate::curve::curve::Curve;
use crate::curve::hermite_curve::HermiteCurve;
use crate::error::blend::{BlendFailure, SolverFailure, TraceFailure};
use crate::error::Failure;
use crate::error::{ignored, Result, SolidError};
use crate::geom::certified::above;
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::geom::geom_utility::p1::line_closest_point;
use crate::geom::global_solver::SolverOperation;
use crate::geom::solution_array::SolutionObject;
use crate::geom::vector2d::{Point2, Vec2};
use crate::geom::vector3d::{sqrt, Point3, Vec3};
use crate::intersect::adv_surface_intersector::AdvSurfaceIntersector;
use crate::intersect::surface_intersector::p1::{
    IntersectionPointType, SpanAccuracy, SrfIndex, SurfaceIntersector, TsectId, TsectPnt,
};
use crate::intersect::surface_intersector::p2::TsectCurves;
use crate::intersect::surface_intersector::p3::NextPoint;
use crate::intersect::surface_intersector::p4::{
    do_law_intersection_with, do_point_intersection_with, IntersectionCurve, IntersectorVirtuals,
    LawIntersectionOptions, PointIntersectionOptions,
};
use crate::kernel::Kernel;
use crate::math::det;
use crate::math::{max2, max4, min2, EFF_ZERO, EFF_ZERO_SQ};
use crate::nurbs::b_spline_curve::{BSplineCurve, BSplineCurveForm, CanonicalData, KnotType};
use crate::nurbs::math::gamma;
use crate::offset::construction::bernstein::Binomials;
use crate::query::distance_bound::BezierPatches;
use crate::surface::surface::p2::{drop_vectors, TsectCurveType};
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::{edge, EdgeId};
use skin_bound::{Ball, BallFamily, SpanProofs};

const OP_VALUES: &str = "blend::fillet_intersector::FilletIntersector::compute_point_values";
const OP_DELTA: &str = "blend::fillet_intersector::FilletIntersector::compute_point_values_delta";
const OP_SPAN: &str = "blend::fillet_intersector::FilletIntersector::test_span_accuracy";
const OP_NEXT: &str = "blend::fillet_intersector::FilletIntersector::compute_next_point";
const OP_FLUSH: &str = "blend::fillet_intersector::FilletIntersector::flush_curve";
/// `SOLV_BASE_TYPE`.
const SOLV_BASE_TYPE: i64 = 19000;

/// `SmFilletIntersector_TYPE` (`SOLV_BASE_TYPE + 52`).
pub const TYPE: i64 = SOLV_BASE_TYPE + 52;

/// `NUM_TEST_POINTS` of the span tests.
const NUM_TEST_POINTS: usize = 5;

/// `dParamsToTest` of the span tests.
const PARAMS_TO_TEST: [f64; NUM_TEST_POINTS] = [0.5, 0.17, 0.83, 0.33, 0.67];

/// The two surfaces, in upstream index order.
const SRFS: [SrfIndex; 2] = [SrfIndex::First, SrfIndex::Second];

/// The most rounds in which `FlushCurve` adds stations where a skin of balls' touch
/// circles is farther than the tolerance from them (#15256). Between stations the skin
/// is a cubic interpolant, whose distance from the balls falls about sixteenfold each
/// time a span is halved: the farthest measured, 10.2 times the tolerance, needs one
/// round, and six reach a skin `16^6` times the tolerance off. A round after the first
/// whose worst distance is infinite (some span's section not placed on the skin) ends the
/// refinement before that (#27335): the stations added did not place it, and the next
/// rounds only add more of them.
const SKIN_ROUNDS: usize = 6;

/// The most stations a curve's skin may take, as a multiple of the stations it starts
/// with (#15256): each round at most doubles them, and the span equalisation after it
/// at most triples them again.
const SKIN_STATION_FACTOR: usize = 64;

/// A span the skin check splits (#15256): its index, the parameter of its new station and
/// the solver's section there.
type SkinSplit = (usize, f64, TsectPnt);

/// The middle sections the skin check solved on one curve (#15482), by their spans' two
/// stations ([`mid_key`]): a span kept in one round is measured again against the next
/// round's skin, from the same section.
type MidSections = std::collections::HashMap<[u64; 8], TsectPnt>;

/// A span's key in [`MidSections`]: its stations' parameters and 3D points, by their bits.
/// Stations are never edited once placed (the rounds and the span equalisation only insert),
/// so the key names the span, and the section the solver found from them.
fn mid_key(a: &TsectPnt, b: &TsectPnt) -> [u64; 8] {
    let bits = |x: f64| if x == 0.0 { 0 } else { x.to_bits() };
    let (pa, pb) = (a.crv_pos(), b.crv_pos());
    [
        bits(a.curve_parameter),
        bits(pa.x),
        bits(pa.y),
        bits(pa.z),
        bits(b.curve_parameter),
        bits(pb.x),
        bits(pb.y),
        bits(pb.z),
    ]
}

/// What the skin check finds (#15256): the spans it splits, the largest distance it
/// measured (infinite where a span's section could not be placed on the skin), and where it
/// last computed a value that is not finite (a distance, or the balls' rate or speed).
#[derive(Debug, Default)]
struct SkinCheck {
    splits: Vec<SkinSplit>,
    worst: f64,
    not_finite_at: Option<f64>,
    /// The spans, by their indices, that no finite distance was found for.
    unmeasured: Vec<usize>,
}

/// The shares of the skin's section where `FlushCurve` measures it against the balls
/// (#15256): both rails and seven points between.
const SKIN_SHARES: [f64; 9] = [0.0, 0.125, 0.25, 0.375, 0.5, 0.625, 0.75, 0.875, 1.0];

/// What steps 5b to 10 of `FlushCurve` build from its stations: the fillet geometry
/// they go to, the centre line, the rails and their UV curves, the fillet surface and
/// the pieces a round whose law has corners keeps.
struct FlushGeometry<G> {
    fillet_geom: G,
    center_line: BSplineCurve,
    curve1: BSplineCurve,
    curve2: BSplineCurve,
    uv1: BSplineCurve,
    uv2: BSplineCurve,
    fillet_surface: Option<Surface>,
    kept: Option<LawCornerPieces>,
}

/// How near a ride's round runs to its balls between stations ([`FilletIntersector::ride_splits`]).
#[derive(Default)]
struct RideCheck {
    /// The spans to split.
    splits: Vec<SkinSplit>,
    /// The largest distance measured.
    worst: f64,
    /// The spans not measured.
    unmeasured: usize,
}

/// A ride's round on one set of stations, with the deviations and curve types its build recorded.
struct RideBuild<G> {
    built: FlushGeometry<G>,
    deviations: Vec<f64>,
    curve_types: Vec<TsectCurveType>,
}

/// The balls' envelope to first order at a section (#15256): the ball (centre `c`,
/// radius `r`) and, where its centre moves, the unit direction `a` of the centre line
/// and the cosine and sine of the angle between `a` and the envelope's normal along the
/// touch circle, `cos = -r' / |c'|`. The envelope of the balls `|x - c - c' t| = r + r' t`
/// is the cone tangent to the true envelope along the whole touch circle.
#[derive(Debug, Clone, Copy)]
struct EnvelopeCone {
    c: Point3,
    r: f64,
    axis: Option<(Vec3, f64, f64)>,
}

impl EnvelopeCone {
    /// The cone at the section with centre `cent` moving at `cent_d`, and rail points
    /// `p1`, `p2` moving at `d1`, `d2`, all along the trace: `r` is the mean distance from
    /// the centre to the rail points and `r'` its rate, read off the rails as
    /// `CircularCrossSectionFsg::create_surface_from_curves_of_balls` reads it.
    ///
    /// # Errors
    ///
    /// [`BlendFailure::BallsNest`] where the radius changes at least as fast as the centre
    /// moves (`|r'| >= |c'|`): each ball holds the next, so the balls have no envelope there;
    /// [`BlendFailure::SkinMeasureNotFinite`] where a radius, the rate or the speed is not
    /// finite. `s` is the section's parameter along the trace, for the record.
    fn at_section(
        s: f64,
        cent: Point3,
        cent_d: Vec3,
        [(p1, d1), (p2, d2)]: [(Point3, Vec3); 2],
    ) -> Result<Self> {
        let v1 = p1 - cent;
        let v2 = p2 - cent;
        let r1 = v1.length();
        let r2 = v2.length();
        let r = 0.5 * (r1 + r2);
        let speed = cent_d.length();
        // (in the section's own frame: the speed against the radius, each radius against
        // the centre's size)
        let size = 1.0 + cent.x.abs().max(cent.y.abs()).max(cent.z.abs());
        if speed <= EFF_ZERO * (1.0 + r) || r1 <= EFF_ZERO * size || r2 <= EFF_ZERO * size {
            return Ok(Self {
                c: cent,
                r,
                axis: None,
            });
        }
        let rate = 0.5 * (v1.dot(d1 - cent_d) / r1 + v2.dot(d2 - cent_d) / r2);
        if !(r1.is_finite() && r2.is_finite() && speed.is_finite() && rate.is_finite()) {
            return Err(SolidError::blend(
                OP_FLUSH,
                BlendFailure::SkinMeasureNotFinite { s },
            ));
        }
        let cos = -rate / speed;
        let sin_sq = 1.0 - cos * cos;
        // (refused within the rounding of `sin^2`: each of the rate's terms
        // `v.(d - c') / |v|` is at most `|d - c'|` and carries `gamma_16` of it, the speed
        // and the quotient `gamma_8` of `cos`, and `1 - cos^2` `gamma_2`; NaN refuses too)
        let rate_err = gamma(16) * ((d1 - cent_d).length() + (d2 - cent_d).length());
        let cos_err = rate_err / speed + gamma(8) * cos.abs();
        let sin_sq_err = cos_err * (2.0 * cos.abs() + cos_err) + gamma(2);
        if !above(sin_sq, sin_sq_err) {
            return Err(SolidError::blend(
                OP_FLUSH,
                BlendFailure::BallsNest {
                    s,
                    rate: rate.abs(),
                    speed,
                },
            ));
        }
        Ok(Self {
            c: cent,
            r,
            axis: Some((cent_d / speed, cos, sqrt(sin_sq))),
        })
    }

    /// The point of the section's touch circle (centre `c + r cos a`, radius `r sin`,
    /// square to `a`) nearest `x`'s direction about its axis: `x` projected onto the
    /// circle. Without a moving centre, `x` projected onto the ball.
    fn touch_circle_point_near(&self, x: Point3) -> Point3 {
        // the circle's centre and radius, and the plane `x` is dropped into
        let (o, radius, axis) = match self.axis {
            Some((a, cos, sin)) => (self.c + a * (self.r * cos), self.r * sin, Some(a)),
            None => (self.c, self.r, None),
        };
        let q = x - o;
        let w = axis.map_or(q, |a| q - a * q.dot(a));
        let len = w.length();
        if len > EFF_ZERO {
            o + w * (radius / len)
        } else {
            x
        }
    }

    /// The signed distance from `x` to the cone (positive outside the balls), in closed
    /// form: `min_t |x - c - c' t| - r - r' t = rho sin + h cos - r`, `h` the height of
    /// `x` along the centre line from `c` and `rho` its distance from the line; without
    /// a moving centre, the distance to the ball. It is the distance to the balls'
    /// envelope on the touch circle, and departs from it only to second order in the
    /// distance from the circle along the trace.
    fn distance(&self, x: Point3) -> f64 {
        let p = x - self.c;
        match self.axis {
            Some((a, cos, sin)) => {
                let h = p.dot(a);
                let rho = (p - a * h).length();
                rho * sin + h * cos - self.r
            }
            None => p.length() - self.r,
        }
    }
}

/// The rails' points on the faces at a section and their rates along the trace, with the
/// solver's offsets at zero.
///
/// # Errors
///
/// Those of the rails' evaluations.
fn section_rails<S: FilletSolverOps>(
    solver: &mut S,
    k: &Kernel,
    p: &TsectPnt,
) -> Result<[(Point3, Vec3); 2]> {
    let mut rails = [(Point3::ZERO, Vec3::ZERO); 2];
    for ((rail, s), slot) in SRFS.into_iter().enumerate().zip(rails.iter_mut()) {
        let uv_d = p.uv_deriv(s);
        let (pnt, du, dv) = solver.rail_surface_evaluate_1st_derivatives(k, rail, p.uv_pos(s))?;
        *slot = (pnt, du * uv_d.x + dv * uv_d.y);
    }
    Ok(rails)
}

/// The parameter of `curve`'s point nearest `point` about `guess`, and its distance; `None` where
/// the solve finds none.
///
/// # Errors
///
/// Those of the solve and the evaluation.
fn nearest_on(k: &Kernel, curve: &Curve, point: Point3, guess: f64) -> Result<Option<(f64, f64)>> {
    let (found, nearest) = curve.local_point_solve::<()>(
        k,
        &curve.natural_interval(),
        SolverOperation::Minimize,
        point,
        &PointSolveOptions::default(),
        guess,
    )?;
    if !found {
        return Ok(None);
    }
    let at = nearest.start.param(0)?;
    Ok(Some((at, (curve.evaluate_point(k, at)? - point).length())))
}

/// `step` of a refinement that may end without it (#45191): `None` where it was refused, with the
/// error in the log of tries under `path`, as the caller's result does not carry it.
///
/// # Errors
///
/// Those that are not about the geometry and no fallback may hide
/// ([`SolidError::is_unported_or_cancelled`], [`SolidError::is_port_failure`]).
fn unless_refused<T>(path: &'static str, step: Result<T>) -> Result<Option<T>> {
    match step {
        Ok(made) => Ok(Some(made)),
        Err(e) if e.is_port_failure() || e.is_unported_or_cancelled() => Err(e),
        Err(e) => {
            solidcore_kernel::attempts::begin(path).failed(&e);
            Ok(None)
        }
    }
}

/// A section's ball (#15256): its centre `c`, the mean distance from it to the rails' points
/// (as [`EnvelopeCone::at_section`] reads a section's radius), at the skin's parameter `at`.
fn section_ball(c: Point3, [(p1, _), (p2, _)]: [(Point3, Vec3); 2], at: f64) -> Ball {
    Ball {
        c,
        r: 0.5 * ((p1 - c).length() + (p2 - c).length()),
        at,
    }
}

// ---- co-ported enums ------------------------------------------------------------------------

/// The filleting status `SmFilStatus` is unit `blend.fillet_geom_p1`'s
/// [`FilStatus`] (one type per class).
pub use crate::blend::fillet_geom::p1::FilStatus;

/// What a self-intersection handler does with self-intersecting fillets
/// (`SmHandlingAlgorithmType`, CO-PORTED from unit `blend.fillet_solver_p1`);
/// discriminants are the upstream values.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HandlingAlgorithmType {
    /// `SM_HA_UNKNOWN`.
    Unknown = 0,
    /// `SM_HA_SMOOTHING`: smooth out the self intersections.
    Smoothing = 1,
    /// `SM_HA_BLENDING`: insert a blending patch.
    Blending = 2,
}

// ---- the solver interface -------------------------------------------------------------------

/// The flags `SmFilletSolver::StepSolve` returns besides the next point.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct StepSolve {
    /// `rbFoundAnswer`: the Newton solve found the next point.
    pub found_answer: bool,
    /// `rbClipped`: the step was shortened to keep the point in both domains.
    pub clipped: bool,
    /// `rbBoundaryHit`: the step leaves a domain.
    pub boundary_hit: bool,
}

/// The fillet solver as `SmFilletIntersector` uses it (`SmFilletSolver& m_rFilletSolver`
/// and the objects reached through it): an interface CO-PORTED for units
/// `blend.fillet_solver_p1` to `_p4`, `blend.fillet_geom_p1` and the fillet surface
/// generators. Every default method returns [`SolidError::Unported`] tagged with the
/// unit owning the upstream symbol; a solver overrides what is ported.
pub trait FilletSolverOps {
    /// The fillet geometry handle (`SmFilletGeom*`, unit `blend.fillet_geom_p1`).
    type FilletGeom: Clone + core::fmt::Debug;

    /// `ComputePointValues(aUVValues, crUVDomain1, crUVDomain2, dCurveTraceDirection,
    /// rTsectPnt, pOptPreviousPnt)`: the point, derivatives and type of the
    /// intersection point at the rail UV points.
    ///
    /// # Errors
    ///
    /// The solver's failure. A non-virtual `SmFilletSolver` member (unit
    /// `blend.fillet_solver_p4`), so there is no default: a solver over the
    /// `SmFilletSolver` base implements it with [`FilletSolver::compute_point_values`].
    #[allow(clippy::too_many_arguments)]
    fn compute_point_values(
        &mut self,
        k: &Kernel,
        uv_values: [Point2; 2],
        uv_domain1: &Extent2d,
        uv_domain2: &Extent2d,
        curve_trace_direction: f64,
        point: &mut TsectPnt,
        previous: Option<&TsectPnt>,
    ) -> Result<()>;

    /// `ComputeSurfaceValues(aUVValues, rTsectPnt)`: the surface and curve point and
    /// derivative values at the rail UV points.
    ///
    /// # Errors
    ///
    /// The solver's failure.
    fn compute_surface_values(
        &mut self,
        k: &Kernel,
        uv_values: [Point2; 2],
        point: &mut TsectPnt,
    ) -> Result<()>;

    /// `ComputeUVVectors(rTsectPnt)` (non-virtual): the UV tangents of the point
    /// ([`crate::blend::fillet_solver::p1::compute_uv_vectors`]).
    ///
    /// # Errors
    ///
    /// The solver's failure.
    fn compute_uv_vectors(&mut self, k: &Kernel, point: &mut TsectPnt) -> Result<()>;

    /// `StepSolve(rTsectPnt, rdStep, crUVDomain1, crUVDomain2, rbFoundAnswer,
    /// rbClipped, rbBoundaryHit, rNextTSP)`: the UV points of the next point, written
    /// to `next`. `step_size` is in/out (`double& rdStep`): a clipped step is
    /// rescaled to the point found. The flags are written to `flags` as upstream
    /// writes them, so they keep what was set before a failure.
    ///
    /// # Errors
    ///
    /// The solver's failure (`FilletSolver::step_solve`, unit `blend.fillet_solver_p3`).
    #[allow(clippy::too_many_arguments)]
    fn step_solve(
        &mut self,
        k: &Kernel,
        point: &TsectPnt,
        step_size: &mut f64,
        uv_domain1: &Extent2d,
        uv_domain2: &Extent2d,
        flags: &mut StepSolve,
        next: &mut TsectPnt,
    ) -> Result<()>;

    /// `PointOnPlaneSolve(crPlaneOrig, crPlaneNormal, crUVDomain1, crUVDomain2, crUV1,
    /// crUV2, rbFoundSolution, rTsectPnt)`: the fillet point on the plane near the
    /// guesses, written to `point`; the result is `rbFoundSolution`.
    ///
    /// # Errors
    ///
    /// The solver's failure. A virtual: each implementer dispatches it on its own
    /// class (the base `SmFilletSolver::PointOnPlaneSolve` is
    /// [`crate::blend::fillet_solver::p1::FilletSolver::point_on_plane_solve`]).
    #[allow(clippy::too_many_arguments)]
    fn point_on_plane_solve(
        &mut self,
        k: &Kernel,
        plane_origin: Point3,
        plane_normal: Vec3,
        uv_domain1: &Extent2d,
        uv_domain2: &Extent2d,
        uv1: Point2,
        uv2: Point2,
        point: &mut TsectPnt,
    ) -> Result<bool>;

    /// `SetSurfacesToZeroOffset()`: saves the offsets of the solver's offset surfaces
    /// and sets them to zero (`void` upstream).
    ///
    /// # Errors
    ///
    /// The solver's failure.
    fn set_surfaces_to_zero_offset(&mut self) -> Result<()>;

    /// `ReloadSurfaceOffsets()`: restores the saved offsets (`void` upstream).
    ///
    /// # Errors
    ///
    /// The solver's failure.
    fn reload_surface_offsets(&mut self) -> Result<()>;

    /// `OffsetRadiiCanChange()`: whether the solver's offsets change along the trace
    /// (a virtual: `TRUE` for the `SmFilletSolver` base and the variable radius solver,
    /// `FALSE` for the constant radius solvers). Read by the span check of a variable
    /// round (WR-646).
    ///
    /// # Errors
    ///
    /// The solver's failure.
    fn offset_radii_can_change(&self) -> Result<bool>;

    /// Whether this solver evaluates a variable-radius law (`VariableRadiusFs`).
    /// Returns `false` for constant-radius, constant-distance, and surface-surface solvers so
    /// variable-radius extension pinch guards provably skip non-variable solvers.
    fn has_variable_radius_law(&self) -> bool {
        false
    }

    /// The solver's offset radius at `point`, when its offsets vary along the trace.
    ///
    /// # Errors
    ///
    /// The solver's failure.
    fn offset_radius_at(&mut self, _point: &TsectPnt) -> Result<Option<f64>> {
        Ok(None)
    }

    /// The radius the picked edge's own law asks for at `point`; `None` for a solver
    /// without an edge law, such as a corner's.
    ///
    /// # Errors
    ///
    /// The law's failure.
    fn edge_law_radius_at(&mut self, _point: &TsectPnt) -> Result<Option<f64>> {
        Ok(None)
    }

    /// Minimum radius allowed on a curved-support extension at `point`, if capped above
    /// tolerance.
    ///
    /// # Errors
    ///
    /// The solver's failure.
    fn extension_radius_floor(&mut self, _point: &TsectPnt) -> Result<Option<f64>> {
        Ok(None)
    }

    /// `GetRadiusCornerParameters(rParams)` (virtual, the fork's 6eecf04): the parameters
    /// on the filleted edge where the radius has a corner, ascending. None by default.
    ///
    /// # Errors
    ///
    /// The solver's failure.
    fn radius_corner_parameters(&mut self) -> Result<Vec<f64>> {
        Ok(Vec::new())
    }

    /// Not upstream: whether the trace's ends are cut back to what the round needs of them
    /// ([`within_reach`], [`uncrowded`]): the solver's law was read off its edge
    /// (`FilletLaw::measured`).
    fn cuts_ends_back(&mut self) -> bool {
        false
    }

    /// `IsAtRadiusCorner(crTsectPnt)` (virtual, the fork's 6eecf04): whether the point lies
    /// where the radius has a corner. `false` by default.
    fn is_at_radius_corner(&mut self, _point: &TsectPnt) -> bool {
        false
    }

    /// `GetRadiusParameter(crTsectPnt, rdParam)` (virtual, the fork's 6eecf04): the point's
    /// edge parameter, `None` where the solver has no radius corners (the default).
    fn radius_parameter(&mut self, _point: &TsectPnt) -> Option<f64> {
        None
    }

    /// The unextended contact surface, when the solver owns one.
    fn rail_base_surface(&self, _rail: usize) -> Option<&Surface> {
        None
    }

    /// `GetSurface(rail)->Evaluate1stDerivatives(uv, TRUE, TRUE, ..)`: the point and
    /// first partials of the rail's offset surface.
    ///
    /// # Errors
    ///
    /// The evaluation's failure.
    fn rail_surface_evaluate_1st_derivatives(
        &mut self,
        k: &Kernel,
        rail: usize,
        uv: Point2,
    ) -> Result<(Point3, Vec3, Vec3)>;

    /// `SetStatus(eStatus)`.
    ///
    /// # Errors
    ///
    /// The solver's failure.
    fn set_status(&mut self, status: FilStatus) -> Result<()>;

    /// `GetLastFilletGeom()`.
    ///
    /// # Errors
    ///
    /// The solver's failure (no fillet geometry).
    fn last_fillet_geom(&self) -> Result<Self::FilletGeom>;

    /// `GetSelfIntersectionHandler()` and its `GetAlgorithmType()`: `None` without a
    /// handler.
    ///
    /// # Errors
    ///
    /// The solver's failure (no executive to hold a handler);
    /// [`SolidError::Unported`] until the executive is ported.
    fn self_intersection_handler(&self) -> Result<Option<HandlingAlgorithmType>>;

    /// The handler's `SmoothOutIntersection(pFilletGeom, r3DCurves, rUVCurves1,
    /// rUVCurves2)`: joins the new curves to the fillet geometry's previous section
    /// (stored in `pseudo`).
    ///
    /// # Errors
    ///
    /// The handler's failure.
    fn smooth_out_intersection(
        &mut self,
        k: &Kernel,
        pseudo: &mut FilletBrep,
        geom: &Self::FilletGeom,
        curves_3d: &mut Vec<BSplineCurve>,
        uv_curves1: &mut Vec<BSplineCurve>,
        uv_curves2: &mut Vec<BSplineCurve>,
    ) -> Result<()>;

    /// Whether the solver has a fillet surface generator (`m_pFSG != NULL`).
    ///
    /// # Errors
    ///
    /// The solver's failure.
    fn has_surface_generator(&self) -> Result<bool>;

    /// `m_pFSG->CreateSurface(*this, pCenterLine, pCurve1, pCurve2, sPnts, pSur[0],
    /// pUV1, pSur[1], pUV2, pFilletSurface)`: the fillet surface (the generator may
    /// change the curves in place), and the pieces a round whose law has corners keeps
    /// (the fork's `AddLawCornerPieces`), which `FlushCurve` hands to
    /// [`Self::keep_law_corner_pieces`] once its stations are final.
    ///
    /// # Errors
    ///
    /// The generator's failure; [`SolidError::Unported`] for a generator of an
    /// unported unit.
    #[allow(clippy::too_many_arguments)]
    fn create_fillet_surface(
        &mut self,
        k: &Kernel,
        center_line: &mut BSplineCurve,
        curve1: &mut BSplineCurve,
        curve2: &mut BSplineCurve,
        points: &[TsectPnt],
        uv1: &mut BSplineCurve,
        uv2: &mut BSplineCurve,
    ) -> Result<(Option<Surface>, Option<LawCornerPieces>)>;

    /// `rFilletSolver.AddLawCornerPieces(..)` (the fork's 7babe17): keeps the pieces of
    /// the round [`Self::create_fillet_surface`] built.
    ///
    /// # Errors
    ///
    /// The solver's failure.
    fn keep_law_corner_pieces(&mut self, pieces: LawCornerPieces) -> Result<()>;

    /// Whether the fillet surface is the exact touch circles of balls whose radius varies
    /// along the round, skinned between the stations (#15256): a circular generator with
    /// exact, unmirrored arcs, for a solver whose ball changes its radius
    /// ([`FilletSolverType::ball_radius_varies`]). `FlushCurve` then holds the skin, not
    /// only the rails, to the tolerance.
    ///
    /// # Errors
    ///
    /// The solver's failure.
    fn skins_varying_balls(&self) -> Result<bool>;

    /// (not upstream, #45191) Whether the ball keeps its radius and rides an edge up to a point,
    /// on the touch circles [`FilletSolverOps::skins_varying_balls`] asks for. Its contact with
    /// the face opposite turns quickly where the ride starts, so `FlushCurve` then adds stations
    /// where the round's lines leave the balls between two of them.
    ///
    /// # Errors
    ///
    /// The solver's failure.
    fn refines_ride(&self) -> Result<bool> {
        Ok(false)
    }

    /// `pFilletGeom->SetFilletSurface(pFilletSurface)` (after deleting the old one); the
    /// geometry is stored in `pseudo`.
    ///
    /// # Errors
    ///
    /// The geometry lookup's.
    fn set_fillet_surface(
        &mut self,
        pseudo: &mut FilletBrep,
        geom: &Self::FilletGeom,
        surface: Option<Surface>,
    ) -> Result<()>;

    /// `pFilletGeom->m_pCenterLineCurve = pCenterLine` (after deleting the old one).
    ///
    /// # Errors
    ///
    /// The geometry lookup's.
    fn set_center_line_curve(
        &mut self,
        pseudo: &mut FilletBrep,
        geom: &Self::FilletGeom,
        center_line: BSplineCurve,
    ) -> Result<()>;

    /// `pRail = pFilletGeom->GetRail(rail); pRail->SetCurve(curve, TRUE);
    /// curve->SetOwner(pRail); pRail->SetInterval(curve->GetNaturalInterval())`.
    ///
    /// # Errors
    ///
    /// The geometry lookup's; [`SolidError::InvalidInput`] for a geometry without
    /// that rail (upstream dereferences `NULL`).
    fn set_rail_curve(
        &mut self,
        pseudo: &mut FilletBrep,
        geom: &Self::FilletGeom,
        rail: usize,
        curve: BSplineCurve,
    ) -> Result<()>;

    /// `pRail->GetPrimaryEdgeuse()->GetMate()->SetUVCurve(uv, TRUE);
    /// uv->SetOwner(mate)` for the rail `rail` of the geometry.
    ///
    /// # Errors
    ///
    /// The geometry lookup's; [`SolidError::InvalidInput`] for a missing rail,
    /// primary edge use or mate (upstream dereferences `NULL`).
    fn set_rail_mate_uv_curve(
        &mut self,
        pseudo: &mut FilletBrep,
        geom: &Self::FilletGeom,
        rail: usize,
        uv_curve: BSplineCurve,
    ) -> Result<()>;
}

/// The `SmFilletSolver` members `SmFilletIntersector` reaches through the
/// co-ported constant-radius solver, delegated to the base ([`FilletSolver`], unit
/// `blend.fillet_solver_p1`). The fillet geometry handle is a [`FilletGeomId`] of the
/// pseudo B-rep the geometry writes go to (`blend.fillet_geom_p1`).
impl FilletSolverOps for ConstantRadiusAssistedFs {
    type FilletGeom = FilletGeomId;

    fn compute_point_values(
        &mut self,
        k: &Kernel,
        uv_values: [Point2; 2],
        uv_domain1: &Extent2d,
        uv_domain2: &Extent2d,
        curve_trace_direction: f64,
        point: &mut TsectPnt,
        previous: Option<&TsectPnt>,
    ) -> Result<()> {
        // non-virtual in the base (unit blend.fillet_solver_p4); it dispatches on this
        // solver's virtuals (SetupOffsetValues, ..), so the solver itself is passed
        FilletSolver::compute_point_values(
            self,
            k,
            uv_values,
            uv_domain1,
            uv_domain2,
            curve_trace_direction,
            point,
            previous,
        )
    }

    fn compute_surface_values(
        &mut self,
        k: &Kernel,
        uv_values: [Point2; 2],
        point: &mut TsectPnt,
    ) -> Result<()> {
        // non-virtual in the base; it calls the virtual SetupOffsetValues, which
        // SmConstantRadiusFS overrides (blend.fillet_standard_solver_p1)
        FilletSolver::compute_surface_values(k, self, uv_values, point)
    }

    fn set_surfaces_to_zero_offset(&mut self) -> Result<()> {
        self.solver.set_surfaces_to_zero_offset()
    }

    fn reload_surface_offsets(&mut self) -> Result<()> {
        self.solver.reload_surface_offsets()
    }

    fn offset_radii_can_change(&self) -> Result<bool> {
        // SmConstantRadiusFS::OffsetRadiiCanChange
        Ok(ConstantRadiusAssistedFs::offset_radii_can_change(self))
    }

    fn compute_uv_vectors(&mut self, _k: &Kernel, point: &mut TsectPnt) -> Result<()> {
        // SmFilletSolver::ComputeUVVectors reads only the intersection point
        compute_uv_vectors(point)
    }

    /// `SmConstantRadiusAssistedFS::PointOnPlaneSolve` (unit
    /// `blend.fillet_standard_solver_p2`). The intersector holds no B-rep: a solver with
    /// edge uses fails in `LoadInitialValues` ([`SolidError::InvalidInput`]).
    fn point_on_plane_solve(
        &mut self,
        k: &Kernel,
        plane_origin: Point3,
        plane_normal: Vec3,
        uv_domain1: &Extent2d,
        uv_domain2: &Extent2d,
        uv1: Point2,
        uv2: Point2,
        point: &mut TsectPnt,
    ) -> Result<bool> {
        crate::blend::fillet_standard_solver::p2::point_on_plane_solve(
            self,
            k,
            None,
            plane_origin,
            plane_normal,
            uv_domain1,
            uv_domain2,
            uv1,
            uv2,
            point,
        )
    }

    fn step_solve(
        &mut self,
        k: &Kernel,
        point: &TsectPnt,
        step_size: &mut f64,
        uv_domain1: &Extent2d,
        uv_domain2: &Extent2d,
        flags: &mut StepSolve,
        next: &mut TsectPnt,
    ) -> Result<()> {
        // non-virtual in the base; it dispatches on this solver's virtuals
        // (GetSolverType, LoadInitialValues, ...), so the solver itself is passed. The
        // flags are copied back on an error too: upstream sets them in place.
        let mut out = StepSolveOutcome::default();
        let r = FilletSolver::step_solve(
            self, k, None, point, step_size, uv_domain1, uv_domain2, next, &mut out,
        );
        flags.found_answer = out.found_good_point;
        flags.clipped = out.clipped;
        flags.boundary_hit = out.boundary_hit;
        r
    }

    fn set_status(&mut self, status: FilStatus) -> Result<()> {
        self.solver.set_status(status);
        Ok(())
    }

    fn last_fillet_geom(&self) -> Result<FilletGeomId> {
        self.solver.last_fillet_geom()
    }

    fn self_intersection_handler(&self) -> Result<Option<HandlingAlgorithmType>> {
        // the handler is the executive's member: the base reports the missing
        // executive (a NULL dereference upstream)
        self.solver.self_intersection_handler()
    }

    fn smooth_out_intersection(
        &mut self,
        k: &Kernel,
        pseudo: &mut FilletBrep,
        geom: &FilletGeomId,
        curves_3d: &mut Vec<BSplineCurve>,
        uv_curves1: &mut Vec<BSplineCurve>,
        uv_curves2: &mut Vec<BSplineCurve>,
    ) -> Result<()> {
        // FlushCurve calls this only after `self_intersection_handler` found the
        // executive's smoothing handler (without an executive that read has already
        // failed: a NULL dereference upstream), and the only smoothing handler is
        // SmMakeCurveBlendSIH: run its SmoothOutIntersection on this solver
        let handler = self.solver.executive_curve_blend_sih.ok_or_else(|| {
            SolidError::invalid_input(OP_FLUSH, "no smoothing self-intersection handler")
        })?;
        handler.smooth_out_intersection(self, k, pseudo, *geom, curves_3d, uv_curves1, uv_curves2)
    }

    fn has_surface_generator(&self) -> Result<bool> {
        // GetFilletSurfaceGenerator() != NULL
        Ok(self.solver.fillet_surface_generator().is_some())
    }

    fn create_fillet_surface(
        &mut self,
        k: &Kernel,
        center_line: &mut BSplineCurve,
        curve1: &mut BSplineCurve,
        curve2: &mut BSplineCurve,
        points: &[TsectPnt],
        uv1: &mut BSplineCurve,
        uv2: &mut BSplineCurve,
    ) -> Result<(Option<Surface>, Option<LawCornerPieces>)> {
        // the virtual m_pFSG->CreateSurface(*this, pCenterLine, pCurve1, pCurve2,
        // sPnts, pSur[0], pUV1, pSur[1], pUV2, ..): the base's generator (SM_ERR for
        // the base class); it reads the solver's tolerance and GetSolverType()
        // (SM_FS_CONST_RADIUS_ASSISTED); pSur[i] = GetSurface(i), passed as copies
        let approx_tol_3d = self.solver.this_approx_tol_3d();
        let sur0 = Surface::from(self.surface(0)?.surface.clone());
        let sur1 = Surface::from(self.surface(1)?.surface.clone());
        // FlushCurve asks only after has_surface_generator, but the solver and this trait
        // method are pub: a solver built by from_parts has no generator
        let generator = self.solver.fillet_surface_generator_mut().ok_or_else(|| {
            SolidError::blend_trace(
                "blend::fillet_intersector::create_fillet_surface",
                TraceFailure::SurfaceGeneratorMissing,
            )
        })?;
        generator
            .create_surface_replacing_uv(
                k,
                approx_tol_3d,
                crate::blend::fillet_solver::p1::FilletSolverType::ConstRadiusAssisted,
                Some(center_line),
                curve1,
                curve2,
                points,
                [&sur0, &sur1],
                [uv1, uv2],
                None,
            )
            .map(|(surface, kept)| (Some(surface), kept))
    }

    fn keep_law_corner_pieces(&mut self, pieces: LawCornerPieces) -> Result<()> {
        self.solver.law_corner_pieces.push(pieces);
        Ok(())
    }

    fn skins_varying_balls(&self) -> Result<bool> {
        // a constant radius solver's ball keeps its radius
        Ok(false)
    }

    fn rail_base_surface(&self, rail: usize) -> Option<&Surface> {
        self.surface(rail)
            .ok()
            .map(crate::blend::fillet_custom_solver::OffsetSurface::base_surface)
    }

    fn rail_surface_evaluate_1st_derivatives(
        &mut self,
        k: &Kernel,
        rail: usize,
        uv: Point2,
    ) -> Result<(Point3, Vec3, Vec3)> {
        offset_evaluate_1st(k, self.surface_mut(rail)?, uv)
    }

    fn set_fillet_surface(
        &mut self,
        pseudo: &mut FilletBrep,
        geom: &FilletGeomId,
        surface: Option<Surface>,
    ) -> Result<()> {
        pseudo.geom_mut(*geom)?.set_fillet_surface(surface);
        Ok(())
    }

    fn set_center_line_curve(
        &mut self,
        pseudo: &mut FilletBrep,
        geom: &FilletGeomId,
        center_line: BSplineCurve,
    ) -> Result<()> {
        pseudo.geom_mut(*geom)?.center_line_curve = Some(Curve::from(center_line));
        Ok(())
    }

    fn set_rail_curve(
        &mut self,
        pseudo: &mut FilletBrep,
        geom: &FilletGeomId,
        rail: usize,
        curve: BSplineCurve,
    ) -> Result<()> {
        let rail_edge = geom_rail(pseudo, *geom, rail)?;
        let interval = curve.natural_interval();
        // SetCurve(curve, TRUE): the old curve is deleted and the change notification
        // clears the edge uses' UV trim curves and cached gaps; SetOwner is identity
        set_rail_curve(pseudo.brep_mut(), rail_edge, Curve::from(curve))?;
        edge::set_interval(pseudo.brep_mut(), rail_edge, &interval)
    }

    fn set_rail_mate_uv_curve(
        &mut self,
        pseudo: &mut FilletBrep,
        geom: &FilletGeomId,
        rail: usize,
        uv_curve: BSplineCurve,
    ) -> Result<()> {
        let rail_edge = geom_rail(pseudo, *geom, rail)?;
        let prim = eu1::primary_edgeuse(pseudo.brep(), rail_edge)?
            .ok_or_else(|| SolidError::invalid_input(OP_FLUSH, "rail without edge use"))?;
        let mate = eu1::mate(pseudo.brep(), prim)?
            .ok_or_else(|| SolidError::invalid_input(OP_FLUSH, "rail edge use without mate"))?;
        pseudo.set_edgeuse_uv_curve(mate, Some(Curve::from(uv_curve)), true, true)
    }
}

/// The solver members `SmMakeCurveBlendSIH::SmoothOutIntersection` reaches when this
/// solver is the intersector's own (no target B-rep: the rail faces' surfaces cannot
/// be read, [`SolidError::InvalidInput`] where upstream reads them).
impl crate::blend::fillet_solver::curve_blend_sih::SmoothingSolver for ConstantRadiusAssistedFs {
    fn original_face_has_surface(&self, _face: crate::topology::FaceId) -> Result<bool> {
        Err(SolidError::invalid_input(
            OP_FLUSH,
            "no target B-rep for the rail faces",
        ))
    }

    fn setup_offset_radius(&mut self, tsect: &TsectPnt) -> Result<f64> {
        let mut radius = 0.0;
        crate::blend::fillet_solver::p1::FilletSolverOps::setup_offset_values(
            self,
            tsect,
            Some(&mut radius),
        )?;
        Ok(radius)
    }

    fn base_natural_uv_domain(&self, rail: usize) -> Result<Extent2d> {
        Ok(own_offset_surface(&self.solver, rail)?
            .base_surface()
            // (kernel-free: a lazy analytic answers its NURB-less base's empty domain)
            .natural_uv_domain_if_built())
    }

    fn rail_surface(&self, rail: usize) -> Result<Surface> {
        Ok(Surface::from(
            own_offset_surface(&self.solver, rail)?.surface.clone(),
        ))
    }

    fn this_approx_tol_3d(&self) -> f64 {
        self.solver.approx_tol_3d
    }
}

/// `GetSurface(rail)` (an `SmOffsetSurface*`; upstream dereferences it unchecked).
fn own_offset_surface(
    solver: &FilletSolver,
    rail: usize,
) -> Result<&crate::blend::fillet_custom_solver::OffsetSurface> {
    solver
        .surface(rail)?
        .map(|slot| &slot.surface)
        .ok_or_else(|| SolidError::invalid_input(OP_FLUSH, "no offset surface"))
}

/// `pFilletGeom->GetRail(rail)`, dereferenced (`NULL` is [`SolidError::InvalidInput`]).
fn geom_rail(pseudo: &FilletBrep, geom: FilletGeomId, rail: usize) -> Result<EdgeId> {
    pseudo
        .geom(geom)?
        .rail(rail)
        .ok_or_else(|| SolidError::invalid_input(OP_FLUSH, "fillet geometry without rail"))
}

// ---- helpers --------------------------------------------------------------------------------

/// The stations `pnts` of a trace without those far past the ends of both faces: from each end,
/// up to the first station that is still needed. A station is needed where either contact lies
/// over its face's own surface, and past the last such one as far as half the distance between
/// that one's two contacts.
///
/// The run-on carries the round over the ends of its faces. A trace runs on by half the edge's
/// length and by the round's reach, over continued faces and a continued law that bend away from
/// anything drawn, and a skin that cannot be held to its balls out there refused the round though
/// all of it that was kept is good. A face whose own domain is not known keeps every station.
fn within_reach<S: FilletSolverOps>(solver: &S, k: &Kernel, pnts: Vec<TsectPnt>) -> Vec<TsectPnt> {
    let contacts = |p: &TsectPnt| -> Option<([Point3; 2], bool)> {
        let mut over = false;
        let mut at = [Point3::UNDEF; 2];
        for ((rail, s), slot) in SRFS.into_iter().enumerate().zip(at.iter_mut()) {
            let base = solver.rail_base_surface(rail)?;
            let (uv, own) = (p.uv_pos(s), base.natural_uv_domain_if_built());
            let (lo, hi) = (own.min(), own.max());
            if !(lo.x < hi.x && lo.y < hi.y) {
                return None;
            }
            over |= lo.x <= uv.x && uv.x <= hi.x && lo.y <= uv.y && uv.y <= hi.y;
            *slot = base.evaluate_point(k, uv).ok()?;
        }
        Some((at, over))
    };
    let Some(seen) = pnts.iter().map(contacts).collect::<Option<Vec<_>>>() else {
        return pnts;
    };
    let (Some(first), Some(last)) = (
        seen.iter().position(|(_, over)| *over),
        seen.iter().rposition(|(_, over)| *over),
    ) else {
        return pnts;
    };
    // how far past the station `i` is kept
    let past = |i: usize| seen.get(i).map_or(0.0, |([a, b], _)| 0.5 * a.distance(*b));
    let t = |i: usize| pnts.get(i).map_or(0.0, |p| p.curve_parameter);
    let (lo, hi) = (t(first) - past(first), t(last) + past(last));
    let from = pnts
        .iter()
        .rposition(|p| p.curve_parameter <= lo)
        .unwrap_or(0);
    let to = pnts
        .iter()
        .position(|p| p.curve_parameter >= hi)
        .unwrap_or(pnts.len());
    pnts.into_iter()
        .take(to.saturating_add(1))
        .skip(from)
        .collect()
}

/// A shorter run-on for an edge-based per-end round, available only after its
/// original skin was refused during construction or measurement. The law's source
/// does not decide which stations the end faces need: a supplied law can pinch
/// far beyond both supports just as a measured law can. Corner solvers without an
/// edge law keep their continuation.
fn unused_run_on<S: FilletSolverOps>(
    solver: &mut S,
    k: &Kernel,
    pnts: &[TsectPnt],
) -> Result<Option<Vec<TsectPnt>>> {
    if !solver.has_variable_radius_law() {
        return Ok(None);
    }
    let Some(first) = pnts.first() else {
        return Ok(None);
    };
    if solver.edge_law_radius_at(first)?.is_none() {
        return Ok(None);
    }
    let kept = within_reach(solver, k, pnts.to_vec());
    if kept.len() == pnts.len() {
        return Ok(None);
    }
    let kept = uncrowded(kept);
    Ok((kept.len() >= 2).then_some(kept))
}

/// The share of a trace's length within which [`uncrowded`] keeps one station at each end.
const CROWDED_END: f64 = 0.005;

/// The stations `pnts` of a trace without those crowded at its ends: of the stations within
/// [`CROWDED_END`] of the trace's length of an end only the one furthest in is kept.
///
/// Out on its run-on, past the edge's end, a trace stops where the continued faces and law take no
/// round further. It comes up to that place in ever shorter steps, down to about 1e-8, and the
/// skin then runs through sections one on the other: the solve between two of them and the skin
/// itself fail by the chance of a rounding. The run-on only carries the round over its faces' ends,
/// so the last half a hundredth of it is not missed. No span is made longer, so each is still
/// within the tolerance it was accepted at.
fn uncrowded(pnts: Vec<TsectPnt>) -> Vec<TsectPnt> {
    let (Some(start), Some(end)) = (
        pnts.first().map(|p| p.curve_parameter),
        pnts.last().map(|p| p.curve_parameter),
    ) else {
        return pnts;
    };
    let near = CROWDED_END * (end - start);
    let from = pnts.iter().rposition(|p| p.curve_parameter - start < near);
    let to = pnts.iter().position(|p| end - p.curve_parameter < near);
    match (from, to) {
        (Some(from), Some(to)) if to > from + 1 => {
            pnts.into_iter().take(to + 1).skip(from).collect()
        }
        _ => pnts,
    }
}

/// `SmCrvOnSurf(uv_curve, *surface, domain, 0, NULL)`.
fn crv_on_surf(
    k: &Kernel,
    uv_curve: HermiteCurve,
    surface: &Surface,
    domain: &Extent2d,
) -> Result<CrvOnSurf> {
    CrvOnSurf::new(
        k,
        Curve::from(uv_curve),
        surface.clone_for_evaluation()?,
        Some(*domain),
        0,
    )
}

/// `sMap.Evaluate(t, 1, TRUE, aPV)`: the position and first derivative.
fn eval1(k: &Kernel, map: &CrvOnSurf, t: f64) -> Result<[Vec3; 2]> {
    let v = map.evaluate(k, t, 1, true, true)?;
    let p = v.first().copied().unwrap_or(Vec3::UNDEF);
    let d = v.get(1).copied().unwrap_or(Vec3::UNDEF);
    Ok([p, d])
}

/// The two Hermite UV span curves `(uv(i), uv'(i) * step) -> (uv(i+1), uv'(i+1) * step)`.
fn uv_span_curves(point: &TsectPnt, next: &TsectPnt, step_size: f64) -> [HermiteCurve; 2] {
    SRFS.map(|s| {
        HermiteCurve::from_2d(
            point.uv_pos(s),
            point.uv_deriv(s) * step_size,
            next.uv_pos(s),
            next.uv_deriv(s) * step_size,
            2,
        )
    })
}

/// A rejected span: a singular point becomes a crossing point.
fn demote_singularity(p: &mut TsectPnt) {
    if p.point_type == IntersectionPointType::Singularity {
        p.point_type = IntersectionPointType::Crossing;
    }
}

/// Whether `surface` (peeling any offset wrapper) is planar (analytic plane or flat B-spline).
fn is_planar_support(k: &Kernel, mut surface: &Surface, tol_3d: f64) -> bool {
    while let SurfaceKind::OffsetSurface(offset) = surface.kind() {
        surface = offset.base_surface();
    }
    matches!(surface.kind(), SurfaceKind::Plane(_))
        || surface.is_planar(k, tol_3d).is_ok_and(|p| p.is_planar)
}

/// `sm_FlushCrv`: the piecewise cubic, C0 B-spline of `cntrl_poly` over the unique
/// `knots` (end multiplicity 4, interior 3), appended to `curves`; nothing when there
/// are no knots.
///
/// # Errors
///
/// Those of `SmBSplineCurve::CreateCanonical` (bad dimension, a control point count
/// that does not match the knots).
pub fn flush_crv(
    dimension: u64,
    cntrl_poly: &[Point3],
    knots: &[f64],
    curves: &mut Vec<BSplineCurve>,
) -> Result<()> {
    // check input
    if knots.is_empty() {
        return Ok(());
    }

    // locals for BSplineCurve
    let degree = 3;
    let mut knot_mult = vec![0usize; knots.len()];
    if let Some(first) = knot_mult.first_mut() {
        *first = 4;
    }
    if let Some(last) = knot_mult.last_mut() {
        *last = 4;
    }
    let n = knot_mult.len();
    for m in knot_mult.iter_mut().take(n.saturating_sub(1)).skip(1) {
        *m = 3;
    }

    // build the BSplineCurve
    let new_bsp = BSplineCurve::create_canonical(&CanonicalData {
        dim: dimension,
        degree,
        control_points: cntrl_poly,
        form: BSplineCurveForm::Unspecified,
        knot_multiplicities: &knot_mult,
        knots,
        knot_type: KnotType::Unspecified,
        weights: None,
        trim: None,
    })?;

    // set output
    curves.push(new_bsp);
    Ok(())
}

/// A rail ending on an open support boundary must approach it from the
/// retained side if its next station is inside. An outward-facing Hermite
/// handle at that endpoint gives the cubic an excursion through the boundary,
/// regardless of the span length. Suppress its normal component in both UV
/// and the lifted three-dimensional rail. A genuinely extended station, or
/// a seam across a closed parameter direction, may lie on the other side.
fn inward_rail_tangent(
    k: &Kernel,
    base: &Surface,
    end: Point2,
    next: Point2,
    tangent: Vec2,
) -> Result<Vec2> {
    use crate::nurbs::b_spline_surface::SurfParamType::{U, V};
    let SurfaceKind::BSpline(net) = base.kind() else {
        return Ok(tangent);
    };
    let dom = net.natural_uv_domain();
    let clamp = |t: f64, x: f64, other: f64, lo: f64, hi: f64, dir| -> Result<f64> {
        let crosses = (x == lo && other >= lo && t < 0.0) || (x == hi && other <= hi && t > 0.0);
        if crosses && !base.is_closed(k, &dom, dir, None, false)?.0 {
            return Ok(0.0);
        }
        Ok(t)
    };
    Ok(Vec2::new(
        clamp(tangent.x, end.x, next.x, dom.min().x, dom.max().x, U)?,
        clamp(tangent.y, end.y, next.y, dom.min().y, dom.max().y, V)?,
    ))
}

/// `sm_FindGuessMidTsectPnt`: prorates `curr` and `next` at fraction `f0` into
/// `mid` (curve point, tangent direction with prorated length, UV points and tangents,
/// curve parameter; the deviation is the larger of the two).
pub fn find_guess_mid_tsect_pnt(curr: &TsectPnt, next: &TsectPnt, f0: f64, mid: &mut TsectPnt) {
    let f1 = 1.0 - f0;

    // position:
    *mid.crv_pos_mut() = f1 * curr.crv_pos() + f0 * next.crv_pos();

    // 1st deriv:
    *mid.crv_deriv_mut() = f1 * curr.crv_deriv() + f0 * next.crv_deriv();
    let len = f1 * curr.crv_deriv().length() + f0 * next.crv_deriv().length();
    // status ignored: a zero vector becomes (0, 0, 1)
    *mid.crv_deriv_mut() = mid.crv_deriv().unitize_or_z();
    *mid.crv_deriv_mut() = mid.crv_deriv() * len;

    // Surface uv points:
    for s in SRFS {
        *mid.uv_pos_mut(s) = f1 * curr.uv_pos(s) + f0 * next.uv_pos(s);
        *mid.uv_deriv_mut(s) = f1 * curr.uv_deriv(s) + f0 * next.uv_deriv(s);
    }

    // curve param:
    mid.curve_parameter = f1 * curr.curve_parameter + f0 * next.curve_parameter;

    // deviation: be pessimistic, better safe than sorry.
    mid.deviation = max2(curr.deviation, next.deviation);
}

// ---- the intersector ------------------------------------------------------------------------

/// The fillet intersector (`SmFilletIntersector`): an advanced surface intersector
/// over the (extended) domains of the two offset surfaces, driven by a fillet solver
/// ([`FilletSolverOps`]) passed to each method.
#[derive(Debug, Clone)]
pub struct FilletIntersector<'s, 't, O, G> {
    /// The `SmAdvSurfaceIntersector` base.
    pub base: AdvSurfaceIntersector<'s, 't, O>,
    /// `m_pCurrFilletGeom`: the explicit fillet geometry `FlushCurve` fills (else the
    /// solver's last one).
    curr_fillet_geom: Option<G>,
    /// `m_bCurrFilletTouchBoundary`: the last flushed curve ended on a domain boundary.
    curr_fillet_touch_boundary: bool,
    /// `m_bSelfIntersect` (no longer used upstream).
    self_intersect: bool,
    /// Not upstream (tangency-labs/solidcraft#16686): what the [`Self::flush_curve`]s did
    /// to their fillet geometry since [`Self::take_flush_outcome`] last read it.
    flush_outcome: FlushOutcome,
}

/// Not upstream (tangency-labs/solidcraft#16686): what [`FilletIntersector::flush_curve`]s
/// did to their fillet geometry.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FlushOutcome {
    /// A flush could not make its fillet geometry: it failed, possibly part-way through
    /// writing it (the surface not skinned, the self-intersection not smoothed, or any
    /// other error). Upstream notes the first two only in the solver's sticky status.
    pub unmade: bool,
    /// A flush made its fillet geometry (saved its surface, centre line and rails).
    pub made: bool,
}

impl<'s, 't, O: SolutionObject + 't, G: Clone> FilletIntersector<'s, 't, O, G> {
    /// The intersector of `surface1` over `uv_domain1` and `surface2` over
    /// `uv_domain2` with the fillet geometry `curr_fillet_geom` (upstream default
    /// `NULL`): the advanced intersector built with `bFromFilletIntersector = TRUE`
    /// (the domains may exceed the natural ones), without the boundary point on curve
    /// test (`m_bDoBoundaryPointOnCurveTest = FALSE`).
    ///
    /// # Errors
    ///
    /// Those of [`AdvSurfaceIntersector::new`].
    pub fn new(
        k: &'s Kernel,
        surface1: &'s Surface,
        uv_domain1: &Extent2d,
        surface2: &'s Surface,
        uv_domain2: &Extent2d,
        curr_fillet_geom: Option<G>,
    ) -> Result<Self> {
        let mut base =
            AdvSurfaceIntersector::new(k, surface1, uv_domain1, surface2, uv_domain2, true)?;
        // Will not try to extend boundary intersection point to catch
        // an end point which is also on the boundary. i.e. deactivate this feature
        base.base.do_boundary_point_on_curve_test = false;
        Ok(Self {
            base,
            curr_fillet_geom,
            curr_fillet_touch_boundary: false,
            self_intersect: false,
            flush_outcome: FlushOutcome::default(),
        })
    }

    /// `GetCurrFilletGeom`.
    #[must_use]
    pub const fn curr_fillet_geom(&self) -> Option<&G> {
        self.curr_fillet_geom.as_ref()
    }

    /// `GetCurrFilletTouchBoundary`.
    #[must_use]
    pub const fn curr_fillet_touch_boundary(&self) -> bool {
        self.curr_fillet_touch_boundary
    }

    /// `IsCurrFilletTouchBoundary`.
    #[must_use]
    pub const fn is_curr_fillet_touch_boundary(&self) -> bool {
        self.curr_fillet_touch_boundary
    }

    /// `GetSelfIntersect`.
    #[must_use]
    pub const fn self_intersect(&self) -> bool {
        self.self_intersect
    }

    /// `SetSelfIntersect`.
    pub fn set_self_intersect(&mut self, is_self_intersect: bool) {
        self.self_intersect = is_self_intersect;
    }

    /// Not upstream (tangency-labs/solidcraft#16686): what the [`Self::flush_curve`]s since
    /// the last call did to their fillet geometry; clears it.
    pub fn take_flush_outcome(&mut self) -> FlushOutcome {
        std::mem::take(&mut self.flush_outcome)
    }

    /// [`Self::flush_curve`], noting any error exit as the geometry left unmade
    /// ([`FlushOutcome::unmade`]; not upstream, tangency-labs/solidcraft#16686): the flush
    /// may have written part of it.
    ///
    /// # Errors
    ///
    /// Those of [`Self::flush_curve`].
    pub fn flush_curve_noting<S: FilletSolverOps<FilletGeom = G>>(
        &mut self,
        solver: &mut S,
        k: &Kernel,
        pseudo: &mut FilletBrep,
        out: &mut TsectCurves,
    ) -> Result<()> {
        let flushed = self.flush_curve(solver, k, pseudo, out);
        if flushed.is_err() {
            self.flush_outcome.unmade = true;
        }
        flushed
    }

    /// Test hook: set what [`Self::take_flush_outcome`] reads, as flushes would.
    #[cfg(test)]
    pub(crate) fn set_flush_outcome(&mut self, outcome: FlushOutcome) {
        self.flush_outcome = outcome;
    }

    /// `IsKindOf`: `SmFilletIntersector_TYPE` or a type the advanced intersector is.
    #[must_use]
    pub const fn is_kind_of(&self, t: i64) -> bool {
        t == TYPE || self.base.is_kind_of(t)
    }

    /// `ComputePointValues`: the solver's point values at `uv_values` over the two
    /// domains and the trace direction (`step_size` is unused upstream).
    ///
    /// # Errors
    ///
    /// `SM_ERR` when the solver fails; [`SolidError::Unported`] propagates.
    pub fn compute_point_values<S: FilletSolverOps<FilletGeom = G>>(
        &self,
        solver: &mut S,
        k: &Kernel,
        uv_values: [Point2; 2],
        point: &mut TsectPnt,
        previous: Option<&TsectPnt>,
        _step_size: Option<f64>,
    ) -> Result<()> {
        let si = &self.base.base;
        // pass the call along to the solver
        match solver.compute_point_values(
            k,
            uv_values,
            &si.uv_domains[0],
            &si.uv_domains[1],
            si.curve_trace_direction,
            point,
            previous,
        ) {
            Ok(()) => Ok(()),
            Err(e) if e.is_unported_or_cancelled() => Err(e),
            Err(e) => Err(Failure::new(
                OP_VALUES,
                BlendFailure::Trace(TraceFailure::SectionValuesFailed),
            )
            .caused_by(e)
            .into_error()),
        }
    }

    /// `ComputePointValuesDelta`: the surface and curve values of `point` at
    /// `uv_values` and of `delta` at `uv_values_delta`; `point`'s curve tangent becomes
    /// the unit chord to `delta` (oriented with the curve parameters), its type a
    /// crossing, and its UV tangents are computed.
    ///
    /// # Errors
    ///
    /// The solver's; `SM_ERR` for a chord shorter than `SM_EFF_ZERO`.
    pub fn compute_point_values_delta<S: FilletSolverOps<FilletGeom = G>>(
        &self,
        solver: &mut S,
        k: &Kernel,
        uv_values: [Point2; 2],
        uv_values_delta: [Point2; 2],
        point: &mut TsectPnt,
        delta: &mut TsectPnt,
    ) -> Result<()> {
        // given m_pSurface[0,1] UV params - compute Surface pt, Crv pos, and deriv values
        solver.compute_surface_values(k, uv_values, point)?;
        solver.compute_surface_values(k, uv_values_delta, delta)?;

        // get curve[param deltaParam] chord (tangent approximation)
        let mut diff = delta.crv_pos() - point.crv_pos();

        // when needed - negate the chord to match the parameter progression
        if delta.curve_parameter < point.curve_parameter {
            diff = -diff;
        }

        // skip zero length chords
        if diff.length() < EFF_ZERO {
            return Err(SolidError::blend_trace(
                OP_DELTA,
                TraceFailure::ChordTooShort {
                    length: diff.length(),
                },
            ));
        }

        // unitize and save the chord
        *point.crv_deriv_mut() = diff.unitize()?;

        // set output
        point.point_type = IntersectionPointType::Crossing;

        solver.compute_uv_vectors(k, point)?;

        // all done
        Ok(())
    }

    /// `TestSpanAccuracy`: rejects the span from `point` to `next` when the tangent
    /// turns more than `this_ang_tol_rad` or (on the base surfaces, offsets set to
    /// zero) the Hermite UV spans mapped onto the surfaces stray from the Hermite 3D
    /// spans by more than the angle-adjusted tolerance (both tests only for a step
    /// longer than `100 * SM_EFF_ZERO`). With `mid`, a mid point farther than 100
    /// times the tolerance from the spans also rejects. A rejected span turns a
    /// singular `next` into a crossing point. The deviation is never set (`None`).
    ///
    /// # Errors
    ///
    /// `SM_ERR` for a zero `next` tangent; `SM_ERR_INVALID_INPUT` for a zero `point`
    /// tangent; those of the evaluations.
    pub fn test_span_accuracy<S: FilletSolverOps<FilletGeom = G>>(
        &mut self,
        solver: &mut S,
        k: &Kernel,
        point: TsectId,
        next: TsectId,
        mid: Option<TsectId>,
    ) -> Result<SpanAccuracy> {
        let si = &self.base.base;
        let tsect = si.point(point)?.clone();
        let mut next_tsp = si.point(next)?.clone();
        let mid_pnt = match mid {
            Some(m) => Some(si.point(m)?.clone()),
            None => None,
        };

        let step_size = next_tsp.curve_parameter - tsect.curve_parameter;

        if next_tsp.crv_deriv().length_squared() < EFF_ZERO_SQ {
            return Err(SolidError::blend_trace(
                OP_SPAN,
                TraceFailure::SectionTangentZero {
                    t: next_tsp.curve_parameter,
                },
            ));
        }

        let angle_found_rad = tsect.crv_deriv().angle_between(next_tsp.crv_deriv())?;
        // First do a quick angular test to see if we can reject this span
        if angle_found_rad > si.this_ang_tol_rad && step_size > EFF_ZERO * 100.0 {
            demote_singularity(&mut next_tsp);
            *self.base.base.point_mut(next)? = next_tsp;
            return Ok(SpanAccuracy {
                found_good_point: false,
                deviation_found: None,
                angle_found_rad,
            });
        }

        let [uv_crv0, uv_crv1] = uv_span_curves(&tsect, &next_tsp, step_size);

        // First set surfaces back to the base surfaces if needed - this
        // makes the offsets zero.
        solver.set_surfaces_to_zero_offset()?;

        let s0 = si.surface(SrfIndex::First);
        let s1 = si.surface(SrfIndex::Second);
        let map0 = crv_on_surf(k, uv_crv0, s0, &si.uv_domains[0])?;
        let map1 = crv_on_surf(k, uv_crv1, s1, &si.uv_domains[1])?;

        let ivl0 = map0.natural_interval();
        let [p00, d00] = eval1(k, &map0, ivl0.min())?;
        let [p01, d01] = eval1(k, &map0, ivl0.max())?;
        let crv_3d0 = HermiteCurve::new(p00, d00, p01, d01, 3);
        let ivl1 = map1.natural_interval();
        let [p10, d10] = eval1(k, &map1, ivl1.min())?;
        let [p11, d11] = eval1(k, &map1, ivl1.max())?;
        let crv_3d1 = HermiteCurve::new(p10, d10, p11, d11, 3);

        // Utilize the angle between the normals to adjust the tolerance.
        let min_tan_angle = min2(
            tsect.tangent_plane_angle_rad,
            next_tsp.tangent_plane_angle_rad,
        );
        let mut adjusted_tolerance = 2.0 * si.this_approx_tol_3d * det::sin(min_tan_angle / 2.0);
        // Don't let the adjusted tolerance get to be less then 1/10th of the actual
        // tolerance.
        adjusted_tolerance = max2(adjusted_tolerance, si.this_approx_tol_3d / 1.0);
        // Don't let points get farther away than the tolerance either
        adjusted_tolerance = min2(si.this_approx_tol_3d, adjusted_tolerance);

        let tol_sq = adjusted_tolerance * adjusted_tolerance;
        if let Some(mid_pnt) = &mid_pnt {
            let test_mid1 = s0.evaluate_point(k, mid_pnt.uv_pos(SrfIndex::First))?;
            let test_mid2 = s1.evaluate_point(k, mid_pnt.uv_pos(SrfIndex::Second))?;
            let c0 = Curve::from(crv_3d0);
            let c1 = Curve::from(crv_3d1);

            let (found, sol) = c0.local_point_solve::<()>(
                k,
                &c0.natural_interval(),
                SolverOperation::Minimize,
                test_mid1,
                &PointSolveOptions::default(),
                0.5,
            )?;
            let t0 = if found { sol.start.param(0)? } else { 0.5 };
            let crv_pnt0 = crv_3d0.evaluate_point(t0);

            let (found, sol) = c1.local_point_solve::<()>(
                k,
                &c1.natural_interval(),
                SolverOperation::Minimize,
                test_mid2,
                &PointSolveOptions::default(),
                0.5,
            )?;
            let t1 = if found { sol.start.param(0)? } else { 0.5 };
            let crv_pnt1 = crv_3d1.evaluate_point(t1);

            let mut big_tol_sq = adjusted_tolerance * 100.0;
            big_tol_sq = big_tol_sq * big_tol_sq;
            let dist1 = crv_pnt0.distance_squared(test_mid1);
            let dist2 = crv_pnt1.distance_squared(test_mid2);
            if dist1 > big_tol_sq || dist2 > big_tol_sq {
                solver.reload_surface_offsets()?;
                return Ok(SpanAccuracy {
                    found_good_point: false,
                    deviation_found: None,
                    angle_found_rad,
                });
            }
        }

        for &param in &PARAMS_TO_TEST {
            let uv3d0 = uv_crv0.evaluate_point(param);
            let uv3d1 = uv_crv1.evaluate_point(param);
            let uv0 = si.uv_domains[0].clamp_point(Point2::new(uv3d0.x, uv3d0.y));
            let uv1 = si.uv_domains[1].clamp_point(Point2::new(uv3d1.x, uv3d1.y));
            let pnt0 = s0.evaluate_point(k, uv0)?;
            let pnt1 = s1.evaluate_point(k, uv1)?;
            let crv_pnt0 = crv_3d0.evaluate_point(param);
            let crv_pnt1 = crv_3d1.evaluate_point(param);
            let dist_sq = pnt0.distance_squared(crv_pnt0);
            let dist_sq2 = pnt1.distance_squared(crv_pnt1);
            let dist_sq = max2(dist_sq, dist_sq2);
            if dist_sq > tol_sq && step_size > EFF_ZERO * 100.0 {
                demote_singularity(&mut next_tsp);
                *self.base.base.point_mut(next)? = next_tsp;
                solver.reload_surface_offsets()?;
                return Ok(SpanAccuracy {
                    found_good_point: false,
                    deviation_found: None,
                    angle_found_rad,
                });
            }
        }

        solver.reload_surface_offsets()?;
        Ok(SpanAccuracy {
            found_good_point: true,
            deviation_found: None,
            angle_found_rad,
        })
    }

    /// `ComputeNextPoint`: steps from the crossing point `prev` by `step_size` with
    /// the solver's `StepSolve`, evaluates the new point into `next`, and accepts it
    /// unless it is not a crossing, its tangent is zero or turns too much (on a step
    /// over `1000 * SM_EFF_ZERO` with distinct points), it lies behind `prev`, or the
    /// Hermite UV spans mapped onto the base surfaces stray from the Hermite 3D spans
    /// by more than `this_approx_tol_3d` (ten times that when the derivatives were
    /// recomputed after a through-point clip). A point that is not a crossing has no
    /// next point.
    ///
    /// # Errors
    ///
    /// Those of the angle and derivative computations and the evaluations; a `next`
    /// that is `prev` is [`SolidError::InvalidInput`] (two aliases of one point)
    /// when that point is a crossing (any other type returns no point, as upstream).
    pub fn compute_next_point<S: FilletSolverOps<FilletGeom = G>>(
        &mut self,
        solver: &mut S,
        k: &Kernel,
        prev: TsectId,
        step_size: f64,
        next: TsectId,
    ) -> Result<NextPoint> {
        if prev == next {
            // Upstream may alias `rTsectPnt` and `rNextTSP`: a point that is not a
            // crossing returns at once with every flag false, before either is
            // touched. A crossing would be written while it is read; refuse it.
            if self.base.base.point(prev)?.point_type != IntersectionPointType::Crossing {
                return Ok(NextPoint {
                    found_good_point: false,
                    deviation_found: None,
                    angle_found_rad: None,
                    clipped: false,
                    boundary_hit: false,
                    terminal_contact: false,
                });
            }
            return Err(SolidError::invalid_input(
                OP_NEXT,
                "the next point is the previous point",
            ));
        }
        let mut tsect = self.base.base.point(prev)?.clone();
        let mut next_tsp = self.base.base.point(next)?.clone();
        let out = self.compute_next_point_on(solver, k, &mut tsect, step_size, &mut next_tsp);
        *self.base.base.point_mut(prev)? = tsect;
        *self.base.base.point_mut(next)? = next_tsp;
        out
    }

    /// Not upstream (#30537): how far apart the blend's two contacts are at `point`: the
    /// points of the base surfaces (the offsets set to zero) at the point's parameters.
    ///
    /// # Errors
    ///
    /// Those of the solver's offsets and of the evaluations.
    fn contact_gap<S: FilletSolverOps<FilletGeom = G>>(
        &self,
        solver: &mut S,
        k: &Kernel,
        point: &TsectPnt,
    ) -> Result<f64> {
        let si = &self.base.base;
        solver.set_surfaces_to_zero_offset()?;
        let contact0 = si.surface(SrfIndex::First).evaluate_point(
            k,
            si.uv_domains[0].clamp_point(point.uv_pos(SrfIndex::First)),
        );
        let contact1 = si.surface(SrfIndex::Second).evaluate_point(
            k,
            si.uv_domains[1].clamp_point(point.uv_pos(SrfIndex::Second)),
        );
        solver.reload_surface_offsets()?;
        Ok(contact0?.distance(contact1?))
    }

    /// Not upstream (#30537): whether the blend has closed up at `point`, the trace's last
    /// point: its two contacts lie within the trace's tolerance of each other there (the
    /// distance under which the surface generator's section is a point,
    /// `cross_section_at`) and did not at the trace's point before it. A blend narrower
    /// than the tolerance all along (a size under the tolerance) has not closed up, and
    /// neither has a trace of one point.
    ///
    /// # Errors
    ///
    /// Those of [`Self::contact_gap`].
    fn closed_up<S: FilletSolverOps<FilletGeom = G>>(
        &self,
        solver: &mut S,
        k: &Kernel,
        point: &TsectPnt,
    ) -> Result<bool> {
        let si = &self.base.base;
        let Some(&before) = si.curve_points().iter().rev().nth(1) else {
            return Ok(false);
        };
        if self.contact_gap(solver, k, point)? >= si.this_approx_tol_3d {
            return Ok(false);
        }
        Ok(self.contact_gap(solver, k, si.point(before)?)? >= si.this_approx_tol_3d)
    }

    /// The fork's 6eecf04 in `ComputeNextPoint`: where the step from `tsect` to `next_tsp`
    /// (by `step_size`, found) crosses a corner of the radius law and `tsect` is not at
    /// one, secant steps on the step size (at most 8) until the point lands on the
    /// corner; then `next_tsp` is that point and `step_size` its step. Where it does not
    /// land, the full step is solved again (`StepSolve` leaves the offsets at its last
    /// point) and its flags replace `step`'s. Only the first corner crossed is tried.
    ///
    /// # Errors
    ///
    /// Those of `StepSolve`.
    fn land_on_radius_corner<S: FilletSolverOps<FilletGeom = G>>(
        &self,
        solver: &mut S,
        k: &Kernel,
        tsect: &TsectPnt,
        step_size: &mut f64,
        step: &mut StepSolve,
        next_tsp: &mut TsectPnt,
    ) -> Result<()> {
        let si = &self.base.base;
        let (Some(from_param), Some(to_param)) = (
            solver.radius_parameter(tsect),
            solver.radius_parameter(next_tsp),
        ) else {
            return Ok(());
        };
        let Ok(corners) = solver.radius_corner_parameters() else {
            return Ok(());
        };
        for &corner in &corners {
            if solver.is_at_radius_corner(tsect)
                || (corner - from_param) * (corner - to_param) >= 0.0
            {
                continue;
            }

            // secant steps on the step size until the point lands on the corner
            let (mut step0, mut param0) = (0.0, from_param);
            let (mut step1, mut param1) = (*step_size, to_param);
            let mut on_corner = TsectPnt::new();
            let mut landed = false;
            for _ in 0..8 {
                if landed || param1 == param0 {
                    break;
                }
                let mut d_step = step0 + (step1 - step0) * (corner - param0) / (param1 - param0);
                let mut flags = StepSolve::default();
                solver.step_solve(
                    k,
                    tsect,
                    &mut d_step,
                    &si.uv_domains[0],
                    &si.uv_domains[1],
                    &mut flags,
                    &mut on_corner,
                )?;
                let param = if flags.found_answer {
                    solver.radius_parameter(&on_corner)
                } else {
                    None
                };
                let Some(param) = param else {
                    break;
                };
                step0 = step1;
                param0 = param1;
                step1 = d_step;
                param1 = param;
                landed = solver.is_at_radius_corner(&on_corner);
            }
            if landed {
                *next_tsp = on_corner;
                *step_size = step1;
            } else {
                // back to the full step (StepSolve leaves the offsets at its last point)
                solver.step_solve(
                    k,
                    tsect,
                    step_size,
                    &si.uv_domains[0],
                    &si.uv_domains[1],
                    step,
                    next_tsp,
                )?;
            }
            break;
        }
        Ok(())
    }

    /// The body of [`Self::compute_next_point`] on detached points.
    #[allow(clippy::too_many_lines)]
    fn compute_next_point_on<S: FilletSolverOps<FilletGeom = G>>(
        &self,
        solver: &mut S,
        k: &Kernel,
        tsect: &mut TsectPnt,
        step_size: f64,
        next_tsp: &mut TsectPnt,
    ) -> Result<NextPoint> {
        let si = &self.base.base;
        // init output
        let mut out = NextPoint {
            found_good_point: false,
            deviation_found: None,
            angle_found_rad: None,
            clipped: false,
            boundary_hit: false,
            terminal_contact: false,
        };

        // Bottom line, SM_IP_CROSSING is the only case that can have a next point.
        if tsect.point_type != IntersectionPointType::Crossing {
            return Ok(out);
        }

        // Not upstream (#30537): on its extension the trace ends where the blend closes up
        // (`tsect` is the trace's last point).
        // Past the points it was given the trace follows the faces' continuations, only to
        // carry the blend to the faces that end it. Where the continued faces come tangent
        // to each other (two faces of a ruled loft, at the line their rulings converge to
        // past the narrow section) the blend's two contacts become one point: there is no
        // blend past it, and the offsets' intersection branches there. Marched through, the
        // trace took the other branch and gave the surface a point section between its
        // ends, off one rail by more than the model tolerance, which no skin can pass
        // through: the round on an edge between two twisted loft faces failed at every
        // radius.
        if si.on_extension() && self.closed_up(solver, k, tsect)? {
            return Ok(out);
        }

        // On an extension of a variable-radius trace where at least one support face is
        // curved, stop once the extrapolated radius pinches to zero (below tolerance
        // after having been above it, or non-positive): offsetting a curved surface past
        // `r = 0` switches the offset onto the opposite side and flips the rails across
        // the intersection edge, blowing up skinning. Two planar faces form a straight
        // double cone through `r = 0` and keep their existing continuation.
        let check_curved_pinch = si.on_extension()
            && solver.has_variable_radius_law()
            && solver.offset_radii_can_change()?
            && !(is_planar_support(k, si.surface(SrfIndex::First), si.this_approx_tol_3d)
                && is_planar_support(k, si.surface(SrfIndex::Second), si.this_approx_tol_3d));
        let tsect_radius = if check_curved_pinch {
            solver.offset_radius_at(tsect)?
        } else {
            None
        };
        let tsect_floor = if check_curved_pinch {
            solver
                .extension_radius_floor(tsect)?
                .unwrap_or(si.this_approx_tol_3d)
                .max(si.this_approx_tol_3d)
        } else {
            si.this_approx_tol_3d
        };
        if let Some(r) = tsect_radius {
            if !r.is_finite() || r <= 0.0 {
                out.terminal_contact = true;
                return Ok(out);
            }
            if r < tsect_floor {
                if let Some(&before) = si.curve_points().iter().rev().nth(1) {
                    if let Some(prev_r) = solver.offset_radius_at(si.point(before)?)? {
                        if prev_r >= tsect_floor {
                            out.terminal_contact = true;
                            return Ok(out);
                        }
                    }
                }
            }
        }

        // `dStepSize` is passed to StepSolve by reference: a clipped step comes back
        // rescaled and every later use below sees the new value.
        let mut step_size = step_size;

        // SolidCraft (the fork's 6eecf04): where the radius has a corner the curves turn. A
        // step from a point at a corner starts along the tangents after it
        // (ComputePointValues averages the two sides).
        if solver.is_at_radius_corner(tsect) {
            let mut after = tsect.clone();
            if one_sided_tangents(solver, k, &si.uv_domains, 1.0, &mut after)? {
                take_tangents(tsect, &after);
            }
        }

        // solve for the next SmTsectPt - save step output values
        let mut step = StepSolve::default();
        if ignored(solver.step_solve(
            k,
            tsect,
            &mut step_size,
            &si.uv_domains[0],
            &si.uv_domains[1],
            &mut step,
            next_tsp,
        ))?
        .is_none()
        {
            step.found_answer = false;
        }

        // SolidCraft (the fork's 6eecf04): a step across a radius corner is shortened to
        // end at the corner (a span across it can't follow the turn, and the trace would
        // creep up to it in tiny steps).
        if step.found_answer {
            self.land_on_radius_corner(solver, k, tsect, &mut step_size, &mut step, next_tsp)?;
        }

        // Set return values
        out.clipped = step.clipped;
        out.boundary_hit = step.boundary_hit;

        // quit when NR iteration can't find a next step value
        if !step.found_answer {
            return Ok(out);
        }

        // On an extension of a variable-radius trace with a curved support face, never
        // step past the pinch floor or allow a varying law to double back onto an earlier
        // part of the edge curve: stop cleanly with `terminal_contact` rather than
        // `boundary_hit` so the trace does not pile up microscopic steps against the floor.
        if check_curved_pinch {
            if let Some(next_r) = solver.offset_radius_at(next_tsp)? {
                let reversed = if let (Some(cur_r), Some(&next_t), Some(&cur_t), Some(&before)) = (
                    tsect_radius,
                    next_tsp.user_doubles.first(),
                    tsect.user_doubles.first(),
                    si.curve_points().iter().rev().nth(1),
                ) {
                    let prev_pt = si.point(before)?.clone();
                    let t_rev = prev_pt
                        .user_doubles
                        .first()
                        .is_some_and(|&prev_t| (next_t - cur_t) * (cur_t - prev_t) < 0.0);
                    t_rev
                        && solver
                            .offset_radius_at(&prev_pt)?
                            .is_some_and(|prev_r| (next_r - cur_r) * (cur_r - prev_r) < 0.0)
                } else {
                    false
                };
                let next_floor = solver
                    .extension_radius_floor(next_tsp)?
                    .unwrap_or(tsect_floor)
                    .max(si.this_approx_tol_3d);
                let pinched = reversed
                    || !next_r.is_finite()
                    || next_r <= 0.0
                    || (next_r < next_floor && tsect_radius.is_some_and(|r| r >= next_floor));
                if pinched {
                    out.terminal_contact = true;
                    return Ok(out);
                }
            }
        }

        // compute rNextTSP point values -
        let uvs = [
            next_tsp.uv_pos(SrfIndex::First),
            next_tsp.uv_pos(SrfIndex::Second),
        ];
        let stat =
            self.compute_point_values(solver, k, uvs, next_tsp, Some(tsect), Some(step_size));

        // stop criteria: fail to compute derivs when exiting a surface boundary - trace is done
        if ignored(stat)?.is_none() {
            out.boundary_hit = true; // causes termination of current tracing
            return Ok(out);
        }

        // stop criteria: next point is a tangent or coincident point - trace is done
        if next_tsp.point_type == IntersectionPointType::TangentPoint
            || next_tsp.point_type == IntersectionPointType::Coincidence
        {
            return Ok(out);
        }

        // SolidCraft (the fork's 6eecf04): a step that ends at a radius corner arrives
        // along the tangents before it
        if solver.is_at_radius_corner(next_tsp) {
            let mut before = next_tsp.clone();
            if one_sided_tangents(solver, k, &si.uv_domains, -1.0, &mut before)? {
                take_tangents(next_tsp, &before);
            }
        }

        // stop criteria: next point stepsize is zero
        if next_tsp.crv_deriv().length_squared() < EFF_ZERO_SQ {
            return Ok(out);
        }

        // (not upstream, WR-503) a point far short of the
        // step is another root of the equations, not the next point of this trace
        if !step.clipped && tsect.crv_pos().distance(next_tsp.crv_pos()) < 0.5 * step_size.abs() {
            demote_singularity(next_tsp);
            return Ok(out);
        }

        // get change in 3dCurve angle for this step
        let angle_found_rad = tsect.crv_deriv().angle_between(next_tsp.crv_deriv())?;
        out.angle_found_rad = Some(angle_found_rad);

        // when the change in tangent angle is too large -
        //   reject span over a large enough stepSize,
        //   accept span to on small steps to stop endless recursion.
        if angle_found_rad > si.this_ang_tol_rad {
            // (upstream: an empty check of nearly 180 degree turns)

            // if step size is still large enough to split
            if step_size > EFF_ZERO * 1000.0 {
                // failing point when sample pts are distinct - stop
                let tol = EFF_ZERO * 1000.0 * (1.0 + next_tsp.crv_pos().max_dimension());
                if tsect.crv_pos().distance(next_tsp.crv_pos()) > tol {
                    demote_singularity(next_tsp);
                    return Ok(out);
                }
            }
        }

        // Also make sure that the point is going in the same direction
        let line_param = line_closest_point(
            Vec3::from(tsect.uv_pos(SrfIndex::First)),
            Vec3::from(tsect.uv_deriv(SrfIndex::First)),
            Vec3::from(next_tsp.uv_pos(SrfIndex::First)),
        );
        if line_param < 0.0 {
            demote_singularity(next_tsp);
            return Ok(out);
        }

        // set next SmTsectPt parameter values = lastParameter + dStepSize
        // Not upstream (solidcraft#42199): a clipped step that ends far short of its size, as the
        // last one to a face's edge can, advances by the distance it went, and the span tested
        // below is that long too. A span whose tangents are unit vectors turns back on itself
        // once its ends lie under a third of its parameter apart, and no proof holds there. The
        // same half as for an unclipped step above.
        let moved = tsect.crv_pos().distance(next_tsp.crv_pos());
        let falls_short = step.clipped && moved > 0.0 && moved < 0.5 * step_size;
        let step_size = if falls_short { moved } else { step_size };
        next_tsp.curve_parameter = tsect.curve_parameter + step_size;

        // But first - set deriviatves with finite differences
        //   when m_bClippedByThroughPoint == TRUE
        //   and the magnitude of either uv derivative has changed substantially
        let mut adjust_derivatives = false;
        if si.clipped_by_through_point {
            for which_surf in SRFS {
                let start_uv_len = tsect.uv_deriv(which_surf).length();
                let end_uv_len = next_tsp.uv_deriv(which_surf).length();

                if start_uv_len > 3.0 * end_uv_len || end_uv_len > 3.0 * start_uv_len {
                    // Compute derivatives by making a small step
                    let mut small_step = TsectPnt::new();
                    let mut d_step = 1.0e-5;
                    let mut small_flags = StepSolve::default();
                    solver.step_solve(
                        k,
                        tsect,
                        &mut d_step,
                        &si.uv_domains[0],
                        &si.uv_domains[1],
                        &mut small_flags,
                        &mut small_step,
                    )?;
                    let found_good = small_flags.found_answer;

                    if found_good {
                        // Got uv's, fill in the rest.
                        let uv_array = [
                            next_tsp.uv_pos(SrfIndex::First),
                            next_tsp.uv_pos(SrfIndex::Second),
                        ];
                        if ignored(self.compute_point_values(
                            solver,
                            k,
                            uv_array,
                            &mut small_step,
                            None,
                            None,
                        ))?
                        .is_none()
                        {
                            break; // If either doesn't work, forget this idea.
                        }

                        // Set the deriv of the 3d curve using finite difference.
                        let diff = small_step.crv_pos() - tsect.crv_pos();
                        *tsect.crv_deriv_mut() = diff / d_step;
                        // SER(Unitize()): a zero vector is left as (0, 0, 1)
                        let unit = tsect.crv_deriv().unitize();
                        *tsect.crv_deriv_mut() = tsect.crv_deriv().unitize_or_z();
                        unit?;

                        // Set the derivs of the uv curves on both surfaces.
                        for j_srf in SRFS {
                            let dropped = drop_vectors(
                                small_step.srf_du(j_srf),
                                small_step.srf_dv(j_srf),
                                &[tsect.crv_deriv()],
                            )?;
                            let new_deriv = dropped.first().copied().unwrap_or(Vec2::UNDEF);

                            // Set it only if shorter.  (?)
                            let orig_len = tsect.uv_deriv(j_srf).length();
                            if new_deriv.length() < orig_len {
                                *tsect.uv_deriv_mut(j_srf) = new_deriv;
                            }
                        }
                        adjust_derivatives = true; // Remember for later.
                    }

                    // If we did this for the first surf,
                    // no need to do it again for the second.
                    break;
                }
            }
        }

        // create the Hermite UVTrimCurves
        let [uv_crv0, uv_crv1] = uv_span_curves(tsect, next_tsp, step_size);

        // Set OffsetSurface offset distance to zero to get baseSurface evaluations.
        solver.set_surfaces_to_zero_offset()?;

        // use UVTrimCurves on baseSurfaces to define 3d railCurves for this step
        let s0 = si.surface(SrfIndex::First);
        let s1 = si.surface(SrfIndex::Second);
        let map0 = crv_on_surf(k, uv_crv0, s0, &si.uv_domains[0])?;
        let map1 = crv_on_surf(k, uv_crv1, s1, &si.uv_domains[1])?;

        let crv_3d0 = rail_hermite(k, &map0, adjust_derivatives)?;
        let crv_3d1 = rail_hermite(k, &map1, adjust_derivatives)?;

        let mut adjusted_tolerance = si.this_approx_tol_3d;
        if adjust_derivatives {
            adjusted_tolerance *= 10.0;
        }
        let tol_sq = adjusted_tolerance * adjusted_tolerance;

        // for every test point
        let mut max_dist_sq = 0.0;
        for &param in &PARAMS_TO_TEST {
            // get UVPnts from UVTrimCurves clamped to surf domain
            let uv3d0 = uv_crv0.evaluate_point(param);
            let uv3d1 = uv_crv1.evaluate_point(param);
            let uv0 = si.uv_domains[0].clamp_point(Point2::new(uv3d0.x, uv3d0.y));
            let uv1 = si.uv_domains[1].clamp_point(Point2::new(uv3d1.x, uv3d1.y));

            // evaluate the associated surface points
            let pnt0 = s0.evaluate_point(k, uv0)?;
            let pnt1 = s1.evaluate_point(k, uv1)?;

            // evaluate the associated 3d RailCurve points
            let crv_pnt0 = crv_3d0.evaluate_point(param);
            let crv_pnt1 = crv_3d1.evaluate_point(param);

            // get distance between 3dCurve(param) points and Surf(UVTrimCurve(param)) points
            let dist_sq = pnt0.distance_squared(crv_pnt0);
            let dist_sq2 = pnt1.distance_squared(crv_pnt1);
            let dist_sq = max2(dist_sq, dist_sq2);

            // when max dDistSq value is too large on a long enough step - reject this span
            if dist_sq > tol_sq && step_size > EFF_ZERO * 100.0 {
                demote_singularity(next_tsp);
                solver.reload_surface_offsets()?;
                return Ok(out);
            }

            // save the max deviation
            if dist_sq > max_dist_sq {
                max_dist_sq = dist_sq;
            }
        }

        // (not upstream, WR-646; the fork's tangency-labs/smlib@4438859) where the
        // fillet's offsets change along the trace (a variable radius), the rails between
        // two points must follow the fillet, not only lie on the faces: on a plane every uv
        // curve does, so the test above holds for any span, the step grows to the angle
        // tolerance, and the Hermite rails cut across the radius law between the points.
        // The fillet is solved at the test points (a step of that share of the span from
        // the start), and the span is rejected where a solution's contacts lie farther than
        // the tolerance from the rails.
        if solver.offset_radii_can_change()? && step_size > EFF_ZERO * 100.0 {
            let rails = [&crv_3d0, &crv_3d1];
            for &param in &PARAMS_TO_TEST {
                let mut part_step = step_size * param;
                let mut part_flags = StepSolve::default();
                let mut part = TsectPnt::new();
                solver.reload_surface_offsets()?;
                solver.step_solve(
                    k,
                    tsect,
                    &mut part_step,
                    &si.uv_domains[0],
                    &si.uv_domains[1],
                    &mut part_flags,
                    &mut part,
                )?;
                solver.set_surfaces_to_zero_offset()?;
                if !part_flags.found_answer || part_flags.clipped {
                    continue; // no solution inside the span there: the rails' own test stands
                }
                let contact0 = s0.evaluate_point(
                    k,
                    si.uv_domains[0].clamp_point(part.uv_pos(SrfIndex::First)),
                )?;
                let contact1 = s1.evaluate_point(
                    k,
                    si.uv_domains[1].clamp_point(part.uv_pos(SrfIndex::Second)),
                )?;
                for (rail, contact) in rails.into_iter().zip([contact0, contact1]) {
                    let rail_curve = Curve::from(*rail);
                    let (on, sol) = rail_curve.local_point_solve::<()>(
                        k,
                        &rail_curve.natural_interval(),
                        SolverOperation::Minimize,
                        contact,
                        &PointSolveOptions::default(),
                        param,
                    )?;
                    let t = if on { sol.start.param(0)? } else { param };
                    let on_rail = rail.evaluate_point(t);
                    if on_rail.distance_squared(contact) > tol_sq {
                        solver.reload_surface_offsets()?;
                        out.found_good_point = false;
                        return Ok(out);
                    }
                }
            }
        }

        // set output and return FoundGoodPoint == TRUE
        out.deviation_found = Some(sqrt(max_dist_sq));
        out.found_good_point = true; // passed test
        solver.reload_surface_offsets()?;
        Ok(out)
    }

    /// `FlushCurve`: takes the curve points (clearing the list), notes whether the
    /// last one is on a domain boundary ([`Self::curr_fillet_touch_boundary`]), and
    /// with at least two points builds the centre line, the rail UV curves and the
    /// rail 3D curves (one cubic Bézier span per point span, spans first equalised to
    /// within a factor 2.8 by solver mid points, a tiny last span merged), appends the
    /// curve type and deviation to `out`, lets the self-intersection handler smooth
    /// them, builds the fillet surface and stores everything in the current (else the
    /// solver's last) fillet geometry.
    ///
    /// # Errors
    ///
    /// `SM_ERR_NULL_POINTER` without curve points; `SM_ERR` when a mid point has no
    /// solution or the handler or surface generator fails (after setting the solver
    /// status); those of the solver and the curve construction.
    /// [`Self::flush_curve_noting`] notes any of them as the geometry left unmade.
    #[allow(clippy::too_many_lines)]
    pub fn flush_curve<S: FilletSolverOps<FilletGeom = G>>(
        &mut self,
        solver: &mut S,
        k: &Kernel,
        pseudo: &mut FilletBrep,
        out: &mut TsectCurves,
    ) -> Result<()> {
        // 1. offset surface sample points
        let ids = self.base.base.curve_points().to_vec();
        let mut pnts = ids
            .iter()
            .map(|&id| self.base.base.point(id).cloned())
            .collect::<Result<Vec<_>>>()?;

        // 2. Remember if the end of current fillet touched a boundary on
        //    either surface UVDomain
        let last_tsect_pnt = pnts
            .last()
            .ok_or_else(|| SolidError::blend_trace(OP_FLUSH, TraceFailure::TraceHasNoPoints))?;
        self.curr_fillet_touch_boundary = false;

        // for both surfaces
        for (s, dom) in SRFS.into_iter().zip(self.base.base.uv_domains.iter()) {
            // get tolerance proportional to max UV coordinate value
            let size = max4(
                dom.min().x.abs(),
                dom.min().y.abs(),
                dom.max().x.abs(),
                dom.max().y.abs(),
            );
            let tol = EFF_ZERO * (1.0 + size) * 100.0;

            // remember if lastTsectPnt is on this surface's (extended) uv domain boundary
            if dom.is_point_on_boundary(last_tsect_pnt.uv_pos(s), tol).0 {
                self.curr_fillet_touch_boundary = true;
                break;
            }
        }

        // Clear out curve point list that's been copied into sPnts
        self.base.base.curve_points.clear();
        // (fix WR-76: the curve points' marker goes with them)
        self.base.base.lone_start_on_found_curve = None;

        // no work - not enough xsect points to flush a curve
        if pnts.len() < 2 {
            return Ok(());
        }

        // new curve locals
        let mut knots: Vec<f64> = Vec::new();

        // 3. If the final span is tiny, remove it by consolidating it with
        // the previous span.
        if pnts.len() > 2 {
            let n = pnts.len();
            let lt = pnts.get(n - 1).map_or(0.0, |p| p.curve_parameter);
            let nlt = pnts.get(n - 2).map_or(0.0, |p| p.curve_parameter);
            let nnlt = pnts.get(n - 3).map_or(0.0, |p| p.curve_parameter);
            let ratio = (nlt - nnlt) / (lt - nlt);
            if ratio > 10.0 {
                // If the ratio is too big remove the next to last point
                if let Some(last) = pnts.pop() {
                    if let Some(slot) = pnts.last_mut() {
                        *slot = last;
                    }
                }
            }
        }

        // (not upstream) nor does what runs on far past the faces, or the stations crowded at
        // either end, carry anything
        if solver.cuts_ends_back() {
            pnts = uncrowded(within_reach(solver, k, pnts));
        }

        // Keep the original construction first, including successful per-end rounds.
        // A refused skin may discard unused continuation, whether its construction
        // failed or its measured error reached the existing cap.
        let mut run_on_stations = solver.has_variable_radius_law().then(|| pnts.clone());

        // 4. Build array of knots
        for p in &pnts {
            knots.push(p.curve_parameter);
        }

        // 5. add knots so that each span is similiarly sized
        self.equalise_spans(solver, k, &mut pnts, &mut knots)?;

        // 5c. (not upstream, #15256) where the skin is the touch circles of balls whose
        //     radius varies, hold the skin, not only the rails, to the tolerance: steps
        //     5b to 10 build the curves and the skin, then each span's middle section is
        //     solved and the skin measured against it (`skin_splits`); a span whose skin
        //     is farther than the tolerance takes that section as a station, the spans are
        //     equalised again and everything is built again, at most `SKIN_ROUNDS` times
        //     and only while every round after the first measures every span.
        let skin_held = Self::holds_skin(solver)?;
        let mut station_cap = pnts.len().saturating_mul(SKIN_STATION_FACTOR);
        let (deviations, curve_types) = (out.deviations.len(), out.curve_types.len());
        let mut round = 0;
        // (#15482) each span's middle section, kept across the rounds
        let mut mid_sections = MidSections::new();
        // and each span's proved bound, for a span the next round builds the same
        let mut proved = SpanProofs::new();
        let built = loop {
            k.check_cancelled(OP_FLUSH)?;
            out.deviations.truncate(deviations);
            out.curve_types.truncate(curve_types);
            let built = match self.build_flush_geometry(solver, k, pseudo, &pnts, &knots, out) {
                Ok(built) => built,
                Err(error) => {
                    if !matches!(
                        error.blend_failure(),
                        Some(BlendFailure::Trace(TraceFailure::SkinningFailed))
                    ) {
                        return Err(error);
                    }
                    let shorter = if skin_held {
                        self.cut_unused_run_on(solver, k, &mut run_on_stations, &[])?
                    } else {
                        None
                    };
                    if let Some((kept, kept_knots)) = shorter {
                        pnts = kept;
                        knots = kept_knots;
                        station_cap = pnts.len().saturating_mul(SKIN_STATION_FACTOR);
                        round = 0;
                        mid_sections = MidSections::new();
                        proved = SpanProofs::new();
                        continue;
                    }
                    solver.set_status(FilStatus::SurfSkinningFailure)?;
                    return Err(error);
                }
            };
            // (a round whose law has corners, built wholly from the pieces' definitions, is
            // their certified nets joined, not a skin of the stations; where some pieces are
            // skins, those are measured and the definitions passed over, `skin_splits`)
            let defined = built.kept.as_ref().is_some_and(|kept| {
                !kept.pieces.is_empty()
                    && kept
                        .pieces
                        .iter()
                        .all(|p| matches!(p.kind(), SurfaceKind::ProceduralBlend(_)))
            });
            let Some(skin) = built
                .fillet_surface
                .as_ref()
                .filter(|_| skin_held && !defined)
            else {
                break built;
            };
            // (the pieces of a round whose law has corners each skin their own stations:
            // the joined surface averages the pieces' rows at each corner, where the session
            // builds the corner from the pieces)
            let skins: Vec<&Surface> = match built.kept.as_ref() {
                Some(kept) => kept.pieces.iter().collect(),
                None => vec![skin],
            };
            let SkinCheck {
                splits,
                worst,
                not_finite_at,
                unmeasured,
            } = self.skin_splits(solver, k, &pnts, &skins, &mut mid_sections, &mut proved)?;
            if splits.is_empty() {
                break built;
            }
            // (the refusal names the skin just measured: its distance, its stations and
            // its round)
            let measured = pnts.len();
            let past_cap = || {
                let failure = match not_finite_at {
                    Some(s) => BlendFailure::SkinMeasureNotFinite { s },
                    None => BlendFailure::SkinPastStationCap {
                        asked: self.base.base.this_approx_tol_3d,
                        reached: worst,
                        stations: measured,
                        rounds: round,
                    },
                };
                SolidError::blend(OP_FLUSH, failure)
            };
            // (#27335) a round after the first that again leaves some span unmeasured (its
            // worst distance infinite) is refused at once: the stations the round before added
            // did not place that span's section on the skin, whether that round measured every
            // span (finite, then infinite) or not (infinite twice). More stations only crowd
            // the spans where no section is found, and each further round costs a full build of
            // the skin (seconds on a variable round run past its edge's end into a corner
            // round). A finite worst distance goes on to the cap even where a round does not
            // bring it down: a variable round's skin can stall for a round and then come
            // within the tolerance.
            let unmeasured_again = round > 0 && !worst.is_finite();
            // the parameters of the spans a refusal here is for: refused early, those left
            // unmeasured (the others may only need more stations), else all still off
            let ends = |j: usize| {
                let (from, to) = (pnts.get(j)?, pnts.get(j + 1)?);
                Some([from.curve_parameter, to.curve_parameter])
            };
            let failed: Vec<[f64; 2]> = if unmeasured_again {
                unmeasured.iter().filter_map(|&j| ends(j)).collect()
            } else {
                splits.iter().filter_map(|(j, ..)| ends(*j)).collect()
            };
            let more = if round == SKIN_ROUNDS
                || unmeasured_again
                || measured.saturating_add(splits.len()) > station_cap
            {
                None
            } else {
                self.add_skin_stations(solver, k, pnts, knots, splits, station_cap)?
            };
            let Some((more, more_knots)) = more else {
                if let Some((kept, kept_knots)) =
                    self.cut_unused_run_on(solver, k, &mut run_on_stations, &failed)?
                {
                    pnts = kept;
                    knots = kept_knots;
                    station_cap = pnts.len().saturating_mul(SKIN_STATION_FACTOR);
                    round = 0;
                    mid_sections = MidSections::new();
                    proved = SpanProofs::new();
                    continue;
                }
                return Err(past_cap());
            };
            pnts = more;
            knots = more_knots;
            round += 1;
        };
        // 5d. (not upstream, #45191) a ride's lines are brought nearer to its balls
        let built = if solver.refines_ride()?
            && solver.self_intersection_handler()? != Some(HandlingAlgorithmType::Smoothing)
        {
            let first = RideBuild {
                built,
                deviations: out.deviations.iter().skip(deviations).copied().collect(),
                curve_types: out.curve_types.iter().skip(curve_types).copied().collect(),
            };
            out.deviations.truncate(deviations);
            out.curve_types.truncate(curve_types);
            let best = self.refine_ride(solver, k, pseudo, first, pnts, knots)?;
            out.deviations.extend(best.deviations);
            out.curve_types.extend(best.curve_types);
            best.built
        } else {
            built
        };
        let FlushGeometry {
            fillet_geom,
            center_line,
            curve1,
            curve2,
            uv1,
            uv2,
            fillet_surface,
            kept,
        } = built;

        // the fork's `rFilletSolver.AddLawCornerPieces` (7babe17), once for the final skin
        if let Some(kept) = kept {
            solver.keep_law_corner_pieces(kept)?;
        }

        // 11. Correct self-intersecting fillet-surface: never runs upstream
        //     (bTempTrySelfIntHandler is a FALSE constant).

        // 12. Save Fillet Surface and rail curve data
        solver.set_fillet_surface(pseudo, &fillet_geom, fillet_surface)?;
        solver.set_center_line_curve(pseudo, &fillet_geom, center_line)?;
        solver.set_rail_curve(pseudo, &fillet_geom, 0, curve1)?;
        solver.set_rail_mate_uv_curve(pseudo, &fillet_geom, 0, uv1)?;
        solver.set_rail_curve(pseudo, &fillet_geom, 1, curve2)?;
        solver.set_rail_mate_uv_curve(pseudo, &fillet_geom, 1, uv2)?;
        self.flush_outcome.made = true;

        // restore FilletSolver offset distances in offset Surfaces stored in the FilletSolver
        solver.reload_surface_offsets()?;

        // all done
        Ok(())
    }

    /// Consume the one opportunity to cut unused continuation from a refused skin.
    /// Construction and measurement refusals use the same geometric cut and equalisation.
    /// Unknown support domains and a trace already cut supply no shorter construction.
    ///
    /// `failed`: the parameters of the spans whose measured skin was refused, none for a
    /// construction, which names no span. Where one lies inside what the cut keeps, the shorter
    /// skin would be refused there too, at the cost of the first: there is no shorter
    /// construction. (A span that ends where the trace was cut is measured with its neighbour
    /// past the cut, so it may hold without it; at an end left as it was, it is as before.)
    fn cut_unused_run_on<S: FilletSolverOps<FilletGeom = G>>(
        &self,
        solver: &mut S,
        k: &Kernel,
        original: &mut Option<Vec<TsectPnt>>,
        failed: &[[f64; 2]],
    ) -> Result<Option<(Vec<TsectPnt>, Vec<f64>)>> {
        let Some(original) = original.take() else {
            return Ok(None);
        };
        let Some(mut kept) = unused_run_on(solver, k, &original)? else {
            return Ok(None);
        };
        let ends = |pnts: &[TsectPnt]| {
            let (first, last) = (pnts.first()?, pnts.last()?);
            Some((first.curve_parameter, last.curve_parameter))
        };
        if let (Some((start, end)), Some((lo, hi))) = (ends(&original), ends(&kept)) {
            let inside =
                |&[from, to]: &[f64; 2]| (lo < from || lo <= start) && (to < hi || end <= hi);
            if failed.iter().any(inside) {
                return Ok(None);
            }
        }
        let mut knots = kept.iter().map(|p| p.curve_parameter).collect();
        solver.reload_surface_offsets()?;
        self.equalise_spans(solver, k, &mut kept, &mut knots)?;
        Ok(Some((kept, knots)))
    }

    /// The stations `pnts` at `knots` with the skin check's `splits` added, each after the
    /// station it follows, and the spans equalised again ([`Self::equalise_spans`])
    /// (#15256); `None` where they are then more than `station_cap`. The equalisation adds
    /// stations of its own (up to about six times those it starts with), so the count is
    /// checked after it: a skin is never built, so never kept, on more stations than the cap.
    ///
    /// # Errors
    ///
    /// Those of [`Self::equalise_spans`].
    fn add_skin_stations<S: FilletSolverOps<FilletGeom = G>>(
        &self,
        solver: &mut S,
        k: &Kernel,
        pnts: Vec<TsectPnt>,
        knots: Vec<f64>,
        splits: Vec<SkinSplit>,
        station_cap: usize,
    ) -> Result<Option<(Vec<TsectPnt>, Vec<f64>)>> {
        let mut splits = splits.into_iter().peekable();
        let mut merged = Vec::new();
        let mut merged_knots = Vec::new();
        for (i, (p, knot)) in pnts.into_iter().zip(knots).enumerate() {
            merged.push(p);
            merged_knots.push(knot);
            if let Some((_, mid_knot, mid)) = splits.next_if(|(j, ..)| *j == i) {
                merged.push(mid);
                merged_knots.push(mid_knot);
            }
        }
        self.equalise_spans(solver, k, &mut merged, &mut merged_knots)?;
        if merged.len() > station_cap {
            return Ok(None);
        }
        Ok(Some((merged, merged_knots)))
    }

    /// `first`, a ride's round built on the stations `pnts` at `knots`, or the build on more
    /// stations whose lines run nearest to the balls ([`Self::ride_splits`]), in at most
    /// [`SKIN_ROUNDS`] rounds (#45191). The round is there already, so a round of stations that
    /// cannot be solved or built ends the refinement and refuses nothing.
    ///
    /// # Errors
    ///
    /// A cancellation; a port failure.
    fn refine_ride<S: FilletSolverOps<FilletGeom = G>>(
        &self,
        solver: &mut S,
        k: &Kernel,
        pseudo: &mut FilletBrep,
        first: RideBuild<G>,
        mut pnts: Vec<TsectPnt>,
        mut knots: Vec<f64>,
    ) -> Result<RideBuild<G>> {
        let station_cap = pnts.len().saturating_mul(SKIN_STATION_FACTOR);
        let mut mid_sections = MidSections::new();
        let mut best = first;
        let measured = self.ride_splits(solver, k, &pnts, &best.built, &mut mid_sections);
        let Some(RideCheck {
            mut splits,
            worst: mut nearest,
            mut unmeasured,
        }) = unless_refused("blend.refine_ride.measure", measured)?
        else {
            return Ok(best);
        };
        for _ in 0..SKIN_ROUNDS {
            k.check_cancelled(OP_FLUSH)?;
            if splits.is_empty() || pnts.len().saturating_add(splits.len()) > station_cap {
                break;
            }
            let more = self.add_skin_stations(solver, k, pnts, knots, splits, station_cap);
            let Some(Some((more, more_knots))) =
                unless_refused("blend.refine_ride.stations", more)?
            else {
                break;
            };
            (pnts, knots) = (more, more_knots);
            let mut out = TsectCurves::default();
            let built = self.build_flush_geometry(solver, k, pseudo, &pnts, &knots, &mut out);
            let Some(built) = unless_refused("blend.refine_ride.build", built)? else {
                // (the refused build may have marked the solver as failed, which `best` is not)
                solver.set_status(FilStatus::Unprocessed)?;
                break;
            };
            let measured = self.ride_splits(solver, k, &pnts, &built, &mut mid_sections);
            let Some(check) = unless_refused("blend.refine_ride.measure", measured)? else {
                break;
            };
            splits = check.splits;
            // (a build of which less was measured is not known to be nearer)
            if check.unmeasured <= unmeasured && check.worst < nearest {
                (nearest, unmeasured) = (check.worst, check.unmeasured);
                best = RideBuild {
                    built,
                    deviations: out.deviations,
                    curve_types: out.curve_types,
                };
            }
        }
        Ok(best)
    }

    /// The spans between the stations `pnts` in whose middle the centre line or a contact line of
    /// `built` runs farther than the tolerance from the solver's section there (#45191), each with
    /// that section and its parameter on the centre line; the largest distance measured; and how
    /// many spans were not measured, as their section is not found, or not within the span. A
    /// contact line that runs aside of the ball's contact still lies on the ball's tangent plane,
    /// so the skin's distance from the balls ([`Self::skin_splits`]) does not show it. Leaves the
    /// solver's offsets loaded.
    ///
    /// # Errors
    ///
    /// Those of the rails' and the lines' evaluations; a cancellation; a port failure.
    fn ride_splits<S: FilletSolverOps<FilletGeom = G>>(
        &self,
        solver: &mut S,
        k: &Kernel,
        pnts: &[TsectPnt],
        built: &FlushGeometry<G>,
        mid_sections: &mut MidSections,
    ) -> Result<RideCheck> {
        let mut check = RideCheck::default();
        solver.reload_surface_offsets()?;
        let mut mids = Vec::new();
        for (j, pair) in pnts.windows(2).enumerate() {
            k.check_cancelled(OP_FLUSH)?;
            let [pj, pj1] = pair else {
                continue;
            };
            let key = mid_key(pj, pj1);
            let mid = if let Some(kept) = mid_sections.get(&key) {
                kept.clone()
            } else {
                let found = self.try_solve_mid_point(solver, k, pj, pj1, 0.5);
                let found = unless_refused("blend.refine_ride.section", found)?;
                let Some(mid) = found.flatten() else {
                    check.unmeasured += 1;
                    continue;
                };
                mid_sections.insert(key, mid.clone());
                mid
            };
            mids.push((j, [pj.curve_parameter, pj1.curve_parameter], mid));
        }

        solver.set_surfaces_to_zero_offset()?;
        let [centre, rail1, rail2] =
            [&built.center_line, &built.curve1, &built.curve2].map(|c| Curve::from(c.clone()));
        let tol = self.base.base.this_approx_tol_3d;
        for (j, [lo, hi], mut mid) in mids {
            let [(foot1, _), (foot2, _)] = section_rails(solver, k, &mid)?;
            let on_centre = nearest_on(k, &centre, mid.crv_pos(), 0.5 * (lo + hi))?;
            let Some((at, off)) = on_centre.filter(|(at, _)| lo < *at && *at < hi) else {
                check.unmeasured += 1;
                continue;
            };
            let aside = [
                nearest_on(k, &rail1, foot1, at)?,
                nearest_on(k, &rail2, foot2, at)?,
            ];
            let [Some((_, aside1)), Some((_, aside2))] = aside else {
                check.unmeasured += 1;
                continue;
            };
            if ![off, aside1, aside2].into_iter().all(f64::is_finite) {
                check.unmeasured += 1;
                continue;
            }
            let off = max2(off, max2(aside1, aside2));
            check.worst = max2(check.worst, off);
            if above(off, tol) {
                mid.curve_parameter = at;
                check.splits.push((j, at, mid));
            }
        }
        solver.reload_surface_offsets()?;
        Ok(check)
    }

    /// Whether `FlushCurve` holds the skin to the tolerance between stations (#15256):
    /// the solver's surface is the exact touch circles of balls whose radius varies
    /// ([`FilletSolverOps::skins_varying_balls`]) and no smoothing handler changes the
    /// curves (it edits the previous piece in place, so it runs once).
    ///
    /// # Errors
    ///
    /// The solver's.
    fn holds_skin<S: FilletSolverOps<FilletGeom = G>>(solver: &S) -> Result<bool> {
        Ok(solver.skins_varying_balls()?
            && solver.self_intersection_handler()? != Some(HandlingAlgorithmType::Smoothing))
    }

    /// The spans of the skins (built on the stations `pnts`: one skin, or the pieces of
    /// a round whose law has corners, together over the stations' parameters) farther
    /// than the tolerance from the balls in their middle (#15256), each with the
    /// solver's section there ([`Self::solve_mid_point`], the section the span
    /// equalisation adds) and that section's parameter on the skin. The parameter is
    /// where the skin passes the section's touch circle (the circle's point nearest the
    /// skin's middle iso-curve, projected onto the skin), so the section, added as a
    /// station there, keeps the skin's own parametrisation: at the middle knot it would
    /// sit where the stations' Hermite centre line puts it, up to 2e-2 along the trace
    /// from where the skin does, and bend the skin through its neighbours. The skin's
    /// iso-curve at that parameter is measured at [`SKIN_SHARES`] against
    /// [`EnvelopeCone`], the envelope of the section's ball family to first order, by its
    /// closed-form distance.
    ///
    /// With "Certify geometry" off ([`Kernel::uncertified`]) the samples decide: a span they
    /// pass is kept, as a round's nets are refined by sampling their definition then
    /// (`docs/definitions-and-certificates.md` §4.7), and the bound below is not proved.
    ///
    /// With it on, the samples only steer (they split a span, never keep one). A span they pass is
    /// kept only where [`skin_bound::span_bound`] proves the skin over the span's whole
    /// rectangle within the tolerance of the interpolated ball family `R` through the solved
    /// balls about it (its stations, its middle and, past a station where the round goes on
    /// smoothly, the neighbouring span's middle), and split otherwise
    /// (`docs/definitions-and-certificates.md` §7.6: the decision is on Bernstein
    /// enclosures, with their rounding, not on samples). The bound is against `R`, not the
    /// round's true balls: that `R` is the true family between the solved sections, which
    /// are the solver's converged Newton solutions placed by converged projections, is
    /// ARGUED, and the kept span is not marked certified. A peak or kink of the radius law
    /// strictly inside a span, narrower than about a quarter of it, is not seen
    /// ([`FilletSolverOps::is_at_radius_corner`] is asked only at stations). The certified
    /// forms: the round as its definition with a certified net (#15657), interval Newton on
    /// the section equations (#16446). Only
    /// B-spline skins are measured: a definition's net is certified against its definition,
    /// and the spans a definition piece holds are passed over; any other kind is a port
    /// invariant. Leaves the solver's offsets loaded.
    ///
    /// Returns the splits, the largest distance measured (infinite where a span's section
    /// could not be placed on the skin, so the span was split unmeasured), where a value
    /// it computed was not finite, and the spans without a finite distance. A distance, or a
    /// cone, that is not finite splits its span as a span off its balls does: it proves nothing
    /// either way, and a local failure of an evaluation goes away with the station. `FlushCurve`
    /// refuses only if one is still not finite at the cap.
    ///
    /// Where the section does not project into its span (the skin passes it more than half
    /// a span from where its stations put it, or the projection does not converge), the span
    /// is split at its middle knot with that section, as [`Self::equalise_spans`] places a
    /// station: the span needs stations either way, so the check is total and the case
    /// converges or reaches the cap.
    ///
    /// `mid_sections` (#15482) holds the middle sections solved in earlier rounds of the same
    /// curve: a span's section is solved once, from its two stations, and kept there for the
    /// rounds after; every span is still measured against this round's skin. A re-solve of the
    /// same span lands within rounding of the first (the solver carries state between
    /// solves), so the kept section is the first solve's.
    ///
    /// `proved` holds the bounds [`skin_bound::span_bound`] proved in earlier rounds of the
    /// same curve, by everything a bound is a function of (the family through the span's
    /// balls, the skin's pieces over the span and the tolerance, by their bits): a span the
    /// next round builds with the same skin and the same balls takes its bound from there, the
    /// same bound to the bit, and only the spans the new stations changed are proved again.
    ///
    /// # Errors
    ///
    /// [`BlendFailure::StationDidNotConverge`] where the middle section's one solve, from
    /// the interpolated guess, does not find it (with the solve's error as its cause, where
    /// it failed); a cancellation or port failure of the plane solve as it is;
    /// [`SolidError::PortInvariant`] for skins that do not run over the stations' parameters,
    /// which they are built from, or of a kind the generator does not build; a cancellation
    /// (polled for each span); [`BlendFailure::BallsNest`] from
    /// [`EnvelopeCone::at_section`]; those of the rails' evaluations and the projection.
    fn skin_splits<S: FilletSolverOps<FilletGeom = G>>(
        &self,
        solver: &mut S,
        k: &Kernel,
        pnts: &[TsectPnt],
        skins: &[&Surface],
        mid_sections: &mut MidSections,
        proved: &mut SpanProofs,
    ) -> Result<SkinCheck> {
        let tol = self.base.base.this_approx_tol_3d;
        let (Some(first), Some(last)) = (pnts.first(), pnts.last()) else {
            solver.reload_surface_offsets()?;
            return Ok(SkinCheck::default());
        };
        // the B-spline skins and their domains, which together run over the stations'
        // parameters (one skin, or the pieces of a round whose law has corners)
        let size = 1.0 + first.curve_parameter.abs().max(last.curve_parameter.abs());
        let near = |a: f64, b: f64| (a - b).abs() <= EFF_ZERO * size;
        // (a piece that is a round's definition is its certified net: it is passed over,
        // and the spans it holds with it; any other kind is not what the generator builds)
        let mut nets = Vec::new();
        let mut defined = false;
        for skin in skins {
            match skin.kind() {
                SurfaceKind::BSpline(net) => nets.push((*skin, net.natural_uv_domain())),
                SurfaceKind::ProceduralBlend(_) => defined = true,
                _ => {
                    return Err(SolidError::port_invariant(
                        OP_FLUSH,
                        "a variable round's skin is neither a B-spline nor its definition",
                    ));
                }
            }
        }
        let joined = nets.windows(2).all(|w| match w {
            [(_, a), (_, b)] => near(a.max().x, b.min().x),
            _ => true,
        });
        let (Some((_, d0)), Some((_, d1))) = (nets.first(), nets.last()) else {
            solver.reload_surface_offsets()?;
            return Ok(SkinCheck::default());
        };
        if !defined
            && (!joined
                || !near(d0.min().x, first.curve_parameter)
                || !near(d1.max().x, last.curve_parameter))
        {
            // (the skin is built from these stations: a defect of its construction)
            return Err(SolidError::port_invariant(
                OP_FLUSH,
                "the skin does not run over its stations' parameters",
            ));
        }

        // each span's middle section, with the offsets loaded
        solver.reload_surface_offsets()?;
        let mut mids = Vec::new();
        for (j, pair) in pnts.windows(2).enumerate() {
            k.check_cancelled(OP_FLUSH)?;
            let [pj, pj1] = pair else {
                continue;
            };
            let frac = 0.5;
            let knot = (1.0 - frac) * pj.curve_parameter + frac * pj1.curve_parameter;
            // the B-spline skin over the span (a span's middle is never a piece's end: the
            // pieces end at stations); where a definition piece holds it, the span is passed
            // over
            let Some(net) = nets
                .iter()
                .position(|(_, d)| d.min().x < knot && knot < d.max().x)
            else {
                if defined {
                    continue;
                }
                return Err(SolidError::port_invariant(
                    OP_FLUSH,
                    "no skin runs over a span's middle",
                ));
            };
            // solved once, from the interpolated guess. Why that start: the plane is square
            // to the interpolated centre-line tangent through the interpolated centre-line
            // point at the span's middle, and the guess's feet are the midpoints, in each
            // face's uv, of the two end stations' converged feet. Both stations are half a
            // span from the plane in parameter (frac = 1/2), so neither is nearer, and
            // either's feet are half a span off the plane; the guess's feet are the linear
            // (first-order) estimate of the section's feet at the span's middle. It is also the start step 5a (`equalise_spans`, upstream's
            // `FlushCurve`) gives the same solve on the same plane, so the section a span
            // is measured against is the one the span equaliser would add there. It is not
            // proved inside the solve's basin; a solve that fails from it is refused, not
            // retried from another start (#15034 rule 5: a solve that does not converge is a
            // defect, never "no section"; a cancellation or a port failure is passed on)
            let key = mid_key(pj, pj1);
            if let Some(kept) = mid_sections.get(&key) {
                mids.push((j, knot, net, kept.clone()));
                continue;
            }
            let mid = match self.try_solve_mid_point(solver, k, pj, pj1, frac) {
                Ok(Some(found)) => found,
                Err(e)
                    if e.is_port_failure()
                        || matches!(
                            e,
                            SolidError::Cancelled { .. } | SolidError::OutOfFuel { .. }
                        ) =>
                {
                    return Err(e);
                }
                found => {
                    // (the plane solve reports neither its residual, its last step nor its
                    // iterations, only whether it found the section)
                    let failure = Failure::new(
                        OP_FLUSH,
                        BlendFailure::StationDidNotConverge {
                            s: knot,
                            residual: None,
                            tolerance: self.base.base.this_approx_tol_3d,
                            step: None,
                            iterations: None,
                        },
                    );
                    return Err(match found {
                        Err(e) => failure.caused_by(e),
                        Ok(_) => failure,
                    }
                    .into_error());
                }
            };
            mid_sections.insert(key, mid.clone());
            mids.push((j, knot, net, mid));
        }

        // its rail points and derivatives on the faces, and the skin against its cone
        solver.set_surfaces_to_zero_offset()?;
        let mut splits = Vec::new();
        let mut worst = 0.0_f64;
        let mut not_finite_at = None;
        let mut unmeasured = Vec::new();
        let binomials = Binomials::new();
        // the stations' balls (their rails on the faces), whether each is a corner of the
        // radius law, each measured span's middle ball and the spans the samples pass
        let mut station_balls: Vec<Option<Ball>> = Vec::new();
        let mut corner = Vec::new();
        for p in pnts {
            let rails = section_rails(solver, k, p)?;
            let ball = section_ball(p.crv_pos(), rails, p.curve_parameter);
            // (the family is not carried past a corner of the radius law, nor past a station
            // where the radius runs to zero, where the radius turns as `|r|`; a corner strictly
            // inside a span is not seen here, #16446)
            corner.push(solver.is_at_radius_corner(p) || !above(ball.r, tol));
            station_balls.push(Some(ball));
        }
        let mut mid_balls: Vec<Option<Ball>> = vec![None; pnts.len()];
        let mut pending = Vec::new();
        for (j, knot, net, mid) in mids {
            k.check_cancelled(OP_FLUSH)?;
            let Some(&(skin, domain)) = nets.get(net) else {
                return Err(SolidError::port_invariant(
                    OP_FLUSH,
                    "no skin runs over a span's middle",
                ));
            };
            let rails = section_rails(solver, k, &mid)?;
            // (a cone that is not finite leaves the span unmeasured: it is split at its knot,
            // as below, and refused only if the values stay not finite to the cap)
            let cone = match EnvelopeCone::at_section(knot, mid.crv_pos(), mid.crv_deriv(), rails) {
                Err(e)
                    if matches!(
                        e.blend_failure(),
                        Some(BlendFailure::SkinMeasureNotFinite { .. })
                    ) =>
                {
                    not_finite_at = Some(knot);
                    unmeasured.push(j);
                    splits.push((j, knot, mid));
                    continue;
                }
                cone => cone?,
            };
            // the section's parameter on the skin: where the skin passes its touch
            // circle's middle, so the skin is measured there and, added as a station at
            // that parameter, the section keeps the skin's own parametrisation (the
            // middle knot is where the stations' centre line, not the skin, puts it)
            let v_mid = 0.5 * (domain.min().y + domain.max().y);
            let near_mid = skin.evaluate_point(k, Point2::new(knot, v_mid))?;
            let on_circle = cone.touch_circle_point_near(near_mid);
            let (lo, hi) = (
                pnts.get(j).map_or(knot, |p| p.curve_parameter),
                pnts.get(j + 1).map_or(knot, |p| p.curve_parameter),
            );
            let solved = skin.local_point_solve::<()>(
                k,
                &domain,
                SolverOperation::Minimize,
                on_circle,
                Point2::new(knot, v_mid),
            )?;
            let at = solved.solution.start.param(0)?;
            // (written to accept: a section off its span, or none found, splits the span
            // at its middle knot unmeasured)
            let in_span = solved.found && lo < at && at < hi;
            if !in_span {
                splits.push((j, knot, mid));
                unmeasured.push(j);
                worst = f64::INFINITY;
                continue;
            }
            let mut held = true;
            for share in SKIN_SHARES {
                let v = domain.min().y + share * (domain.max().y - domain.min().y);
                let off = cone
                    .distance(skin.evaluate_point(k, Point2::new(at, v))?)
                    .abs();
                // (a distance that is not finite proves nothing about the skin either way:
                // the span is split, as a span off its balls is, and the round is refused
                // only if a value stays not finite to the cap)
                if !off.is_finite() {
                    not_finite_at = Some(at);
                    unmeasured.push(j);
                    held = false;
                    continue;
                }
                worst = worst.max(off);
                held &= off <= tol;
            }
            // the samples only steer: a span they pass is kept on its proved bound against the
            // interpolated family R over the whole span (below), and split where it is over
            // the tolerance or not proved
            if let Some(slot) = mid_balls.get_mut(j) {
                *slot = Some(section_ball(mid.crv_pos(), rails, at));
            }
            // ("Certify geometry" off, the samples decide: a span they pass is kept, as the
            // nets of a round are refined by sampling their definition then, §4.7 of
            // docs/definitions-and-certificates.md; the proof below runs only with it on)
            if held && k.uncertified() {
                continue;
            }
            if held {
                let mut mid = mid;
                mid.curve_parameter = at;
                pending.push((j, at, mid, net, domain));
                continue;
            }
            if !held {
                let mut mid = mid;
                mid.curve_parameter = at;
                splits.push((j, at, mid));
            }
        }
        // each span the samples pass, against the closed-form family of balls through the
        // solved ones about it (`skin_bound`): its stations, its middle and, past a station
        // where the round goes on smoothly, the next span's middle
        // (each skin decomposed into its Bézier patches once for all its spans, when its first
        // span is bounded: a skin without them bounds no span)
        let mut patches: Vec<Option<Option<BezierPatches>>> = vec![None; nets.len()];
        for (j, at, mid, net, domain) in pending {
            k.check_cancelled(OP_FLUSH)?;
            let ball = |i: usize| station_balls.get(i).copied().flatten();
            let mut nodes = Vec::new();
            if j > 0 && !corner.get(j).copied().unwrap_or(true) {
                nodes.extend(mid_balls.get(j - 1).copied().flatten());
            }
            nodes.extend(ball(j));
            nodes.extend(mid_balls.get(j).copied().flatten());
            nodes.extend(ball(j + 1));
            if !corner.get(j + 1).copied().unwrap_or(true) {
                nodes.extend(mid_balls.get(j + 1).copied().flatten());
            }
            let (lo, hi) = (
                pnts.get(j).map_or(f64::NAN, |p| p.curve_parameter),
                pnts.get(j + 1).map_or(f64::NAN, |p| p.curve_parameter),
            );
            let bound = match BallFamily::through(&nodes, at, [lo, hi]) {
                Some(family) => {
                    let (Some(slot), Some(&(skin, _))) = (patches.get_mut(net), nets.get(net))
                    else {
                        return Err(SolidError::port_invariant(
                            OP_FLUSH,
                            "no skin runs over a span's middle",
                        ));
                    };
                    let skin = match slot {
                        Some(made) => made.as_ref(),
                        None => slot
                            .insert(match BezierPatches::of(k, skin) {
                                Ok(made) => Some(made),
                                Err(SolidError::Unsupported { .. }) => None,
                                Err(e) => return Err(e),
                            })
                            .as_ref(),
                    };
                    match skin {
                        Some(skin) => skin_bound::span_bound(
                            k,
                            skin,
                            &family,
                            [lo, hi],
                            [domain.min().y, domain.max().y],
                            tol,
                            &binomials,
                            proved,
                        )?,
                        None => f64::INFINITY,
                    }
                }
                None => f64::INFINITY,
            };
            worst = worst.max(bound);
            if !bound.is_finite() {
                unmeasured.push(j);
            }
            // (NaN is not within the tolerance)
            if bound.is_nan() || above(bound, tol) {
                splits.push((j, at, mid));
            }
        }
        // (in span order, as the stations are merged)
        splits.sort_by_key(|(j, ..)| *j);
        solver.reload_surface_offsets()?;
        Ok(SkinCheck {
            splits,
            worst,
            not_finite_at,
            unmeasured,
        })
    }

    /// Step 5 of `FlushCurve`: splits every span more than `2.8` times the size of a
    /// neighbour at its middle, with the solver's section there
    /// ([`Self::solve_mid_point`]), until no span is or the knots have tripled.
    ///
    /// # Errors
    ///
    /// Those of [`Self::solve_mid_point`]; `InvalidInput` for more knots than points.
    fn equalise_spans<S: FilletSolverOps<FilletGeom = G>>(
        &self,
        solver: &mut S,
        k: &Kernel,
        pnts: &mut Vec<TsectPnt>,
        knots: &mut Vec<f64>,
    ) -> Result<()> {
        let mut done = false;
        let maximum_delta_factor = 2.8;
        let orig_num_knots = knots.len();

        // continue to iter until spans are uniformly sized
        while !done {
            done = true;

            // end condition: if knot count is more than tripled
            if knots.len() as f64 > 3.0 * orig_num_knots as f64 {
                break;
            }

            // iter every span
            let mut j = 0usize;
            while j + 1 < knots.len() {
                let kj = knots.get(j).copied().unwrap_or(0.0);
                let kj1 = knots.get(j + 1).copied().unwrap_or(0.0);

                // see if this span should be split
                let mut split = false;
                let span_size = kj1 - kj;

                if j > 0 {
                    // Look at size of previous span
                    let last_span_size = kj - knots.get(j - 1).copied().unwrap_or(0.0);
                    if span_size / last_span_size > maximum_delta_factor {
                        split = true;
                    }
                }

                if j < knots.len() - 2 {
                    // Look at size of next span
                    let next_span_size = knots.get(j + 2).copied().unwrap_or(0.0) - kj1;
                    if span_size / next_span_size > maximum_delta_factor {
                        split = true;
                    }
                }

                if !split {
                    j += 1;
                    continue;
                }

                // Split the span at the midpoint. [Fillet reg 2:229]
                let frac = 0.5;

                // add a mid-span knot value to knot array
                done = false;
                let split_knot = (1.0 - frac) * kj + frac * kj1;
                knots.insert(j + 1, split_knot);

                // 5a. Find 3D intersection point for new knot value
                let (pj, pj1) = match (pnts.get(j), pnts.get(j + 1)) {
                    (Some(a), Some(b)) => (a.clone(), b.clone()),
                    _ => {
                        return Err(SolidError::invalid_input(
                            OP_FLUSH,
                            "more knots than curve points",
                        ))
                    }
                };
                let mid_pnt = self.solve_mid_point(solver, k, &pj, &pj1, frac)?;

                // add the completed mid-span point to the sPnts array
                pnts.insert(j + 1, mid_pnt);
                j += 2;
            }
        }
        Ok(())
    }

    /// Step 5a of `FlushCurve`: the solver's section at share `frac` of the span from
    /// `pj` to `pj1`, on the plane through the interpolated point square to its
    /// interpolated tangent, with its rail values.
    ///
    /// # Errors
    ///
    /// `SM_ERR` when the plane has no solution; those of the solver.
    fn solve_mid_point<S: FilletSolverOps<FilletGeom = G>>(
        &self,
        solver: &mut S,
        k: &Kernel,
        pj: &TsectPnt,
        pj1: &TsectPnt,
        frac: f64,
    ) -> Result<TsectPnt> {
        self.try_solve_mid_point(solver, k, pj, pj1, frac)?
            .ok_or_else(|| {
                SolidError::blend_solver(
                    OP_FLUSH,
                    SolverFailure::CrossSectionPointNotFound {
                        t: (1.0 - frac) * pj.curve_parameter + frac * pj1.curve_parameter,
                    },
                )
            })
    }

    /// [`Self::solve_mid_point`], with `None` where the plane has no solution (not
    /// upstream, #15256: the skin check refuses that case with its own typed failure).
    ///
    /// # Errors
    ///
    /// Those of the solver.
    fn try_solve_mid_point<S: FilletSolverOps<FilletGeom = G>>(
        &self,
        solver: &mut S,
        k: &Kernel,
        pj: &TsectPnt,
        pj1: &TsectPnt,
        frac: f64,
    ) -> Result<Option<TsectPnt>> {
        let uv_domains = self.base.base.uv_domains;
        let curve_trace_direction = self.base.base.curve_trace_direction;
        let mut mid_pnt = TsectPnt::new();
        find_guess_mid_tsect_pnt(pj, pj1, frac, &mut mid_pnt);

        let plane_orig = mid_pnt.crv_pos();
        let uv1 = mid_pnt.uv_pos(SrfIndex::First);
        let uv2 = mid_pnt.uv_pos(SrfIndex::Second);
        let plane_normal = mid_pnt.crv_deriv().unitize()?;

        // find filletPoint on given plane satisfying geometry
        //   requirements implemented in derived SmFilletSolver class
        let found_solution = solver.point_on_plane_solve(
            k,
            plane_orig,
            plane_normal,
            &uv_domains[0],
            &uv_domains[1],
            uv1,
            uv2,
            &mut mid_pnt,
        )?;
        if !found_solution {
            return Ok(None);
        }

        // save the rail UVCurve points for the new mid-span point
        let uvs = [
            mid_pnt.uv_pos(SrfIndex::First),
            mid_pnt.uv_pos(SrfIndex::Second),
        ];

        // get the rail 3DCurve sample values
        solver.compute_point_values(
            k,
            uvs,
            &uv_domains[0],
            &uv_domains[1],
            curve_trace_direction,
            &mut mid_pnt,
            Some(pj),
        )?;

        Ok(Some(mid_pnt))
    }

    /// Steps 5b to 10 of `FlushCurve` over the stations `pnts` at `knots`: the centre
    /// line, the rails and their UV curves, smoothed by a smoothing self-intersection
    /// handler, and the fillet surface (with the pieces a round whose law has corners
    /// keeps); the curve's type and deviation are appended to `out`. Leaves the solver's
    /// offsets at zero.
    ///
    /// # Errors
    ///
    /// As `FlushCurve`'s steps.
    #[allow(clippy::too_many_lines)]
    fn build_flush_geometry<S: FilletSolverOps<FilletGeom = G>>(
        &self,
        solver: &mut S,
        k: &Kernel,
        pseudo: &mut FilletBrep,
        pnts: &[TsectPnt],
        knots: &[f64],
        out: &mut TsectCurves,
    ) -> Result<FlushGeometry<G>> {
        let uv_domains = self.base.base.uv_domains;
        let mut ctrl_pts_3d: Vec<Point3> = Vec::new();
        let mut uv_ctrl_pts: [Vec<Point3>; 2] = [Vec::new(), Vec::new()];
        let mut rail_ctrl_pts_3d: [Vec<Point3>; 2] = [Vec::new(), Vec::new()];

        let mut curve_type = TsectCurveType::Crossing;
        let mut max_deviation = 0.0;
        let mut max_angle = 0.0;

        // 5b. SolidCraft (the fork's 6eecf04): where the fillet radius has a corner, the
        //     center curve and rails turn. A point there carries the average of the
        //     tangents of the two sides; the span that ends there takes the tangents from
        //     before the corner (`incoming`), the span that starts there those from after
        //     it, so the curves keep the turn.
        let mut incoming: Vec<Option<TsectPnt>> = Vec::new();
        let mut pnts = pnts.to_vec();
        let count = pnts.len();
        for (kk, slot) in pnts.iter_mut().enumerate() {
            let mut point_in = None;
            if kk > 0 && kk + 1 < count && solver.is_at_radius_corner(slot) {
                let mut point_out = slot.clone();
                let mut before = slot.clone();
                let b_in = one_sided_tangents(solver, k, &uv_domains, -1.0, &mut before)?;
                let b_out = one_sided_tangents(solver, k, &uv_domains, 1.0, &mut point_out)?;
                if b_in && b_out {
                    point_in = Some(before);
                    take_tangents(slot, &point_out);
                }
            }
            incoming.push(point_in);
        }

        // set the stored fillet-surface OffsetDistances to 0.0
        solver.set_surfaces_to_zero_offset()?;

        // 6. for every offset-surface xsect curve sample point span
        // build center-line, rail UVCurves, and rail 3DCurves control-point arrays
        // all with the same parameterization
        for (i, pair) in pnts.windows(2).enumerate() {
            let [tsp_last, tsp_curr] = pair else {
                continue;
            };
            // the end tangents of this span (the incoming ones at a radius corner)
            let tsp_end = incoming
                .get(i + 1)
                .and_then(Option::as_ref)
                .unwrap_or(tsp_curr);

            // save max angle between offset surfaces along xsect curve sample points
            max_angle = max2(max_angle, tsp_curr.tangent_plane_angle_rad);

            // If we have a tangent curve set that curve type
            if i == 0 && tsp_curr.point_type == IntersectionPointType::TangentCurve {
                curve_type = TsectCurveType::Tangent;
            }

            // Collect maximum deviation
            if tsp_last.deviation > max_deviation {
                max_deviation = tsp_last.deviation;
            }
            if tsp_curr.deviation > max_deviation {
                max_deviation = tsp_curr.deviation;
            }

            // let dScale = span parameter length
            let scale = tsp_curr.curve_parameter - tsp_last.curve_parameter;

            // for the CenterLine
            let p1 = tsp_last.crv_pos();
            let p4 = tsp_curr.crv_pos();
            let d1 = tsp_last.crv_deriv() * scale;
            let d2 = tsp_end.crv_deriv() * scale;

            // Hermite to Bezier
            let p2 = p1 + d1 / 3.0;
            let p3 = p4 - d2 / 3.0;

            // for the first span - add the start control point to the s3DCtrlPts array
            if ctrl_pts_3d.is_empty() {
                ctrl_pts_3d.push(p1);
            }

            // now add the span's last 3 control points to the s3DCtrlPts array
            ctrl_pts_3d.push(p2);
            ctrl_pts_3d.push(p3);
            ctrl_pts_3d.push(p4);

            // for both surface rail curves - build the rail curves
            for (rail, s) in SRFS.into_iter().enumerate() {
                let uv1 = tsp_last.uv_pos(s);
                let uv4 = tsp_curr.uv_pos(s);
                let mut der1 = tsp_last.uv_deriv(s) * scale;
                let mut der2 = tsp_end.uv_deriv(s) * scale;
                if let Some(base) = solver.rail_base_surface(rail) {
                    if i == 0 {
                        der1 = inward_rail_tangent(k, base, uv1, uv4, der1)?;
                    }
                    if i + 2 == count {
                        der2 = -inward_rail_tangent(k, base, uv4, uv1, -der2)?;
                    }
                }

                // Convert from Hermite to Bezier.
                let uv2 = uv1 + der1 / 3.0;
                let uv3 = uv4 - der2 / 3.0;

                let (Some(uv_pts), Some(pts_3d)) =
                    (uv_ctrl_pts.get_mut(rail), rail_ctrl_pts_3d.get_mut(rail))
                else {
                    continue;
                };

                // for the first span - add the start control point
                if uv_pts.is_empty() {
                    uv_pts.push(Vec3::from(uv1));
                }

                // now add the span's last 3 control points
                uv_pts.push(Vec3::from(uv2));
                uv_pts.push(Vec3::from(uv3));
                uv_pts.push(Vec3::from(uv4));

                // Now lift the point and derivatives of UV curves into 3D on the zero offset surface.
                let (pnt, du, dv) =
                    solver.rail_surface_evaluate_1st_derivatives(k, rail, tsp_last.uv_pos(s))?;
                let p13d = pnt;
                let d13d = du * der1.x + dv * der1.y;

                let (pnt, du, dv) =
                    solver.rail_surface_evaluate_1st_derivatives(k, rail, tsp_curr.uv_pos(s))?;
                let p43d = pnt;
                let d23d = du * der2.x + dv * der2.y;

                // Convert from Hermite to Bezier.
                let p23d = p13d + d13d / 3.0;
                let p33d = p43d - d23d / 3.0;
                if pts_3d.is_empty() {
                    pts_3d.push(p13d);
                }

                pts_3d.push(p23d);
                pts_3d.push(p33d);
                pts_3d.push(p43d);
            }
        }

        // 7. convert control-point/knot Arrays into SmBsplineCurves
        let mut curves_3d: Vec<BSplineCurve> = Vec::new();
        let mut surface1_uv_curves: Vec<BSplineCurve> = Vec::new();
        let mut surface2_uv_curves: Vec<BSplineCurve> = Vec::new();
        let [uv_ctrl_pts0, uv_ctrl_pts1] = &uv_ctrl_pts;
        let [rail_pts0, rail_pts1] = &rail_ctrl_pts_3d;
        flush_crv(3, &ctrl_pts_3d, knots, &mut curves_3d)?;
        flush_crv(2, uv_ctrl_pts0, knots, &mut surface1_uv_curves)?;
        flush_crv(2, uv_ctrl_pts1, knots, &mut surface2_uv_curves)?;
        flush_crv(3, rail_pts0, knots, &mut curves_3d)?;
        flush_crv(3, rail_pts1, knots, &mut curves_3d)?;
        out.deviations.push(max_deviation);
        out.curve_types.push(curve_type);

        // 8. Select target pFilletGeom to Modify
        let fillet_geom = match &self.curr_fillet_geom {
            Some(g) => g.clone(),
            None => solver.last_fillet_geom()?,
        };

        // 9. when self-intersection checking/correcting is on
        if let Some(algorithm) = solver.self_intersection_handler()? {
            if algorithm == HandlingAlgorithmType::Smoothing {
                let smoothed = solver.smooth_out_intersection(
                    k,
                    pseudo,
                    &fillet_geom,
                    &mut curves_3d,
                    &mut surface1_uv_curves,
                    &mut surface2_uv_curves,
                );
                if let Err(e) = smoothed {
                    if e.is_unported_or_cancelled() {
                        return Err(e);
                    }
                    solver.set_status(FilStatus::SelfIntHandlingFailure)?;
                    return Err(Failure::new(
                        OP_FLUSH,
                        BlendFailure::Trace(TraceFailure::SmoothingFailed),
                    )
                    .caused_by(e)
                    .into_error());
                }
            }
        }

        // get (the potentially modified) rail curves, their UVTrimCurves, and the Centerline.
        // Step 8 (flush_crv) built each from two or more points and the kernel's smoothing
        // handler writes back every curve it takes, but `smooth_out_intersection` is a
        // method of the pub trait a caller's solver implements
        let smoothed_curve_missing =
            || SolidError::blend_trace(OP_FLUSH, TraceFailure::SmoothedCurveMissing);
        let mut uv1 = surface1_uv_curves
            .pop()
            .ok_or_else(smoothed_curve_missing)?;
        let mut uv2 = surface2_uv_curves
            .pop()
            .ok_or_else(smoothed_curve_missing)?;
        let mut curve2 = curves_3d.pop().ok_or_else(smoothed_curve_missing)?;
        let mut curve1 = curves_3d.pop().ok_or_else(smoothed_curve_missing)?;
        let mut center_line = curves_3d.pop().ok_or_else(smoothed_curve_missing)?;

        // 10. Generate the fillet surface from the rail curves and centerline
        let mut fillet_surface = None;
        let mut kept = None;
        if solver.has_surface_generator()? {
            let created = solver.create_fillet_surface(
                k,
                &mut center_line,
                &mut curve1,
                &mut curve2,
                &pnts,
                &mut uv1,
                &mut uv2,
            );
            let (s, pieces) = match created {
                Ok(v) => v,
                Err(e) if e.is_unported_or_cancelled() => return Err(e),
                Err(e) => {
                    return Err(Failure::new(
                        OP_FLUSH,
                        BlendFailure::Trace(TraceFailure::SkinningFailed),
                    )
                    .caused_by(e)
                    .into_error());
                }
            };
            fillet_surface = s;
            kept = pieces;
        }

        Ok(FlushGeometry {
            fillet_geom,
            center_line,
            curve1,
            curve2,
            uv1,
            uv2,
            fillet_surface,
            kept,
        })
    }

    /// `EvaluateLawPoint`: the solver's point on the plane through `plane_origin`
    /// with normal `plane_normal` near `uv0`, `uv1`: its curve parameter (user double
    /// 0) and UV points. The law arguments are unused upstream; whether a solution was
    /// found is not checked (a default point's values are returned).
    ///
    /// # Errors
    ///
    /// The solver's.
    #[allow(clippy::too_many_arguments)]
    pub fn evaluate_law_point<S: FilletSolverOps<FilletGeom = G>, L: ?Sized>(
        &self,
        solver: &mut S,
        k: &Kernel,
        _parameter: f64,
        uv0: Point2,
        uv1: Point2,
        _law: &L,
        _law_orient: bool,
        _point_curve_interval: &Extent1d,
        _surface_orientations: [f64; 2],
        plane_origin: Point3,
        plane_normal: Vec3,
    ) -> Result<(f64, [Point2; 2])> {
        let si = &self.base.base;
        let mut tmp_pnt = TsectPnt::new();

        // find filletPoint on given plane
        let _found_solution = solver.point_on_plane_solve(
            k,
            plane_origin,
            plane_normal,
            &si.uv_domains[0],
            &si.uv_domains[1],
            uv0,
            uv1,
            &mut tmp_pnt,
        )?;

        // set output
        let uvs = [
            tmp_pnt.uv_pos(SrfIndex::First),
            tmp_pnt.uv_pos(SrfIndex::Second),
        ];
        let curve_param = tmp_pnt.user_doubles.first().copied().unwrap_or(0.0);
        Ok((curve_param, uvs))
    }

    /// `DoPointIntersection` (the `SmSurfaceIntersector` method, not overridden) run
    /// on this intersector: the base driver of `intersect::surface_intersector::p4`
    /// with its virtual calls dispatched to this class's overrides ([`FilletDispatch`]):
    /// `ComputePointValues` and `ComputeNextPoint` step through `solver`, and
    /// `FlushCurve` stores the traced curves in the current (else the solver's last)
    /// fillet geometry of `pseudo`.
    ///
    /// # Errors
    ///
    /// As the base `DoPointIntersection`, with the errors of the overrides.
    pub fn do_point_intersection<S: FilletSolverOps<FilletGeom = G>>(
        &mut self,
        solver: &mut S,
        pseudo: &mut FilletBrep,
        k: &Kernel,
        points: &[TsectId],
        opts: &PointIntersectionOptions,
    ) -> Result<IntersectionCurve> {
        do_point_intersection_with(
            &mut FilletDispatch {
                intersector: self,
                solver,
                pseudo,
            },
            k,
            points,
            opts,
        )
    }

    /// `DoLawIntersection` (the `SmSurfaceIntersector` method, not overridden) run on
    /// this intersector: the base driver of `intersect::surface_intersector::p4` with
    /// its virtual calls dispatched to this class's overrides ([`FilletDispatch`]):
    /// `EvaluateLawPoint` solves the solver's point on each section plane (the law is
    /// not evaluated), `ComputePointValuesDelta` and `TestSpanAccuracy` evaluate
    /// through `solver`, and `FlushCurve` stores the traced curve in the current (else
    /// the solver's last) fillet geometry of `pseudo`.
    ///
    /// # Errors
    ///
    /// As the base `DoLawIntersection`, with the errors of the overrides.
    pub fn do_law_intersection<S: FilletSolverOps<FilletGeom = G>>(
        &mut self,
        solver: &mut S,
        pseudo: &mut FilletBrep,
        k: &Kernel,
        points: &[TsectId],
        opts: &LawIntersectionOptions<'_>,
        law: &mut FilletLaw,
    ) -> Result<IntersectionCurve> {
        do_law_intersection_with(
            &mut FilletDispatch {
                intersector: self,
                solver,
                pseudo,
            },
            k,
            points,
            opts,
            law,
        )
    }
}

/// `SmFilletIntersector` seen through its `SmSurfaceIntersector` virtuals: the fillet
/// intersector, the solver its overrides take as an argument and the pseudo B-rep
/// `FlushCurve` writes the fillet geometry into. The base drivers
/// (`DoPointIntersection`, `TraceCurve`, `TestPoint`) run on it as upstream runs them
/// on `*this`.
#[derive(Debug)]
pub struct FilletDispatch<'a, 's, 't, O, G, S> {
    /// The fillet intersector.
    pub intersector: &'a mut FilletIntersector<'s, 't, O, G>,
    /// `m_rFilletSolver`.
    pub solver: &'a mut S,
    /// The pseudo B-rep holding the solver's fillet geometries.
    pub pseudo: &'a mut FilletBrep,
}

impl<'s, 't, O, G, S> IntersectorVirtuals<'s> for FilletDispatch<'_, 's, 't, O, G, S>
where
    O: SolutionObject + 't,
    G: Clone,
    S: FilletSolverOps<FilletGeom = G>,
{
    fn intersector(&self) -> &SurfaceIntersector<'s> {
        &self.intersector.base.base
    }

    fn intersector_mut(&mut self) -> &mut SurfaceIntersector<'s> {
        &mut self.intersector.base.base
    }

    /// [`FilletIntersector::compute_point_values`].
    fn compute_point_values(
        &mut self,
        k: &Kernel,
        uv_values: [Point2; 2],
        point: &mut TsectPnt,
        previous: Option<&TsectPnt>,
        step_size: Option<f64>,
    ) -> Result<()> {
        self.intersector
            .compute_point_values(self.solver, k, uv_values, point, previous, step_size)
    }

    /// [`FilletIntersector::compute_next_point`].
    fn compute_next_point(
        &mut self,
        k: &Kernel,
        prev: TsectId,
        step_size: f64,
        next: TsectId,
    ) -> Result<NextPoint> {
        self.intersector
            .compute_next_point(self.solver, k, prev, step_size, next)
    }

    /// [`FilletIntersector::flush_curve`], its failure noted
    /// ([`FilletIntersector::flush_curve_noting`]).
    fn flush_curve(&mut self, k: &Kernel, out: &mut TsectCurves) -> Result<()> {
        self.intersector
            .flush_curve_noting(self.solver, k, self.pseudo, out)
    }

    /// [`FilletIntersector::evaluate_law_point`] (the law arguments are unused).
    fn evaluate_law_point(
        &mut self,
        k: &Kernel,
        parameter: f64,
        uv0: Point2,
        uv1: Point2,
        law: &mut FilletLaw,
        law_orient: bool,
        point_curve_interval: &Extent1d,
        surface_orientations: [f64; 2],
        plane_origin: Point3,
        plane_normal: Vec3,
    ) -> Result<(Option<f64>, [Point2; 2])> {
        let (curve_param, uvs) = self.intersector.evaluate_law_point(
            self.solver,
            k,
            parameter,
            uv0,
            uv1,
            &*law,
            law_orient,
            point_curve_interval,
            surface_orientations,
            plane_origin,
            plane_normal,
        )?;
        Ok((Some(curve_param), uvs))
    }

    /// [`FilletIntersector::compute_point_values_delta`].
    fn compute_point_values_delta(
        &mut self,
        k: &Kernel,
        uv_values: [Point2; 2],
        uv_values_delta: [Point2; 2],
        point: &mut TsectPnt,
        delta: &mut TsectPnt,
    ) -> Result<()> {
        self.intersector.compute_point_values_delta(
            self.solver,
            k,
            uv_values,
            uv_values_delta,
            point,
            delta,
        )
    }

    /// [`FilletIntersector::test_span_accuracy`].
    fn test_span_accuracy(
        &mut self,
        k: &Kernel,
        point: TsectId,
        next: TsectId,
        mid: Option<TsectId>,
    ) -> Result<SpanAccuracy> {
        self.intersector
            .test_span_accuracy(self.solver, k, point, next, mid)
    }

    /// Not upstream (#21179): a step that ends at a corner of the radius law
    /// ([`FilletIntersector::land_on_radius_corner`]) ends on the through point made at that
    /// corner: both points lie at a corner of the law, within the trace's tolerance of each
    /// other (which corner) and within half the domains' sizes in UV (which turn of a closed
    /// surface).
    fn landed_on_through_point(&mut self, next: TsectId, through: TsectId) -> Result<bool> {
        let si = &self.intersector.base.base;
        let (next, through) = (si.point(next)?, si.point(through)?);
        if !(self.solver.is_at_radius_corner(next) && self.solver.is_at_radius_corner(through)) {
            return Ok(false);
        }
        Ok(next
            .crv_pos()
            .closer_than(si.this_approx_tol_3d, through.crv_pos())
            && SRFS.iter().zip(&si.uv_domains).all(|(&s, domain)| {
                next.uv_pos(s).distance(through.uv_pos(s)) < domain.size().length() / 2.0
            }))
    }
}

/// The 3D Hermite rail span of a UV span on its surface: the end points and
/// derivatives of the mapped curve; with `adjust`, the derivatives taken at the
/// interior parameters `0.001` and `0.999` instead.
fn rail_hermite(k: &Kernel, map: &CrvOnSurf, adjust: bool) -> Result<HermiteCurve> {
    let ivl = map.natural_interval();
    let [p0, mut d0] = eval1(k, map, ivl.min())?;
    let [p1, mut d1] = eval1(k, map, ivl.max())?;

    // If we had to find the uv curve derivs by divided differences (above),
    // set 3d curve derivs from nearby internal points.
    if adjust {
        let [_, da] = eval1(k, map, ivl.evaluate(0.001))?;
        let [_, db] = eval1(k, map, ivl.evaluate(0.999))?;
        d0 = da;
        d1 = db;
    }

    Ok(HermiteCurve::new(p0, d0, p1, d1, 3))
}

/// `sm_OneSidedTangents` (the fork's 6eecf04, not upstream): `point`'s tangents from one
/// side only, from a small step (`1e-5`, as `ComputePointValues` steps) backward
/// (`side < 0`) or forward along the trace: the direction to the stepped point's centre
/// (the middle of its two contacts on the solver's offset surfaces, evaluated before
/// anything resets the offsets), then `ComputeUVVectors`. Where the radius has a corner
/// the curves turn, and `ComputePointValues`' central difference averages the two sides.
/// `false` (and `point` unchanged) when the step finds no point or a point on top of this
/// one.
///
/// The contacts are read with `Evaluate1stDerivatives` (the fork: `EvaluatePoint`), the one
/// evaluation of the offset surfaces the intersector's solver interface offers.
///
/// # Errors
///
/// Those of `StepSolve`, the evaluations, `Unitize` and `ComputeUVVectors`.
fn one_sided_tangents<S: FilletSolverOps>(
    solver: &mut S,
    k: &Kernel,
    uv_domains: &[Extent2d; 2],
    side: f64,
    point: &mut TsectPnt,
) -> Result<bool> {
    let mut d_step = if side < 0.0 { -1.0e-5 } else { 1.0e-5 };
    let mut stepped = TsectPnt::new();
    let mut flags = StepSolve::default();
    solver.step_solve(
        k,
        point,
        &mut d_step,
        &uv_domains[0],
        &uv_domains[1],
        &mut flags,
        &mut stepped,
    )?;
    if !flags.found_answer {
        return Ok(false);
    }

    // the stepped point on the center curve, evaluated before anything resets the offsets
    let (p0, _, _) =
        solver.rail_surface_evaluate_1st_derivatives(k, 0, stepped.uv_pos(SrfIndex::First))?;
    let (p1, _, _) =
        solver.rail_surface_evaluate_1st_derivatives(k, 1, stepped.uv_pos(SrfIndex::Second))?;
    let mut diff = (p0 + p1) / 2.0 - point.crv_pos();
    if side < 0.0 {
        diff = -diff;
    }
    if diff.length_squared() < EFF_ZERO_SQ {
        return Ok(false);
    }
    *point.crv_deriv_mut() = diff.unitize()?;
    solver.compute_uv_vectors(k, point)?;
    Ok(true)
}

/// The fork's copy of a point's curve and uv tangents (`CrvDeriv()`, `UVDeriv(0)`,
/// `UVDeriv(1)`) from `from` into `to`.
fn take_tangents(to: &mut TsectPnt, from: &TsectPnt) {
    *to.crv_deriv_mut() = from.crv_deriv();
    for s in SRFS {
        *to.uv_deriv_mut(s) = from.uv_deriv(s);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blend::fillet_custom_solver::{OffsetSurface, SurfaceId};
    use crate::intersect::adv_surface_intersector::NoSurfaceHandle;
    use crate::nurbs::b_spline_surface::BSplineSurface;
    use crate::surface::offset_surface::SS_UNKNOWN;

    fn bilinear(p: [[f64; 3]; 4]) -> Surface {
        let [a, b, c, d] = p.map(Vec3::from);
        Surface::from(BSplineSurface::create_bilinear_surface(a, b, c, d).unwrap())
    }

    fn solver(a: &Surface, b: &Surface) -> ConstantRadiusAssistedFs {
        let k = Kernel::default();
        ConstantRadiusAssistedFs::from_parts(
            0.001,
            0.5,
            0.03,
            [1.0, 2.0],
            [
                Some(
                    OffsetSurface::new(&k, 1.0, a.clone(), SurfaceId::Free(0), SS_UNKNOWN).unwrap(),
                ),
                Some(
                    OffsetSurface::new(&k, -2.0, b.clone(), SurfaceId::Free(1), SS_UNKNOWN)
                        .unwrap(),
                ),
            ],
            [1.0, -1.0],
            [None, None],
        )
    }

    fn pnt(uv0: [f64; 2], uv1: [f64; 2], d: [f64; 3], t: f64) -> TsectPnt {
        let mut p = TsectPnt::new();
        p.point_type = IntersectionPointType::Crossing;
        *p.uv_pos_mut(SrfIndex::First) = Point2::new(uv0[0], uv0[1]);
        *p.uv_pos_mut(SrfIndex::Second) = Point2::new(uv1[0], uv1[1]);
        *p.uv_deriv_mut(SrfIndex::First) = Vec2::new(1.0, 0.0);
        *p.uv_deriv_mut(SrfIndex::Second) = Vec2::new(1.0, 0.0);
        *p.crv_pos_mut() = Vec3::new(uv0[0], 0.0, 0.0);
        *p.crv_deriv_mut() = Vec3::from(d);
        p.curve_parameter = t;
        p
    }

    fn surfaces() -> (Surface, Surface) {
        (
            bilinear([
                [0.0, 0.0, 0.0],
                [1.0, 0.0, 0.0],
                [0.0, 1.0, 0.0],
                [1.0, 1.0, 0.0],
            ]),
            bilinear([
                [0.0, 0.0, 0.0],
                [0.0, 0.0, 1.0],
                [1.0, 0.0, 0.0],
                [1.0, 0.0, 1.0],
            ]),
        )
    }

    /// Of the stations within a half of a hundredth of an end one is kept, the furthest in: over
    /// 0 to 10 those before 0.05 and after 9.95. A trace with none crowded keeps its ends, and one
    /// that is all in the crowds is left as it is.
    #[test]
    fn stations_crowded_at_a_traces_ends_are_cut_to_the_one_furthest_in() {
        let kept = |ts: &[f64]| {
            let pnts = ts
                .iter()
                .map(|&t| {
                    let mut p = TsectPnt::new();
                    p.curve_parameter = t;
                    p
                })
                .collect();
            uncrowded(pnts)
                .iter()
                .map(|p| p.curve_parameter)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            kept(&[0.0, 1e-8, 4e-6, 0.04, 0.06, 5.0, 9.94, 9.96, 9.9999, 10.0]),
            [0.04, 0.06, 5.0, 9.94, 9.96]
        );
        assert_eq!(kept(&[0.0, 5.0, 10.0]), [0.0, 5.0, 10.0]);
        assert_eq!(kept(&[0.0, 0.01, 10.0]), [0.0, 0.01, 10.0]);
        assert!(kept(&[]).is_empty());
    }

    /// Planar supports meeting on the x axis, with the slanted end `x = -y/2`.
    /// Their exact ball feet are `(s,r,0)` and `(s,0,r)`, with
    /// `r = 4 - 2(1-s/80)^3`. The first foot over either support is at s=0 in this
    /// station list. The half-contact-distance margin is `r/sqrt(2)`, so the
    /// bracketing stations kept by the run-on cut are s=-2 and s=84. In particular
    /// s=-18 (radius 0.32346875) must not be skinned. Mirroring and swapping the
    /// supports preserve this geometric enclosure. Without the repaired gate the
    /// caller has no shortened run-on at its skin refusal and keeps the whole list.
    #[test]
    fn a_supplied_smooth_law_keeps_the_slanted_end_but_not_its_distant_run_on() {
        use crate::blend::fillet_law::{FilletLaw, RunOn};
        use crate::blend::fillet_solver::p4::IntersectorSolver;
        use crate::blend::fillet_standard_solver::p1::VariableRadiusFs;

        let k = Kernel::default();
        for (mirror, swapped) in [(false, false), (true, false), (true, true)] {
            let sign = if mirror { -1.0 } else { 1.0 };
            let a = bilinear([
                [0.0, 0.0, 0.0],
                [80.0, 0.0, 0.0],
                [-10.0, 20.0 * sign, 0.0],
                [70.0, 20.0 * sign, 0.0],
            ]);
            let b = bilinear([
                [0.0, 0.0, 0.0],
                [80.0, 0.0, 0.0],
                [0.0, 0.0, 20.0],
                [80.0, 0.0, 20.0],
            ]);
            let (a, b) = if swapped { (b, a) } else { (a, b) };
            let mut pseudo = FilletBrep::new();
            let mut vr = VariableRadiusFs::from_surfaces(
                &k,
                &mut pseudo,
                crate::blend::fillet_geom::p1::FilletSolverId(0),
                1e-6,
                1e-3,
                1e-6,
                [
                    (a.clone(), SurfaceId::Free(0)),
                    (b.clone(), SurfaceId::Free(1)),
                ],
                [1.0, -1.0],
                Curve::from(BSplineCurve::create_line_segment(3, Point3::ZERO, Point3::X).unwrap()),
                FilletLaw::of_radii(
                    3,
                    &[0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
                    &[2.0, 4.0, 4.0, 4.0],
                    false,
                )
                .unwrap()
                .with_run_on(RunOn::PerEnd),
                false,
            )
            .unwrap();
            // The adapter reads only the presence of this handle, not its topology.
            vr.curve_based.solver.edgeuses =
                [Some(crate::topology::EdgeuseId::from_index(0)), None];
            let mut adapter = IntersectorSolver::new(&mut vr, [&a, &b]).unwrap();
            let pnts: Vec<_> = [
                -18.0_f64, -12.0, -4.0, -2.0, -1.0, 0.0, 40.0, 80.0, 82.0, 84.0, 90.0,
            ]
            .into_iter()
            .map(|s| {
                let r = 4.0 - 2.0 * (1.0 - s / 80.0) * (1.0 - s / 80.0) * (1.0 - s / 80.0);
                let top = [(s + 0.5 * r) / 80.0, r / 20.0];
                let wall = [s / 80.0, r / 20.0];
                let (u, v) = if swapped { (wall, top) } else { (top, wall) };
                pnt(u, v, [1.0, 0.0, 0.0], s)
            })
            .collect();
            let kept = unused_run_on(&mut adapter, &k, &pnts).unwrap().unwrap();
            assert_eq!(kept.first().unwrap().curve_parameter, -2.0);
            assert_eq!(kept.last().unwrap().curve_parameter, 84.0);
            // Neighbors: a successful held round is never shortened, and a corner
            // without an edge law has no input-face end to cut this way.
            vr.law.run_on = RunOn::Held;
            let mut adapter = IntersectorSolver::new(&mut vr, [&a, &b]).unwrap();
            assert!(unused_run_on(&mut adapter, &k, &pnts).unwrap().is_none());
            vr.law.run_on = RunOn::PerEnd;
            vr.curve_based.solver.edgeuses = [None, None];
            let mut adapter = IntersectorSolver::new(&mut vr, [&a, &b]).unwrap();
            assert!(unused_run_on(&mut adapter, &k, &pnts).unwrap().is_none());
        }
    }

    /// A caller's solver built by `from_parts` has no surface generator: asking it for
    /// the fillet surface through the pub trait is the caller's input, not a defect.
    #[test]
    fn a_solver_without_a_generator_refuses_the_fillet_surface() {
        let k = Kernel::default();
        let (a, b) = surfaces();
        let mut s = solver(&a, &b);
        assert!(!s.has_surface_generator().unwrap());
        let line = |y: f64| {
            BSplineCurve::create_line_segment(3, Vec3::new(0.0, y, 0.0), Vec3::new(1.0, y, 0.0))
                .unwrap()
        };
        let (mut center, mut c1, mut c2) = (line(0.0), line(1.0), line(2.0));
        let (mut uv1, mut uv2) = (line(0.0), line(0.0));
        let e = s
            .create_fillet_surface(&k, &mut center, &mut c1, &mut c2, &[], &mut uv1, &mut uv2)
            .unwrap_err();
        assert_eq!(
            e,
            SolidError::blend_trace(
                "blend::fillet_intersector::create_fillet_surface",
                TraceFailure::SurfaceGeneratorMissing,
            )
        );
        assert_eq!(e.kind(), crate::error::ErrorKind::InvalidInput);
        assert!(!e.is_defect());
        assert_eq!(e.sm_status(), Some(crate::error::SM_ERR_NULL_POINTER));
    }

    #[test]
    fn construction_and_flags() {
        let k = &Kernel::default();
        let (a, b) = surfaces();
        let d = Extent2d::from_bounds(-1.0, -1.0, 2.0, 2.0);
        let mut fi: FilletIntersector<'_, '_, NoSurfaceHandle, ()> =
            FilletIntersector::new(k, &a, &d, &b, &d, None).unwrap();
        assert!(!fi.base.base.do_boundary_point_on_curve_test);
        // the fillet flag keeps domains beyond the natural ones
        assert_eq!(fi.base.base.uv_domains[0], d);
        assert!(fi.is_kind_of(TYPE));
        assert!(!fi.is_kind_of(7));
        assert!(!fi.self_intersect());
        fi.set_self_intersect(true);
        assert!(fi.self_intersect());
        assert!(!fi.is_curr_fillet_touch_boundary());
        assert!(fi.curr_fillet_geom().is_none());
    }

    #[test]
    fn span_rejects_large_turn_and_keeps_offsets() {
        let k = &Kernel::default();
        let (a, b) = surfaces();
        let d = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let mut s = solver(&a, &b);
        let mut fi: FilletIntersector<'_, '_, NoSurfaceHandle, FilletGeomId> =
            FilletIntersector::new(k, &a, &d, &b, &d, None).unwrap();
        let p = fi
            .base
            .base
            .alloc_point(pnt([0.1, 0.0], [0.1, 0.0], [1.0, 0.0, 0.0], 0.0));
        let mut n = pnt([0.2, 0.0], [0.2, 0.0], [0.0, 1.0, 0.0], 0.1);
        n.point_type = IntersectionPointType::Singularity;
        let n = fi.base.base.alloc_point(n);
        let r = fi
            .test_span_accuracy(&mut s, &Kernel::default(), p, n, None)
            .unwrap();
        assert!(!r.found_good_point);
        assert!((r.angle_found_rad - core::f64::consts::FRAC_PI_2).abs() < 1e-12);
        assert_eq!(
            fi.base.base.point(n).unwrap().point_type,
            IntersectionPointType::Crossing
        );
        // a zero next tangent is SM_ERR: a typed blend failure with the status of the bare
        // `Upstream` it replaced (#13790)
        let z = fi
            .base
            .base
            .alloc_point(pnt([0.2, 0.0], [0.2, 0.0], [0.0, 0.0, 0.0], 0.1));
        let e = fi
            .test_span_accuracy(&mut s, &Kernel::default(), p, z, None)
            .unwrap_err();
        assert_eq!(
            e,
            SolidError::blend_trace(OP_SPAN, TraceFailure::SectionTangentZero { t: 0.1 })
        );
        assert_eq!(e.sm_status(), Some(crate::error::SM_ERR));
        assert_eq!(e.upstream_status(), Some(crate::error::SM_ERR));
        assert_eq!(s.surface(0).unwrap().offset_distance(), 1.0);
    }

    #[test]
    fn span_accepts_straight_line_on_planes() {
        let k = &Kernel::default();
        let (a, b) = surfaces();
        let d = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let mut s = solver(&a, &b);
        let mut fi: FilletIntersector<'_, '_, NoSurfaceHandle, FilletGeomId> =
            FilletIntersector::new(k, &a, &d, &b, &d, None).unwrap();
        let p = fi
            .base
            .base
            .alloc_point(pnt([0.1, 0.0], [0.1, 0.0], [1.0, 0.0, 0.0], 0.0));
        let n = fi
            .base
            .base
            .alloc_point(pnt([0.2, 0.0], [0.2, 0.0], [1.0, 0.0, 0.0], 0.1));
        let m = fi
            .base
            .base
            .alloc_point(pnt([0.15, 0.0], [0.15, 0.0], [1.0, 0.0, 0.0], 0.05));
        let r = fi
            .test_span_accuracy(&mut s, &Kernel::default(), p, n, Some(m))
            .unwrap();
        assert!(r.found_good_point);
        assert!(r.deviation_found.is_none());
        // offsets restored
        assert_eq!(s.surface(0).unwrap().offset_distance(), 1.0);
        assert_eq!(s.surface(1).unwrap().offset_distance(), -2.0);
        assert_eq!(s.solver.saved_offsets, [1.0, -2.0]);
    }

    #[test]
    fn next_point_needs_a_crossing() {
        let k = &Kernel::default();
        let (a, b) = surfaces();
        let d = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let mut s = solver(&a, &b);
        let mut fi: FilletIntersector<'_, '_, NoSurfaceHandle, FilletGeomId> =
            FilletIntersector::new(k, &a, &d, &b, &d, None).unwrap();
        let mut t = pnt([0.1, 0.0], [0.1, 0.0], [1.0, 0.0, 0.0], 0.0);
        t.point_type = IntersectionPointType::TangentCurve;
        let p = fi.base.base.alloc_point(t);
        let n = fi.base.base.alloc_point(TsectPnt::new());
        let r = fi
            .compute_next_point(&mut s, &Kernel::default(), p, 0.1, n)
            .unwrap();
        assert!(!r.found_good_point && !r.clipped && !r.boundary_hit);
        // aliased non-crossing: no point, as upstream
        let r = fi
            .compute_next_point(&mut s, &Kernel::default(), p, 0.1, p)
            .unwrap();
        assert!(!r.found_good_point && !r.clipped && !r.boundary_hit);
        // a crossing reaches StepSolve, whose Newton solve (through the
        // SmConstantRadiusFS::LoadInitialValues override, blend.fillet_standard_solver_p2)
        // finds no point on these surfaces
        let c = fi
            .base
            .base
            .alloc_point(pnt([0.1, 0.0], [0.1, 0.0], [1.0, 0.0, 0.0], 0.0));
        let r = fi
            .compute_next_point(&mut s, &Kernel::default(), c, 0.1, n)
            .unwrap();
        assert!(
            !r.found_good_point && !r.clipped && !r.boundary_hit,
            "{r:?}"
        );
    }

    /// A solver whose `StepSolve` clips the step to `clip` (rescaling it, as
    /// upstream's i/o `rdStep`) and optionally fails after setting `rbClipped`.
    struct ClipSolver {
        clip: f64,
        fail: bool,
        /// `Some(l)`: the step is not clipped, keeps its size and lands `l` along the tangent.
        unclipped_landing: Option<f64>,
    }

    impl FilletSolverOps for ClipSolver {
        type FilletGeom = ();

        fn point_on_plane_solve(
            &mut self,
            _k: &Kernel,
            _plane_origin: Point3,
            _plane_normal: Vec3,
            _uv_domain1: &Extent2d,
            _uv_domain2: &Extent2d,
            _uv1: Point2,
            _uv2: Point2,
            _point: &mut TsectPnt,
        ) -> Result<bool> {
            Err(SolidError::sm_err("test"))
        }

        fn compute_point_values(
            &mut self,
            _k: &Kernel,
            uv_values: [Point2; 2],
            _uv_domain1: &Extent2d,
            _uv_domain2: &Extent2d,
            _curve_trace_direction: f64,
            point: &mut TsectPnt,
            _previous: Option<&TsectPnt>,
        ) -> Result<()> {
            point.point_type = IntersectionPointType::Crossing;
            *point.uv_pos_mut(SrfIndex::First) = uv_values[0];
            *point.uv_pos_mut(SrfIndex::Second) = uv_values[1];
            *point.uv_deriv_mut(SrfIndex::First) = Vec2::new(1.0, 0.0);
            *point.uv_deriv_mut(SrfIndex::Second) = Vec2::new(1.0, 0.0);
            *point.crv_pos_mut() = Vec3::new(uv_values[0].x, 0.0, 0.0);
            *point.crv_deriv_mut() = Vec3::new(1.0, 0.0, 0.0);
            Ok(())
        }

        fn step_solve(
            &mut self,
            _k: &Kernel,
            point: &TsectPnt,
            step_size: &mut f64,
            _uv_domain1: &Extent2d,
            _uv_domain2: &Extent2d,
            flags: &mut StepSolve,
            next: &mut TsectPnt,
        ) -> Result<()> {
            *flags = StepSolve::default();
            flags.clipped = self.unclipped_landing.is_none();
            if self.fail {
                return Err(SolidError::sm_err("test"));
            }
            if let Some(landing) = self.unclipped_landing {
                for s in SRFS {
                    *next.uv_pos_mut(s) = point.uv_pos(s) + point.uv_deriv(s) * landing;
                }
                flags.found_answer = true;
                return Ok(());
            }
            *step_size = self.clip;
            for s in SRFS {
                *next.uv_pos_mut(s) = point.uv_pos(s) + point.uv_deriv(s) * self.clip;
            }
            flags.found_answer = true;
            Ok(())
        }

        fn compute_surface_values(
            &mut self,
            _k: &Kernel,
            _uv_values: [Point2; 2],
            _point: &mut TsectPnt,
        ) -> Result<()> {
            Ok(())
        }

        fn compute_uv_vectors(&mut self, _k: &Kernel, _point: &mut TsectPnt) -> Result<()> {
            Ok(())
        }

        fn set_surfaces_to_zero_offset(&mut self) -> Result<()> {
            Ok(())
        }

        fn reload_surface_offsets(&mut self) -> Result<()> {
            Ok(())
        }

        fn offset_radii_can_change(&self) -> Result<bool> {
            Ok(false)
        }

        fn rail_surface_evaluate_1st_derivatives(
            &mut self,
            _k: &Kernel,
            _rail: usize,
            _uv: Point2,
        ) -> Result<(Point3, Vec3, Vec3)> {
            Ok((Vec3::ZERO, Vec3::ZERO, Vec3::ZERO))
        }

        fn set_status(&mut self, _status: FilStatus) -> Result<()> {
            Ok(())
        }

        fn last_fillet_geom(&self) -> Result<()> {
            Ok(())
        }

        fn self_intersection_handler(&self) -> Result<Option<HandlingAlgorithmType>> {
            Ok(None)
        }

        fn smooth_out_intersection(
            &mut self,
            _k: &Kernel,
            _pseudo: &mut FilletBrep,
            _geom: &(),
            _curves_3d: &mut Vec<BSplineCurve>,
            _uv_curves1: &mut Vec<BSplineCurve>,
            _uv_curves2: &mut Vec<BSplineCurve>,
        ) -> Result<()> {
            Ok(())
        }

        fn has_surface_generator(&self) -> Result<bool> {
            Ok(false)
        }

        fn create_fillet_surface(
            &mut self,
            _k: &Kernel,
            _center_line: &mut BSplineCurve,
            _curve1: &mut BSplineCurve,
            _curve2: &mut BSplineCurve,
            _points: &[TsectPnt],
            _uv1: &mut BSplineCurve,
            _uv2: &mut BSplineCurve,
        ) -> Result<(Option<Surface>, Option<LawCornerPieces>)> {
            Ok((None, None))
        }

        fn keep_law_corner_pieces(&mut self, _pieces: LawCornerPieces) -> Result<()> {
            Ok(())
        }

        fn skins_varying_balls(&self) -> Result<bool> {
            Ok(false)
        }

        fn set_fillet_surface(
            &mut self,
            _pseudo: &mut FilletBrep,
            _geom: &(),
            _surface: Option<Surface>,
        ) -> Result<()> {
            Ok(())
        }

        fn set_center_line_curve(
            &mut self,
            _pseudo: &mut FilletBrep,
            _geom: &(),
            _center_line: BSplineCurve,
        ) -> Result<()> {
            Ok(())
        }

        fn set_rail_curve(
            &mut self,
            _pseudo: &mut FilletBrep,
            _geom: &(),
            _rail: usize,
            _curve: BSplineCurve,
        ) -> Result<()> {
            Ok(())
        }

        fn set_rail_mate_uv_curve(
            &mut self,
            _pseudo: &mut FilletBrep,
            _geom: &(),
            _rail: usize,
            _uv_curve: BSplineCurve,
        ) -> Result<()> {
            Ok(())
        }
    }

    #[test]
    fn next_point_uses_the_step_size_step_solve_returns() {
        let k = &Kernel::default();
        let (a, b) = surfaces();
        let d = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let mut fi: FilletIntersector<'_, '_, NoSurfaceHandle, ()> =
            FilletIntersector::new(k, &a, &d, &b, &d, None).unwrap();
        let p = fi
            .base
            .base
            .alloc_point(pnt([0.1, 0.0], [0.1, 0.0], [1.0, 0.0, 0.0], 0.0));
        let n = fi.base.base.alloc_point(TsectPnt::new());
        let mut s = ClipSolver {
            clip: 0.2,
            fail: false,
            unclipped_landing: None,
        };
        let r = fi
            .compute_next_point(&mut s, &Kernel::default(), p, 0.5, n)
            .unwrap();
        assert!(r.found_good_point && r.clipped && !r.boundary_hit);
        // rNextTSP.m_dCurveParameter = rTsectPnt.m_dCurveParameter + (clipped) dStepSize
        assert_eq!(fi.base.base.point(n).unwrap().curve_parameter, 0.2);

        // a failing StepSolve keeps the flags it set
        let mut s = ClipSolver {
            clip: 0.2,
            fail: true,
            unclipped_landing: None,
        };
        let r = fi
            .compute_next_point(&mut s, &Kernel::default(), p, 0.5, n)
            .unwrap();
        assert!(!r.found_good_point && r.clipped);
    }

    #[test]
    fn wr503_next_point_rejects_unclipped_short_step() {
        let k = &Kernel::default();
        let (a, b) = surfaces();
        let d = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let mut fi: FilletIntersector<'_, '_, NoSurfaceHandle, ()> =
            FilletIntersector::new(k, &a, &d, &b, &d, None).unwrap();
        let p = fi
            .base
            .base
            .alloc_point(pnt([0.1, 0.0], [0.1, 0.0], [1.0, 0.0, 0.0], 0.0));
        let n = fi.base.base.alloc_point(TsectPnt::new());

        // an unclipped step of 0.5 that lands a fifth of the step away is another root of the
        // equations, not the next point of this trace
        let mut s = ClipSolver {
            clip: 0.2,
            fail: false,
            unclipped_landing: Some(0.1),
        };
        let r = fi.compute_next_point(&mut s, k, p, 0.5, n).unwrap();
        assert!(!r.found_good_point && !r.clipped && !r.boundary_hit);

        // an unclipped step landing at nine tenths of the step is accepted
        let mut s = ClipSolver {
            clip: 0.2,
            fail: false,
            unclipped_landing: Some(0.45),
        };
        let r = fi.compute_next_point(&mut s, k, p, 0.5, n).unwrap();
        assert!(r.found_good_point && !r.clipped && !r.boundary_hit);
        assert_eq!(fi.base.base.point(n).unwrap().curve_parameter, 0.5);

        // a clipped step is accepted however short it is
        let mut s = ClipSolver {
            clip: 0.05,
            fail: false,
            unclipped_landing: None,
        };
        let r = fi.compute_next_point(&mut s, k, p, 0.5, n).unwrap();
        assert!(r.found_good_point && r.clipped);
        assert_eq!(fi.base.base.point(n).unwrap().curve_parameter, 0.05);
    }

    #[test]
    fn next_point_aliased_non_crossing_is_no_point() {
        let k = &Kernel::default();
        let (a, b) = surfaces();
        let d = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let mut fi: FilletIntersector<'_, '_, NoSurfaceHandle, ()> =
            FilletIntersector::new(k, &a, &d, &b, &d, None).unwrap();
        let mut q = pnt([0.1, 0.0], [0.1, 0.0], [1.0, 0.0, 0.0], 0.0);
        q.point_type = IntersectionPointType::TangentPoint;
        let p = fi.base.base.alloc_point(q);
        let mut s = ClipSolver {
            clip: 0.2,
            fail: false,
            unclipped_landing: None,
        };
        let r = fi
            .compute_next_point(&mut s, &Kernel::default(), p, 0.5, p)
            .unwrap();
        assert!(!r.found_good_point && !r.clipped && !r.boundary_hit);
        // an aliased crossing is still refused
        let c = fi
            .base
            .base
            .alloc_point(pnt([0.1, 0.0], [0.1, 0.0], [1.0, 0.0, 0.0], 0.0));
        assert!(fi
            .compute_next_point(&mut s, &Kernel::default(), c, 0.5, c)
            .is_err());
    }

    #[test]
    fn flush_curve_short_lists() {
        let k = &Kernel::default();
        let (a, b) = surfaces();
        let d = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let mut s = solver(&a, &b);
        let mut fi: FilletIntersector<'_, '_, NoSurfaceHandle, FilletGeomId> =
            FilletIntersector::new(k, &a, &d, &b, &d, None).unwrap();
        let mut out = TsectCurves::default();
        // no points: SM_ERR_NULL_POINTER
        assert!(fi
            .flush_curve(&mut s, &Kernel::default(), &mut FilletBrep::new(), &mut out)
            .is_err());
        // (not upstream, #16686) the same error exit through the noting wrapper notes the
        // geometry unmade, and nothing made
        assert_eq!(fi.take_flush_outcome(), FlushOutcome::default());
        assert!(fi
            .flush_curve_noting(&mut s, &Kernel::default(), &mut FilletBrep::new(), &mut out)
            .is_err());
        assert_eq!(
            fi.take_flush_outcome(),
            FlushOutcome {
                unmade: true,
                made: false
            }
        );
        // one point on the boundary of the first domain
        let p = fi
            .base
            .base
            .alloc_point(pnt([1.0, 0.5], [0.5, 0.5], [1.0, 0.0, 0.0], 0.0));
        fi.base.base.add_point_to_curve(p).unwrap();
        fi.flush_curve(&mut s, &Kernel::default(), &mut FilletBrep::new(), &mut out)
            .unwrap();
        assert!(fi.curr_fillet_touch_boundary());
        assert!(fi.base.base.curve_points().is_empty());
        assert!(out.curve_types.is_empty());
        // two points evaluate the offset rails, then reach the solver's
        // self-intersection handler, which is the missing executive's member
        // (a NULL dereference upstream)
        let p = fi
            .base
            .base
            .alloc_point(pnt([0.1, 0.5], [0.5, 0.5], [1.0, 0.0, 0.0], 0.0));
        let q = fi
            .base
            .base
            .alloc_point(pnt([0.2, 0.5], [0.5, 0.5], [1.0, 0.0, 0.0], 0.1));
        fi.base.base.add_point_to_curve(p).unwrap();
        fi.base.base.add_point_to_curve(q).unwrap();
        let e = fi
            .flush_curve(&mut s, &Kernel::default(), &mut FilletBrep::new(), &mut out)
            .unwrap_err();
        assert!(matches!(e, SolidError::InvalidInput { .. }), "{e:?}");
        assert!(!fi.curr_fillet_touch_boundary());
    }

    #[test]
    fn base_members_delegate_to_the_solver_base() {
        use crate::blend::fillet_solver::p1::FilletExecutiveRef;
        let (a, b) = surfaces();
        let mut s = solver(&a, &b);
        let k = Kernel::default();

        s.set_status(FilStatus::SurfSkinningFailure).unwrap();
        assert_eq!(s.solver.status(), FilStatus::SurfSkinningFailure);
        s.set_status(FilStatus::Processed).unwrap();
        assert_eq!(s.solver.status(), FilStatus::Processed);

        assert!(!s.has_surface_generator().unwrap());
        // the base constructor's geometry lives in the pseudo B-rep
        assert!(matches!(
            s.last_fillet_geom().unwrap_err(),
            SolidError::InvalidInput { .. }
        ));
        let mut pseudo = FilletBrep::new();
        let g = s
            .solver
            .add_constructor_fillet_geom(
                &k,
                &mut pseudo,
                crate::blend::fillet_geom::p1::FilletSolverId(0),
            )
            .unwrap();
        assert_eq!(s.last_fillet_geom().unwrap(), g);
        // its offset surfaces are copies of the solver's (set before the geometry here)
        assert!(pseudo
            .geom(g)
            .unwrap()
            .off_surfs
            .iter()
            .all(Option::is_some));

        // FlushCurve's writes go to the geometry in the pseudo B-rep
        let mut curves = Vec::new();
        flush_crv(
            3,
            &[
                Point3::new(0.0, 0.0, 0.0),
                Point3::new(1.0, 0.0, 0.0),
                Point3::new(2.0, 0.0, 0.0),
                Point3::new(3.0, 0.0, 0.0),
            ],
            &[0.0, 1.0],
            &mut curves,
        )
        .unwrap();
        let line = curves.pop().unwrap();
        s.set_center_line_curve(&mut pseudo, &g, line.clone())
            .unwrap();
        assert!(pseudo.geom(g).unwrap().center_line_curve().is_some());
        s.set_fillet_surface(&mut pseudo, &g, None).unwrap();
        assert!(pseudo
            .geom(g)
            .unwrap()
            .fillet_surface(None)
            .unwrap()
            .is_none());
        // a geometry without rails: upstream dereferences NULL
        assert!(matches!(
            s.set_rail_curve(&mut pseudo, &g, 0, line.clone())
                .unwrap_err(),
            SolidError::InvalidInput { .. }
        ));
        assert!(matches!(
            s.set_rail_mate_uv_curve(&mut pseudo, &g, 1, line)
                .unwrap_err(),
            SolidError::InvalidInput { .. }
        ));

        // the handler is the executive's member
        assert!(matches!(
            s.self_intersection_handler().unwrap_err(),
            SolidError::InvalidInput { .. }
        ));
        s.solver.set_fillet_executive(Some(FilletExecutiveRef));
        assert_eq!(s.self_intersection_handler().unwrap(), None);
        s.solver.executive_self_intersection_handler =
            Some(crate::blend::fillet_solver::p1::MakeSurfaceBlendSih::new(1.0).algorithm_type());
        assert_eq!(
            s.self_intersection_handler().unwrap(),
            Some(HandlingAlgorithmType::Blending)
        );

        // ComputeSurfaceValues runs the SmConstantRadiusFS::SetupOffsetValues override
        // (blend.fillet_standard_solver_p1): radius times orientation on both rails
        s.solver.surfaces[1]
            .as_mut()
            .unwrap()
            .surface
            .set_offset_distance(0.0);
        let mut p = TsectPnt::new();
        s.compute_surface_values(&k, [Point2::new(0.5, 0.5); 2], &mut p)
            .expect("ported constant-radius surface values");
        assert_eq!(s.surface(0).unwrap().offset_distance(), 1.0);
        assert_eq!(s.surface(1).unwrap().offset_distance(), -2.0);
        assert_eq!(p.srf_pos(SrfIndex::First), Vec3::new(0.5, 0.5, 1.0));
        assert_eq!(p.srf_pos(SrfIndex::Second), Vec3::new(0.5, -2.0, 0.5));
        assert_eq!(p.srf_norm(SrfIndex::First), Vec3::new(0.0, 0.0, 1.0));
        assert_eq!(p.srf_norm(SrfIndex::Second), Vec3::new(0.0, 1.0, 0.0));
        assert_eq!(p.crv_pos(), p.srf_pos(SrfIndex::First));
        assert_eq!(
            crate::blend::fillet_solver::p1::FilletSolverOps::solver_type(&s).unwrap(),
            crate::blend::fillet_solver::p1::FilletSolverType::ConstRadiusAssisted
        );

        // StepSolve is the base's (unit blend.fillet_solver_p3) dispatched on this
        // solver: a clipped step finds no boundary point here and goes on to the Newton
        // solve (through the SmConstantRadiusFS::LoadInitialValues override,
        // blend.fillet_standard_solver_p2), which finds no point; the clip it recorded
        // first is kept
        let d = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let cur = pnt([0.9, 0.5], [0.9, 0.5], [1.0, 0.0, 0.0], 0.0);
        let mut step = 0.5;
        let mut flags = StepSolve::default();
        let mut next = TsectPnt::new();
        s.step_solve(&k, &cur, &mut step, &d, &d, &mut flags, &mut next)
            .unwrap();
        assert!(
            flags.clipped && !flags.found_answer && !flags.boundary_hit,
            "{flags:?}"
        );
    }

    #[test]
    fn mid_point_and_flush_crv() {
        let a = pnt([0.0, 0.0], [1.0, 1.0], [2.0, 0.0, 0.0], 0.0);
        let mut b = pnt([1.0, 2.0], [3.0, 1.0], [0.0, 4.0, 0.0], 1.0);
        b.deviation = 0.25;
        let mut m = TsectPnt::new();
        find_guess_mid_tsect_pnt(&a, &b, 0.25, &mut m);
        assert_eq!(m.curve_parameter, 0.25);
        assert_eq!(m.deviation, 0.25);
        assert!((m.crv_deriv().length() - 2.5).abs() < 1e-12);
        let mut z = TsectPnt::new();
        let a0 = pnt([0.0, 0.0], [1.0, 1.0], [0.0, 0.0, 0.0], 0.0);
        find_guess_mid_tsect_pnt(&a0, &a0, 0.5, &mut z);
        assert_eq!(z.crv_deriv(), Vec3::new(0.0, 0.0, 0.0));

        let mut out = Vec::new();
        flush_crv(3, &[], &[], &mut out).unwrap();
        assert!(out.is_empty());
        let poly: Vec<Point3> = (0..7).map(|i| Vec3::new(f64::from(i), 0.0, 0.0)).collect();
        flush_crv(3, &poly, &[0.0, 1.0, 2.0], &mut out).unwrap();
        assert_eq!(out.len(), 1);
        assert!(flush_crv(3, &poly, &[0.0, 1.0], &mut out).is_err());
    }

    /// A solver for the skin check (#15256): balls centred on the x axis at `x = t`, radius
    /// `r0 + rate t`, with rails at `(t, 0, r)` and `(t, r, 0)`; both surfaces' parameters
    /// are `(t, v)`. Its plane solve fails with an error `err_first` times, finds no
    /// section `fail_first` times (counting those), then
    /// the one on the plane, and records each solve's start; `skin` is the round's surface
    /// it builds.
    struct SkinMock {
        r0: f64,
        rate: f64,
        fail_first: usize,
        err_first: usize,
        calls: usize,
        starts: Vec<[Point2; 2]>,
        skin: Option<Surface>,
        /// The skin over the stations' range, in place of `skin`.
        skin_over: Option<Box<dyn Fn(Extent1d) -> Surface>>,
        drop_curves: bool,
        run_on: Option<[Surface; 2]>,
        skin_limit: Option<Extent1d>,
        skin_failure: Option<SolidError>,
        built_ranges: Vec<Extent1d>,
        status: FilStatus,
    }

    impl SkinMock {
        fn new(r0: f64, rate: f64, skin: Option<Surface>) -> Self {
            Self {
                r0,
                rate,
                fail_first: 0,
                err_first: 0,
                calls: 0,
                starts: Vec::new(),
                skin,
                skin_over: None,
                drop_curves: false,
                run_on: None,
                skin_limit: None,
                skin_failure: None,
                built_ranges: Vec::new(),
                status: FilStatus::Unprocessed,
            }
        }
    }

    impl FilletSolverOps for SkinMock {
        type FilletGeom = ();

        fn point_on_plane_solve(
            &mut self,
            _k: &Kernel,
            plane_origin: Point3,
            _plane_normal: Vec3,
            _uv_domain1: &Extent2d,
            _uv_domain2: &Extent2d,
            uv1: Point2,
            uv2: Point2,
            point: &mut TsectPnt,
        ) -> Result<bool> {
            self.calls += 1;
            self.starts.push([uv1, uv2]);
            if self.calls <= self.err_first {
                return Err(SolidError::sm_err("test"));
            }
            if self.calls <= self.fail_first {
                return Ok(false);
            }
            *point.uv_pos_mut(SrfIndex::First) = Point2::new(plane_origin.x, 0.5);
            *point.uv_pos_mut(SrfIndex::Second) = Point2::new(plane_origin.x, 0.5);
            Ok(true)
        }

        fn compute_point_values(
            &mut self,
            _k: &Kernel,
            uv_values: [Point2; 2],
            _uv_domain1: &Extent2d,
            _uv_domain2: &Extent2d,
            _curve_trace_direction: f64,
            point: &mut TsectPnt,
            _previous: Option<&TsectPnt>,
        ) -> Result<()> {
            point.point_type = IntersectionPointType::Crossing;
            *point.uv_pos_mut(SrfIndex::First) = uv_values[0];
            *point.uv_pos_mut(SrfIndex::Second) = uv_values[1];
            *point.uv_deriv_mut(SrfIndex::First) = Vec2::new(1.0, 0.0);
            *point.uv_deriv_mut(SrfIndex::Second) = Vec2::new(1.0, 0.0);
            *point.crv_pos_mut() = Vec3::new(uv_values[0].x, 0.0, 0.0);
            *point.crv_deriv_mut() = Vec3::new(1.0, 0.0, 0.0);
            Ok(())
        }

        fn step_solve(
            &mut self,
            _k: &Kernel,
            _point: &TsectPnt,
            _step_size: &mut f64,
            _uv_domain1: &Extent2d,
            _uv_domain2: &Extent2d,
            _flags: &mut StepSolve,
            _next: &mut TsectPnt,
        ) -> Result<()> {
            Err(SolidError::sm_err("test"))
        }

        fn compute_surface_values(
            &mut self,
            _k: &Kernel,
            _uv_values: [Point2; 2],
            _point: &mut TsectPnt,
        ) -> Result<()> {
            Ok(())
        }

        fn compute_uv_vectors(&mut self, _k: &Kernel, _point: &mut TsectPnt) -> Result<()> {
            Ok(())
        }

        fn set_surfaces_to_zero_offset(&mut self) -> Result<()> {
            Ok(())
        }

        fn reload_surface_offsets(&mut self) -> Result<()> {
            Ok(())
        }

        fn offset_radii_can_change(&self) -> Result<bool> {
            Ok(true)
        }

        fn has_variable_radius_law(&self) -> bool {
            self.run_on.is_some()
        }

        fn edge_law_radius_at(&mut self, point: &TsectPnt) -> Result<Option<f64>> {
            Ok(self
                .run_on
                .as_ref()
                .map(|_| self.r0 + self.rate * point.curve_parameter))
        }

        fn rail_base_surface(&self, rail: usize) -> Option<&Surface> {
            self.run_on.as_ref().and_then(|bases| bases.get(rail))
        }

        fn rail_surface_evaluate_1st_derivatives(
            &mut self,
            _k: &Kernel,
            rail: usize,
            uv: Point2,
        ) -> Result<(Point3, Vec3, Vec3)> {
            let t = uv.x;
            let r = self.r0 + self.rate * t;
            Ok(if rail == 0 {
                (
                    Vec3::new(t, 0.0, r),
                    Vec3::new(1.0, 0.0, self.rate),
                    Vec3::ZERO,
                )
            } else {
                (
                    Vec3::new(t, r, 0.0),
                    Vec3::new(1.0, self.rate, 0.0),
                    Vec3::ZERO,
                )
            })
        }

        fn set_status(&mut self, status: FilStatus) -> Result<()> {
            self.status = status;
            Ok(())
        }

        fn last_fillet_geom(&self) -> Result<()> {
            Ok(())
        }

        fn self_intersection_handler(&self) -> Result<Option<HandlingAlgorithmType>> {
            Ok(self.drop_curves.then_some(HandlingAlgorithmType::Smoothing))
        }

        fn smooth_out_intersection(
            &mut self,
            _k: &Kernel,
            _pseudo: &mut FilletBrep,
            _geom: &(),
            curves_3d: &mut Vec<BSplineCurve>,
            _uv_curves1: &mut Vec<BSplineCurve>,
            _uv_curves2: &mut Vec<BSplineCurve>,
        ) -> Result<()> {
            // a caller's smoothing that breaks the contract: it keeps only the centre line
            if self.drop_curves {
                curves_3d.truncate(1);
            }
            Ok(())
        }

        fn has_surface_generator(&self) -> Result<bool> {
            Ok(true)
        }

        fn create_fillet_surface(
            &mut self,
            _k: &Kernel,
            _center_line: &mut BSplineCurve,
            curve1: &mut BSplineCurve,
            _curve2: &mut BSplineCurve,
            _points: &[TsectPnt],
            _uv1: &mut BSplineCurve,
            _uv2: &mut BSplineCurve,
        ) -> Result<(Option<Surface>, Option<LawCornerPieces>)> {
            let range = curve1.natural_interval();
            self.built_ranges.push(range);
            if self
                .skin_limit
                .is_some_and(|limit| range.min() < limit.min() || range.max() > limit.max())
            {
                return Err(self
                    .skin_failure
                    .clone()
                    .unwrap_or_else(|| SolidError::sm_err("test")));
            }
            let made = self.skin_over.as_ref().map(|over| over(range));
            Ok((made.or_else(|| self.skin.clone()), None))
        }

        fn keep_law_corner_pieces(&mut self, _pieces: LawCornerPieces) -> Result<()> {
            Ok(())
        }

        fn skins_varying_balls(&self) -> Result<bool> {
            Ok(true)
        }

        fn set_fillet_surface(
            &mut self,
            _pseudo: &mut FilletBrep,
            _geom: &(),
            _surface: Option<Surface>,
        ) -> Result<()> {
            Ok(())
        }

        fn set_center_line_curve(
            &mut self,
            _pseudo: &mut FilletBrep,
            _geom: &(),
            _center_line: BSplineCurve,
        ) -> Result<()> {
            Ok(())
        }

        fn set_rail_curve(
            &mut self,
            _pseudo: &mut FilletBrep,
            _geom: &(),
            _rail: usize,
            _curve: BSplineCurve,
        ) -> Result<()> {
            Ok(())
        }

        fn set_rail_mate_uv_curve(
            &mut self,
            _pseudo: &mut FilletBrep,
            _geom: &(),
            _rail: usize,
            _uv_curve: BSplineCurve,
        ) -> Result<()> {
            Ok(())
        }
    }

    /// The flat chord between the rails of radius `r0` balls on the x axis, from `x = x0` to
    /// `x0 + 1` over the parameter `u` in [0, 1]: `r0 (1 - 1/sqrt 2)` off the balls in its
    /// middle.
    fn chord_skin(r0: f64, x0: f64) -> Surface {
        bilinear([
            [x0, 0.0, r0],
            [x0 + 1.0, 0.0, r0],
            [x0, r0, 0.0],
            [x0 + 1.0, r0, 0.0],
        ])
    }

    /// Stations at the parameters `ts` on the mock's balls.
    fn skin_stations(ts: &[f64]) -> Vec<TsectPnt> {
        ts.iter()
            .map(|&t| pnt([t, 0.5], [t, 0.5], [1.0, 0.0, 0.0], t))
            .collect()
    }

    fn skin_check(mock: &mut SkinMock, ts: &[f64], skin: &Surface) -> Result<SkinCheck> {
        let k = &Kernel::default();
        let (a, b) = surfaces();
        let d = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let fi: FilletIntersector<'_, '_, NoSurfaceHandle, ()> =
            FilletIntersector::new(k, &a, &d, &b, &d, None).unwrap();
        skin_splits_fresh(&fi, mock, k, &skin_stations(ts), &[skin])
    }

    /// `FlushCurve` over three stations on the mock's balls, whose skin is the mock's.
    fn flush_with(mock: SkinMock) -> Result<()> {
        flush_over(mock, &[0.0, 0.5, 1.0])
    }

    /// `FlushCurve` over stations at `ts` on the mock's balls, whose skin is the mock's.
    fn flush_over(mut mock: SkinMock, ts: &[f64]) -> Result<()> {
        flush_over_with(&mut mock, ts)
    }

    /// [`flush_over`] with the caller's mock, whose record it keeps.
    fn flush_over_with(mock: &mut SkinMock, ts: &[f64]) -> Result<()> {
        let k = &Kernel::default();
        let (a, b) = surfaces();
        let d = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let mut fi: FilletIntersector<'_, '_, NoSurfaceHandle, ()> =
            FilletIntersector::new(k, &a, &d, &b, &d, None).unwrap();
        for p in skin_stations(ts) {
            let id = fi.base.base.alloc_point(p);
            fi.base.base.add_point_to_curve(id).unwrap();
        }
        let mut out = TsectCurves::default();
        fi.flush_curve(mock, k, &mut FilletBrep::new(), &mut out)
    }

    /// The supports' contacts at `(s, 1/2)` are `(s, 1/2, 0)` and `(s, 0, 1/2)`.
    /// Their half-distance is `sqrt(2)/4`, so the original domains retain s=0..1
    /// and the bracketing stations -0.4 and 1.4. A generator refusing farther run-on
    /// must reach that same cut even before it can supply a skin to measure. Without
    /// the fix the first refusal escapes. A rigid turn and support exchange preserve
    /// the distances; an already successful construction keeps its original range.
    #[test]
    fn a_skin_refused_before_measurement_uses_the_same_geometric_run_on_cut() {
        let ts = [-2.0, -1.0, -0.4, -0.2, 0.0, 0.5, 1.0, 1.2, 1.4, 2.0, 3.0];
        for (turned, swapped) in [(false, false), (true, false), (true, true)] {
            let turn = |[x, y, z]: [f64; 3]| {
                if turned {
                    [z, x, y]
                } else {
                    [x, y, z]
                }
            };
            let a = bilinear(
                [
                    [0.0, 0.0, 0.0],
                    [1.0, 0.0, 0.0],
                    [0.0, 1.0, 0.0],
                    [1.0, 1.0, 0.0],
                ]
                .map(turn),
            );
            let b = bilinear(
                [
                    [0.0, 0.0, 0.0],
                    [1.0, 0.0, 0.0],
                    [0.0, 0.0, 1.0],
                    [1.0, 0.0, 1.0],
                ]
                .map(turn),
            );
            let bases = if swapped { [b, a] } else { [a, b] };
            let mut mock = SkinMock::new(1.0, 0.1, None);
            mock.run_on = Some(bases.clone());
            mock.skin_limit = Some(Extent1d::from_min_max(-0.5, 1.5));
            flush_over_with(&mut mock, &ts).unwrap();
            assert_eq!(mock.built_ranges.len(), 2);
            assert_eq!(mock.built_ranges[0], Extent1d::from_min_max(-2.0, 3.0));
            assert_eq!(mock.built_ranges[1], Extent1d::from_min_max(-0.4, 1.4));
            assert_eq!(mock.status, FilStatus::Unprocessed);

            // A successful skin keeps its original continuation, with no second build.
            let mut neighbor = SkinMock::new(1.0, 0.1, None);
            neighbor.run_on = Some(bases.clone());
            flush_over_with(&mut neighbor, &ts).unwrap();
            assert_eq!(
                neighbor.built_ranges,
                vec![Extent1d::from_min_max(-2.0, 3.0)]
            );

            // A second refusal cannot cut again, and still sets the skinning status.
            let mut refused = SkinMock::new(1.0, 0.1, None);
            refused.run_on = Some(bases.clone());
            refused.skin_limit = Some(Extent1d::from_min_max(0.0, 1.0));
            let error = flush_over_with(&mut refused, &ts).unwrap_err();
            assert!(matches!(
                error.blend_failure(),
                Some(BlendFailure::Trace(TraceFailure::SkinningFailed))
            ));
            assert_eq!(refused.built_ranges.len(), 2);
            assert_eq!(refused.status, FilStatus::SurfSkinningFailure);

            // Cancellation is never a skin refusal eligible for a cut.
            let mut cancelled = SkinMock::new(1.0, 0.1, None);
            cancelled.run_on = Some(bases);
            cancelled.skin_limit = Some(Extent1d::from_min_max(0.0, 1.0));
            cancelled.skin_failure = Some(SolidError::Cancelled { operation: "test" });
            assert!(matches!(
                flush_over_with(&mut cancelled, &ts),
                Err(SolidError::Cancelled { .. })
            ));
            assert_eq!(cancelled.built_ranges.len(), 1);
        }
    }

    /// The quarter tube of radius 1 about the x axis over `range` (`x = u`), on the mock's balls
    /// but over `dent`, where its radius goes up to 1.075 and back: `1 + 0.3 q (1 - q)` at the
    /// share `q` of the dent, of cubic control radii 1, 1.1, 1.1, 1.
    fn dented_tube(range: Extent1d, dent: [f64; 2]) -> Surface {
        use crate::nurbs::b_spline_curve::KnotType;
        use crate::nurbs::b_spline_surface::{BSplineSurfaceForm, CanonicalSurfaceData};
        let mut ends = vec![range.min()];
        ends.extend(
            dent.into_iter()
                .filter(|&t| range.min() < t && t < range.max()),
        );
        ends.push(range.max());
        let (mut points, mut weights) = (Vec::new(), Vec::new());
        for (i, (&from, &to)) in ends.iter().zip(ends.iter().skip(1)).enumerate() {
            let dented = dent[0] <= from && to <= dent[1];
            let middle = if dented { 1.1 } else { 1.0 };
            let radii = [1.0, middle, middle, 1.0];
            let shares = [0.0, 1.0 / 3.0, 2.0 / 3.0, 1.0];
            // (a piece's first row is the last of the one before)
            for (share, r) in shares.into_iter().zip(radii).skip(usize::from(i > 0)) {
                let x = from + share * (to - from);
                for (p, w) in [
                    (Point3::new(x, 0.0, r), 1.0),
                    (Point3::new(x, r, r), core::f64::consts::FRAC_1_SQRT_2),
                    (Point3::new(x, r, 0.0), 1.0),
                ] {
                    points.push(p);
                    weights.push(w);
                }
            }
        }
        let mut multiplicities = vec![3; ends.len()];
        multiplicities[0] = 4;
        multiplicities[ends.len() - 1] = 4;
        Surface::from(
            BSplineSurface::create_canonical(&CanonicalSurfaceData {
                u_degree: 3,
                v_degree: 2,
                control_points: &points,
                form: BSplineSurfaceForm::Unspecified,
                u_multiplicities: &multiplicities,
                v_multiplicities: &[3, 3],
                u_knots: &ends,
                v_knots: &[0.0, 1.0],
                knot_type: KnotType::Unspecified,
                weights: Some(&weights),
                uv_domain: None,
            })
            .unwrap(),
        )
    }

    /// The stations and supports of the test above: the cut keeps -0.4 to 1.4 of -2 to 3. The
    /// skin is off its balls over a part of the trace however many stations it takes. Where that
    /// is 2 to 3, in the run-on, the skin without it is built and holds. Where it is 0 to 1,
    /// inside what is kept, the shorter skin would be off there too: the first refusal stands,
    /// and no skin over the shorter range is built (#32976).
    #[test]
    fn a_skin_measured_off_inside_what_the_cut_keeps_is_not_built_again() {
        let ts = [-2.0, -1.0, -0.4, -0.2, 0.0, 0.5, 1.0, 1.2, 1.4, 2.0, 3.0];
        let (whole, kept) = (
            Extent1d::from_min_max(-2.0, 3.0),
            Extent1d::from_min_max(-0.4, 1.4),
        );
        let bases = [
            bilinear([
                [0.0, 0.0, 0.0],
                [1.0, 0.0, 0.0],
                [0.0, 1.0, 0.0],
                [1.0, 1.0, 0.0],
            ]),
            bilinear([
                [0.0, 0.0, 0.0],
                [1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0],
                [1.0, 0.0, 1.0],
            ]),
        ];
        let flushed = |dent: [f64; 2]| {
            let mut mock = SkinMock::new(1.0, 0.0, None);
            mock.run_on = Some(bases.clone());
            mock.skin_over = Some(Box::new(move |range| dented_tube(range, dent)));
            let made = flush_over_with(&mut mock, &ts);
            (made, mock.built_ranges)
        };
        // in the run-on: the whole trace's rounds, then one skin of the shorter one
        let (made, built) = flushed([2.0, 3.0]);
        made.unwrap();
        let (last, before) = built.split_last().unwrap();
        assert_eq!(*last, kept);
        assert!(!before.is_empty() && before.iter().all(|range| *range == whole));
        // inside: the whole trace's rounds alone
        let (made, built) = flushed([0.0, 1.0]);
        let error = made.unwrap_err();
        assert!(
            matches!(
                error.blend_failure(),
                Some(BlendFailure::SkinPastStationCap { .. })
            ),
            "{error:?}"
        );
        assert!(built.iter().all(|range| *range == whole), "{built:?}");
    }

    /// The rule of the test above by itself, on the same supports: which refused spans leave a
    /// shorter construction. The cut keeps -0.4 to 1.4 of a trace that runs past both ends, and
    /// nothing is cut at an end where the trace has no run-on to spare. One span inside is enough
    /// to rule it out, also one at an end that is not cut; a span over the cut or past it is not.
    #[test]
    fn a_refused_span_rules_the_shorter_run_on_out_only_inside_what_it_keeps() {
        // the trace's stations, the spans that failed, and where it is cut
        type Case<'a> = (&'a [f64], &'a [[f64; 2]], Option<[f64; 2]>);
        let k = &Kernel::default();
        let (a, b) = surfaces();
        let d = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let fi: FilletIntersector<'_, '_, NoSurfaceHandle, ()> =
            FilletIntersector::new(k, &a, &d, &b, &d, None).unwrap();
        let bases = [
            bilinear([
                [0.0, 0.0, 0.0],
                [1.0, 0.0, 0.0],
                [0.0, 1.0, 0.0],
                [1.0, 1.0, 0.0],
            ]),
            bilinear([
                [0.0, 0.0, 0.0],
                [1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0],
                [1.0, 0.0, 1.0],
            ]),
        ];
        let both = [-2.0, -1.0, -0.4, -0.2, 0.0, 0.5, 1.0, 1.2, 1.4, 2.0, 3.0];
        let (at_end, at_start) = (&both[4..], &both[..7]);
        let cases: [Case<'_>; 9] = [
            // no span named (a construction), past the cut, and over it on the kept side
            (&both, &[], Some([-0.4, 1.4])),
            (&both, &[[-2.0, -1.0], [2.0, 3.0]], Some([-0.4, 1.4])),
            (&both, &[[-0.4, -0.2], [1.2, 1.4]], Some([-0.4, 1.4])),
            // inside, alone and beside one in the run-on
            (&both, &[[0.0, 0.5]], None),
            (&both, &[[2.0, 3.0], [0.5, 1.0]], None),
            // the trace starts at 0, or ends at 1: not cut there
            (at_end, &[[0.0, 0.5]], None),
            (at_end, &[[1.2, 1.4]], Some([0.0, 1.4])),
            (at_start, &[[0.5, 1.0]], None),
            (at_start, &[[-0.4, -0.2]], Some([-0.4, 1.0])),
        ];
        for (ts, failed, want) in cases {
            let mut mock = SkinMock::new(1.0, 0.0, None);
            mock.run_on = Some(bases.clone());
            let mut original = Some(skin_stations(ts));
            let made = fi
                .cut_unused_run_on(&mut mock, k, &mut original, failed)
                .unwrap();
            let kept = made.map(|(_, knots)| [knots[0], knots[knots.len() - 1]]);
            assert_eq!(kept, want, "{ts:?}, refused at {failed:?}");
            assert!(original.is_none(), "the one cut is used up");
        }
    }

    /// A caller's solver whose smoothing hands back fewer curves than it took is the
    /// caller's input, not a kernel defect.
    #[test]
    fn smoothing_that_drops_curves_is_the_callers_input() {
        let mut mock = SkinMock::new(1.0, 0.0, Some(chord_skin(1.0, 0.0)));
        mock.drop_curves = true;
        let e = flush_with(mock).unwrap_err();
        assert_eq!(
            e,
            SolidError::blend_trace(OP_FLUSH, TraceFailure::SmoothedCurveMissing)
        );
        assert_eq!(e.kind(), crate::error::ErrorKind::InvalidInput);
        assert!(!e.is_defect());
        assert_eq!(e.sm_status(), Some(crate::error::SM_ERR_NULL_POINTER));
    }

    #[test]
    fn the_skin_check_measures_the_worst_distance_and_splits_where_it_is_past() {
        let skin = chord_skin(1.0, 0.0);
        let mut mock = SkinMock::new(1.0, 0.0, None);
        let SkinCheck {
            splits,
            worst,
            not_finite_at,
            unmeasured,
        } = skin_check(&mut mock, &[0.0, 1.0], &skin).unwrap();
        assert_eq!((splits.len(), not_finite_at), (1, None));
        assert!(unmeasured.is_empty(), "{unmeasured:?}");
        let (j, at, _) = &splits[0];
        assert_eq!(*j, 0);
        assert!((at - 0.5).abs() < 1e-9, "{at}");
        assert!(
            (worst - (1.0 - core::f64::consts::FRAC_1_SQRT_2)).abs() < 1e-9,
            "{worst}"
        );
    }

    /// Before, a section that did not project into its span refused the round ("a span's
    /// middle section is not on its skin"); now the span takes that section at its middle
    /// knot, unmeasured, as the span equalisation places a station.
    #[test]
    fn a_section_off_its_skin_splits_the_span_at_its_knot() {
        let skin = chord_skin(1.0, 5.0);
        let mut mock = SkinMock::new(1.0, 0.0, None);
        let SkinCheck {
            splits,
            worst,
            unmeasured,
            ..
        } = skin_check(&mut mock, &[0.0, 1.0], &skin).unwrap();
        assert_eq!(unmeasured, [0]);
        assert_eq!(splits.len(), 1);
        let (j, at, mid) = &splits[0];
        assert_eq!((*j, *at), (0, 0.5));
        assert_eq!(mid.curve_parameter, 0.5);
        assert!(worst.is_infinite());
    }

    #[test]
    fn balls_whose_radius_outruns_their_centres_are_refused_as_nesting() {
        let skin = chord_skin(1.0, 0.0);
        let mut mock = SkinMock::new(1.0, 2.0, None);
        let e = skin_check(&mut mock, &[0.0, 1.0], &skin).unwrap_err();
        assert_eq!(
            e.blend_failure(),
            Some(&BlendFailure::BallsNest {
                s: 0.5,
                rate: 2.0,
                speed: 1.0
            }),
            "{e:?}"
        );
        assert_eq!(e.kind(), crate::error::ErrorKind::BallsFold);
        assert!(e.is_refusal());
    }

    /// A value that is not finite proves nothing about the skin: the span is split at its
    /// knot (as before, when a NaN distance split the span), and the round is refused as a
    /// defect only if it stays not finite to the cap.
    #[test]
    fn a_skin_measure_that_is_not_finite_splits_and_is_a_defect_at_the_cap() {
        let skin = chord_skin(1.0, 0.0);
        let mut mock = SkinMock::new(f64::NAN, 0.0, None);
        let SkinCheck {
            splits,
            not_finite_at,
            ..
        } = skin_check(&mut mock, &[0.0, 1.0], &skin).unwrap();
        assert_eq!(not_finite_at, Some(0.5));
        assert_eq!((splits.len(), splits[0].1), (1, 0.5));
        let e = flush_with(SkinMock::new(f64::NAN, 0.0, Some(skin))).unwrap_err();
        assert!(
            matches!(
                e.blend_failure(),
                Some(BlendFailure::SkinMeasureNotFinite { .. })
            ),
            "{e:?}"
        );
        assert!(e.is_defect());
    }

    #[test]
    fn a_skin_that_does_not_run_over_its_stations_is_a_port_invariant() {
        let skin = chord_skin(1.0, 0.0);
        let mut mock = SkinMock::new(1.0, 0.0, None);
        let e = skin_check(&mut mock, &[0.0, 2.0], &skin).unwrap_err();
        assert!(
            matches!(
                e,
                SolidError::PortInvariant {
                    reason: "the skin does not run over its stations' parameters",
                    ..
                }
            ),
            "{e:?}"
        );
    }

    #[test]
    fn a_middle_section_is_solved_once_from_the_interpolated_guess_then_refused_as_not_converging()
    {
        let skin = chord_skin(1.0, 0.0);
        // the stations' feet are at (0, 1/2) and (1, 1/2) on both faces: the one solve
        // starts from their midpoint, never from a station
        let guess = [Point2::new(0.5, 0.5), Point2::new(0.5, 0.5)];
        // found from the guess: the check goes on
        let mut mock = SkinMock::new(1.0, 0.0, None);
        let c = skin_check(&mut mock, &[0.0, 1.0], &skin).unwrap();
        assert_eq!((mock.calls, c.splits.len()), (1, 1));
        assert_eq!(mock.starts, vec![guess]);
        // not found from the guess (a later start would find it): refused, not retried
        let mut mock = SkinMock::new(1.0, 0.0, None);
        mock.fail_first = 1;
        let e = skin_check(&mut mock, &[0.0, 1.0], &skin).unwrap_err();
        assert_eq!(mock.starts, vec![guess]);
        match e.blend_failure() {
            Some(&BlendFailure::StationDidNotConverge {
                s,
                residual,
                step,
                iterations,
                ..
            }) => {
                // (the plane solve reports only whether it found the section)
                assert_eq!((s, residual, step, iterations), (0.5, None, None, None));
            }
            other => panic!("{other:?}"),
        }
        assert!(e.is_defect());
        assert!(e.cause().is_none(), "{e:?}");
        // a solve that fails with an error: refused, not retried, with that error as cause
        let mut mock = SkinMock::new(1.0, 0.0, None);
        mock.err_first = 1;
        let e = skin_check(&mut mock, &[0.0, 1.0], &skin).unwrap_err();
        assert_eq!(mock.starts, vec![guess]);
        assert!(
            matches!(
                e.blend_failure(),
                Some(&BlendFailure::StationDidNotConverge { s, .. }) if s == 0.5
            ),
            "{e:?}"
        );
        assert!(e.is_defect());
        assert!(e.cause().is_some(), "{e:?}");
    }

    /// The station cap is checked after the span equalisation, not only before it: one
    /// split at the small end of stations graded by 2.5 (within the equaliser's 2.8) passes
    /// the check before (7 stations and 1 split, against a cap of 8), and the equalisation
    /// then cascades along the grading to 13 stations. Past the cap they are refused, so no
    /// skin is built on them; at a cap of 13 they are kept.
    #[test]
    fn stations_the_span_equalisation_takes_past_the_cap_are_refused() {
        let mut ts = vec![0.0];
        let mut span = 1.0;
        for _ in 0..6 {
            ts.push(ts.last().unwrap() + span);
            span *= 2.5;
        }
        let end = *ts.last().unwrap();
        let ts: Vec<f64> = ts.iter().map(|t| t / end).collect();
        let k = &Kernel::default();
        let (a, b) = surfaces();
        let d = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let fi: FilletIntersector<'_, '_, NoSurfaceHandle, ()> =
            FilletIntersector::new(k, &a, &d, &b, &d, None).unwrap();
        let add = |cap: usize| {
            let mut mock = SkinMock::new(1.0, 0.0, None);
            let mid = 0.5 * ts[1];
            let split = (0, mid, skin_stations(&[mid]).remove(0));
            fi.add_skin_stations(
                &mut mock,
                k,
                skin_stations(&ts),
                ts.clone(),
                vec![split],
                cap,
            )
            .unwrap()
        };
        // (the stations are already equalised: the cascade is the split's)
        assert_eq!(ts.len() + 1, 8);
        assert!(add(8).is_none());
        assert!(add(12).is_none());
        let (pnts, knots) = add(13).unwrap();
        assert_eq!((pnts.len(), knots.len()), (13, 13));
    }

    /// A skin that stays off its balls whatever the stations (the mock builds the same flat
    /// chord every round) reaches the cap and is refused with the numbers. Its worst
    /// distance is the same every round, but finite: the check goes on to the cap, as a
    /// variable round whose worst distance stalls for a round and then drops is kept
    /// (#27335).
    #[test]
    fn a_skin_still_off_its_balls_at_the_cap_is_refused_with_its_numbers() {
        let e = flush_with(SkinMock::new(1.0, 0.0, Some(chord_skin(1.0, 0.0)))).unwrap_err();
        let tol = {
            let k = &Kernel::default();
            let (a, b) = surfaces();
            let d = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
            let fi: FilletIntersector<'_, '_, NoSurfaceHandle, ()> =
                FilletIntersector::new(k, &a, &d, &b, &d, None).unwrap();
            fi.base.base.this_approx_tol_3d
        };
        match e.blend_failure() {
            Some(&BlendFailure::SkinPastStationCap {
                asked,
                reached,
                stations,
                rounds,
            }) => {
                assert_eq!(asked, tol);
                assert!(
                    (reached - (1.0 - core::f64::consts::FRAC_1_SQRT_2)).abs() < 1e-9,
                    "{reached}"
                );
                assert_eq!(rounds, SKIN_ROUNDS, "{e}");
                assert!(stations > 3, "{e}");
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(e.kind(), crate::error::ErrorKind::NotWithinTolerance);
    }

    /// A skin whose spans' sections stay off it (the mock's chord runs 5 past the balls, as
    /// in `a_section_off_its_skin_splits_the_span_at_its_knot`) measures no span in round 0
    /// nor in round 1: its worst distance is infinite twice, so it is refused after round 1
    /// with the numbers, not after `SKIN_ROUNDS` rounds of stations (#27335).
    #[test]
    fn a_skin_whose_sections_stay_off_it_is_refused_after_round_1() {
        let e = flush_with(SkinMock::new(1.0, 0.0, Some(chord_skin(1.0, 5.0)))).unwrap_err();
        match e.blend_failure() {
            Some(&BlendFailure::SkinPastStationCap {
                asked,
                reached,
                rounds,
                ..
            }) => {
                assert_eq!(asked, mock_tol());
                assert!(reached.is_infinite(), "{reached}");
                assert_eq!(rounds, 1, "{e}");
            }
            other => panic!("{other:?}"),
        }
    }

    /// The tolerance of the mock's intersector.
    fn mock_tol() -> f64 {
        let k = &Kernel::default();
        let (a, b) = surfaces();
        let d = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let fi: FilletIntersector<'_, '_, NoSurfaceHandle, ()> =
            FilletIntersector::new(k, &a, &d, &b, &d, None).unwrap();
        fi.base.base.this_approx_tol_3d
    }

    /// A skin on its balls at both stations and at the span's middle, where the samples
    /// measure it, but bulged twenty times the tolerance off them in between (closed form,
    /// `skin_bound::tests::bulged_tube`): the samples alone kept it (no split, the largest
    /// distance measured 0); the proved bound over the whole span splits it, and its bound
    /// covers the bulge's peak.
    #[test]
    fn a_skin_off_its_balls_between_the_samples_is_split_on_its_bound() {
        let tol = mock_tol();
        let peak = 20.0 * tol;
        let bump = peak * 12.0 * 3.0_f64.sqrt();
        let skin = skin_bound::tests::bulged_tube(1.0, bump);
        let mut mock = SkinMock::new(1.0, 0.0, None);
        let SkinCheck {
            splits,
            worst,
            not_finite_at,
            unmeasured,
        } = skin_check(&mut mock, &[0.0, 1.0], &skin).unwrap();
        assert_eq!((splits.len(), not_finite_at), (1, None), "{worst}");
        assert!(unmeasured.is_empty(), "{unmeasured:?}");
        let (j, at, _) = &splits[0];
        assert_eq!(*j, 0);
        assert!((at - 0.5).abs() < 1e-9, "{at}");
        assert!(worst >= peak, "{worst} < {peak}");
        // the samples on the middle iso-curve see the skin on its balls
        let k = &Kernel::default();
        let cone = EnvelopeCone {
            c: Point3::new(0.5, 0.0, 0.0),
            r: 1.0,
            axis: None,
        };
        for share in SKIN_SHARES {
            let off = cone.distance(skin.evaluate_point(k, Point2::new(0.5, share)).unwrap());
            assert!(off.abs() < 1e-12, "{share}: {off}");
        }
    }

    /// The same skin on its balls everywhere is kept: its proved bound is rounding only.
    #[test]
    fn a_skin_on_its_balls_is_kept_on_its_bound() {
        let skin = skin_bound::tests::bulged_tube(1.0, 0.0);
        let mut mock = SkinMock::new(1.0, 0.0, None);
        let c = skin_check(&mut mock, &[0.0, 1.0], &skin).unwrap();
        assert!(c.splits.is_empty(), "{:?}", c.worst);
        assert!(c.worst < 1e-12, "{}", c.worst);
    }

    /// Through `FlushCurve`: the bulged skin (the mock builds it whatever the stations) is
    /// refused at the cap; with the samples alone the round was kept after one round, off
    /// its balls by twenty times the tolerance.
    #[test]
    fn a_skin_off_its_balls_between_the_samples_is_refused_at_the_cap() {
        let tol = mock_tol();
        let bump = 20.0 * tol * 12.0 * 3.0_f64.sqrt();
        let skin = skin_bound::tests::bulged_tube(1.0, bump);
        let e = flush_over(SkinMock::new(1.0, 0.0, Some(skin)), &[0.0, 1.0]).unwrap_err();
        match e.blend_failure() {
            Some(&BlendFailure::SkinPastStationCap { asked, reached, .. }) => {
                assert_eq!(asked, tol);
                assert!(reached > tol, "{reached}");
            }
            other => panic!("{other:?}"),
        }
    }

    /// [`FilletIntersector::skin_splits`] of one round, with no sections kept from before.
    fn skin_splits_fresh(
        fi: &FilletIntersector<'_, '_, NoSurfaceHandle, ()>,
        mock: &mut SkinMock,
        k: &Kernel,
        pnts: &[TsectPnt],
        skins: &[&Surface],
    ) -> Result<SkinCheck> {
        fi.skin_splits(
            mock,
            k,
            pnts,
            skins,
            &mut MidSections::new(),
            &mut SpanProofs::new(),
        )
    }

    /// A span whose skin was kept is not solved again in the next round (#15482): its
    /// middle section depends only on its two stations, which stay, so it is kept with them.
    /// The mock's tube of radius 1 is off its balls (radius `1 + 2 tol t`) by `2 tol t`: the
    /// spans near `t = 0` are kept every round and those past the middle split every round,
    /// to the cap. Each solve starts from its span's stations' middle (the mock records it):
    /// a span the check or the equaliser splits is gone, so a start seen twice is a kept
    /// span solved again.
    #[test]
    fn a_kept_span_is_not_solved_again_in_the_next_skin_round() {
        let tol = mock_tol();
        let skin = skin_bound::tests::bulged_tube(1.0, 0.0);
        let mut mock = SkinMock::new(1.0, 2.0 * tol, Some(skin));
        let e = flush_over_with(&mut mock, &[0.0, 0.25, 0.5, 0.75, 1.0]).unwrap_err();
        match e.blend_failure() {
            Some(&BlendFailure::SkinPastStationCap { rounds, .. }) => {
                assert!(rounds >= 2, "{e}");
            }
            other => panic!("{other:?}"),
        }
        assert!(
            mock.starts.iter().any(|[a, _]| a.x < 0.25),
            "a span near the start is solved: {:?}",
            mock.starts
        );
        let mut seen = std::collections::BTreeSet::new();
        let again: Vec<[Point2; 2]> = mock
            .starts
            .iter()
            .copied()
            .filter(|[a, b]| {
                !seen.insert([a.x.to_bits(), a.y.to_bits(), b.x.to_bits(), b.y.to_bits()])
            })
            .collect();
        assert!(again.is_empty(), "kept spans solved again: {again:?}");
    }

    /// A cancellation reaches the skin check's rounds.
    #[test]
    fn the_skin_check_polls_cancellation() {
        let skin = chord_skin(1.0, 0.0);
        let token = crate::kernel::CancelToken::new();
        token.cancel();
        let mut k = Kernel::default();
        k.set_cancel_token(token);
        let k = &k;
        let (a, b) = surfaces();
        let d = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let fi: FilletIntersector<'_, '_, NoSurfaceHandle, ()> =
            FilletIntersector::new(k, &a, &d, &b, &d, None).unwrap();
        let mut mock = SkinMock::new(1.0, 0.0, None);
        let e = skin_splits_fresh(&fi, &mut mock, k, &skin_stations(&[0.0, 1.0]), &[&skin])
            .unwrap_err();
        assert!(matches!(e, SolidError::Cancelled { .. }), "{e:?}");
    }

    /// A skin of a kind the generator does not build is a port invariant, not a pass.
    #[test]
    fn a_skin_neither_b_spline_nor_definition_is_a_port_invariant() {
        let plane = Surface::from(crate::surface::plane::Plane::new(
            Point3::ZERO,
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            Vec2::new(1.0, 1.0),
            &Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0),
        ));
        let mut mock = SkinMock::new(1.0, 0.0, None);
        let e = skin_check(&mut mock, &[0.0, 1.0], &plane).unwrap_err();
        assert!(matches!(e, SolidError::PortInvariant { .. }), "{e:?}");
    }
}
