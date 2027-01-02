//! `SmSurfaceIntersector`, part 1: the intersection point [`TsectPnt`] (`SmTsectPnt`)
//! and the intersector object [`SurfaceIntersector`] with its construction, point
//! lists (start, through and curve points), step size, span accuracy test, point
//! refinement, curve reversal and the "is this point already found" predicates, plus
//! the file-static helpers `sm_ComputeCurveType`, `sm_IsPointOnCurve` and
//! `sm_FlushCrv`.
//!
//! Upstream: `source/SMLib/src/SmSurfaceIntersector.cpp`,
//! `source/SMLib/inc/SmSurfaceIntersector.h`.
//!
//! | Rust                                              | Upstream                                         |
//! |---------------------------------------------------|--------------------------------------------------|
//! | [`IntersectionPointType`]                         | `SmIntersectionPointType`                        |
//! | [`TsectPnt`], [`TsectPnt::new`], `Clone`          | `SmTsectPnt`, its default and copy constructors  |
//! | `Drop` (implicit)                                 | `SmTsectPnt::~SmTsectPnt`                        |
//! | [`TsectPnt::assign`]                              | `SmTsectPnt::operator=`                          |
//! | [`TsectPnt::is_bounded`]                          | `SmTsectPnt::IsBounded`                          |
//! | [`TsectPnt::classify_point_params`]               | `SmTsectPnt::ClassifyPointParams`                |
//! | [`TsectPnt::point_type`], [`TsectPnt::u_param_type`], [`TsectPnt::v_param_type`], [`TsectPnt::uv_pos`], [`TsectPnt::uv_deriv`], [`TsectPnt::srf_pos`], [`TsectPnt::srf_du`], [`TsectPnt::srf_dv`], [`TsectPnt::srf_duu`], [`TsectPnt::srf_duv`], [`TsectPnt::srf_dvv`], [`TsectPnt::srf_norm`], [`TsectPnt::crv_pos`], [`TsectPnt::crv_deriv`], [`TsectPnt::srf_eval_matrix`] (and `_mut` setters) | `PointType`, `UParamType`, `VParamType`, `UVPos`, `UVDeriv`, `SrfPos`, `SrfDu`, `SrfDv`, `SrfDuu`, `SrfDuv`, `SrfDvv`, `SrfNorm`, `CrvPos`, `CrvDeriv`, `SrfEvalMatrix` |
//! | [`SurfaceIntersector`], [`SurfaceIntersector::new`] | `SmSurfaceIntersector`, its constructor        |
//! | `Drop` (implicit)                                 | `~SmSurfaceIntersector`                          |
//! | [`SurfaceIntersector::surface`], [`SurfaceIntersector::this_approx_tol_3d`], [`SurfaceIntersector::this_ang_tol_rad`] | `GetSurface`, `GetThisApproxTol3d`, `GetThisAngTolRad` |
//! | [`SurfaceIntersector::set_extension_distance`]    | `SetExtensionDistance`                           |
//! | [`SurfaceIntersector::set_use_surface_edges`]     | `SetUseSurfaceEdges`                             |
//! | [`SurfaceIntersector::compute_point_values_delta`] | `ComputePointValuesDelta` (inline `SM_ERR`)     |
//! | [`SurfaceIntersector::step_back_from_singularity`] | `StepBackFromSingularity`                       |
//! | [`SurfaceIntersector::compute_singularity_point`] | `ComputeSingularityPoint`                        |
//! | [`SurfaceIntersector::compute_step_size`]         | `ComputeStepSize`                                |
//! | [`SurfaceIntersector::refine_point`]              | `RefinePoint`                                    |
//! | [`SurfaceIntersector::test_span_accuracy`], [`SpanAccuracy`] | `TestSpanAccuracy`                    |
//! | [`SurfaceIntersector::add_point_to_curve`]        | `AddPointToCurve`                                |
//! | [`SurfaceIntersector::add_start_point`]           | `AddStartPoint`                                  |
//! | [`SurfaceIntersector::is_same_tangent_cluster`], [`IntersectionPointType::is_tangent_type`], `tangent_start_rank` (private) | the SolidCraft fork's `IsSameTangentCluster`, `sm_IsTangentType`, `sm_TangentStartRank` (WR-76) |
//! | [`SurfaceIntersector::add_through_point`]         | `AddThroughPoint`                                |
//! | [`SurfaceIntersector::reverse_curve_direction`]   | `ReverseCurveDirection`                          |
//! | [`SurfaceIntersector::is_point_on_curve`]         | `IsPointOnCurve`                                 |
//! | [`SurfaceIntersector::is_point_on_start_point`]   | `IsPointOnStartPoint`                            |
//! | [`SurfaceIntersector::evaluate_law_point`]        | `EvaluateLawPoint`                               |
//! | [`compute_curve_type`]                            | `sm_ComputeCurveType` (static)                   |
//! | [`is_point_on_tsect_curve`]                       | `sm_IsPointOnCurve` (static)                     |
//! | [`flush_crv`]                                     | `sm_FlushCrv` (static)                           |
//!
//! Deviations:
//! - **Point storage.** Upstream allocates `SmTsectPnt`s from the block manager
//!   `m_vTSPntMgr` and threads them through the intrusive circular lists
//!   `m_vCurvePoints`, `m_vStartPoints` and `m_vThroughPoints`. Here the intersector
//!   owns an arena of points ([`SurfaceIntersector::alloc_point`], addressed by
//!   [`TsectId`]) and each list is a `Vec` of ids in list order (`Append` pushes,
//!   `Prepend` inserts at the front). `m_pStartPoint` / `m_pEndPoint` are optional
//!   ids. Linking a point that is already on a list (undefined upstream: it corrupts
//!   both lists) is rejected with [`SolidError::InvalidInput`]. The list links of
//!   `SmListNode` are not part of [`TsectPnt`], so [`TsectPnt::assign`] does not
//!   clear them as `operator=` does.
//! - **Surface index.** The accessors and [`SurfaceIntersector::step_back_from_singularity`]
//!   take a [`SrfIndex`] instead of a `ULONG` (upstream indexes out of bounds for
//!   values above 1).
//! - **Unused members.** `m_apUserPointer` (not used by SMLib), `m_cpContext` (never
//!   set) and the `SmGlobalSolver` base part (the settings the constructor writes
//!   are used by none of these methods; the solver is set up by the unit that drives
//!   it) are not modelled.
//! - **Arguments.** Out-params become return values. `ComputeStepSize`'s unused point,
//!   `TestSpanAccuracy`'s unused mid point and `EvaluateLawPoint`'s unset curve
//!   parameter are dropped. [`SurfaceIntersector::evaluate_law_point`] takes the
//!   law as `&mut FilletLaw`: upstream's `const SmFilletLaw&` caches a B-spline law's
//!   extension through a `const` cast.
//!   An out-param upstream leaves unset is `None` ([`SpanAccuracy::deviation_found`]).
//! - **Boolean methods.** `IsPointOnCurve` and `sm_IsPointOnCurve` return an
//!   `SmBoolean` but use `SER`: a failing call returns its (non-zero) status, which
//!   the caller reads as `TRUE`. By default the port returns `Ok(true)` there
//!   ([`SolidError::Unported`] still propagates); see the `WR-52` opt-in fix below.
//! - **`AddStartPoint`** keeps upstream's "replace a bounded start point by the exact
//!   one" branch, which only reassigns a local pointer: the exact candidate is
//!   dropped and the bounded point stays.
//! - **Fix (WR-76, #392).** `AddStartPoint` keeps one start point per tangent cluster
//!   ([`SurfaceIntersector::is_same_tangent_cluster`]): a candidate in a cluster
//!   replaces the start point it clusters with when it ranks better and is dropped
//!   otherwise (the SolidCraft fork's tangency-labs/smlib@0ce09f2); upstream keeps
//!   every start point of the cluster.
//! - **WR-51.** `IsPointOnStartPoint` compares each distance with the tolerance;
//!   upstream compares the squared distance with the tolerance itself.
//! - **WR-52.** [`SurfaceIntersector::is_point_on_curve`] (`SmSurfaceIntersector.cpp:7376`,
//!   `:7391`) and [`is_point_on_tsect_curve`] (`SmSurfaceIntersector.cpp:4195`)
//!   propagate a failing `EvaluatePoint`, `DropPoint`, or Hermite `LocalPointSolve`
//!   call as `Err(...)`; upstream maps those statuses to `TRUE` (`SER` inside an
//!   `SmBoolean`).
//! - **Surface calls.** `SmSurface::IsClosed`, `SmSurface::EvaluateNormal` and
//!   `SmSurface::Evaluate1stDerivatives` go through `surface::surface::p7` (the
//!   last co-ported there from unit `surface.surface_p1`).
//! - **Offset distances.** `EvaluateLawPoint` sets the offset distances of the
//!   intersector's surfaces, which it shares with its owner as upstream does
//!   (`OffsetSurface::set_offset_distance` takes `&self`). Statuses upstream ignores
//!   are ignored, except `Unported`, which always propagates.
//! - **The singular parameter at a pole (not upstream).** `StepBackFromSingularity`
//!   takes a point's singular parameter from the curve 1 % of the span back from the
//!   pole. For a point on the degenerate boundary itself (placed there by
//!   `ComputePointValues`, part 2) the parameter is instead the limit along the curve's
//!   tangent, `FindDegenParamForDirection`
//!   ([`SurfaceIntersector::pole_singular_parameter`]); the surface derivatives are
//!   still taken at the stepped-back point's distance from the pole, on the curve's
//!   direction (across the seam from the parameter the point keeps, when the curve's
//!   last step crossed the seam into the pole).
//! - **Certified spans on a sphere (not upstream, #16669).** `TestSpanAccuracy`'s five
//!   clamped samples are kept. A span on an analytic sphere is accepted only once its UV
//!   image is also certified within `this_approx_tol_3d` of the 3D span over the whole
//!   span ([`SurfaceIntersector::span_images_certified`], [`super::sphere_span`],
//!   bisection depth bound [`super::sphere_span::MAX_DEPTH`]). Otherwise it is rejected as
//!   a sampled failure is, and the trace shortens its step.
//! - **The default tolerance from both surfaces (not upstream).** Upstream's constructor
//!   says its default is "based on the sizes of the surfaces" but sizes it from surface 1
//!   alone, so a plane first ran at a thousandth of its 2.47e6 natural domain and the
//!   swapped order at the other surface's size. Here each surface gives a scale
//!   (`default_tolerance_measure`: its size over a bounded domain, the cross-section
//!   at the parameter nearest 0 when one range is unbounded, none for two) and the
//!   default is the smaller scale over 1000, then the smaller size, then upstream's
//!   size of surface 1. Surface 2's evaluations now propagate `Unported` and
//!   cancellation as surface 1's do.
//! - **Spans at a shallow crossing (not upstream, solidcore#3781).** `TestSpanAccuracy`
//!   compares a span with its images on the two surfaces. Where the surfaces cross at the
//!   angle `a`, points of both stay within `d` of each other as far as `d / sin a` from the
//!   crossing, so a span passed 2.8e-5 off the curve two cylinders overlapping by 0.01 cross
//!   in, at a tolerance of 2e-5. The points were on the curve; the spans between them were
//!   given their chords as length, which flattens an arc. Where a curve leaves a crossing
//!   shallower than 30 degrees by more than the tolerance
//!   ([`SurfaceIntersector::span_near_crossing`]), `flush_curve` gives its spans at less than
//!   30 degrees the length of the arc between their ends (`arc_span`). The points stay, and so
//!   do its steeper spans and every curve within the tolerance.
//! - **Not ported here.** `SmTsectPnt::Dump` / `Draw` (debug output) and the
//!   `SM_DEBUG_CODE` blocks (graphics and jump statistics).
//!

use crate::blend::fillet_law::FilletLaw;
use crate::curve::curve::p3::PointSolveOptions;
use crate::curve::curve::p6::DropPointCaches;
use crate::curve::curve::Curve;
use crate::curve::hermite_curve::HermiteCurve;
use crate::error::intersect::IntersectFailure;
use crate::error::surface::SurfaceFailure;
use crate::error::{Result, SolidError};
use crate::geom::extent1d::{Extent1d, ExtentPointType};
use crate::geom::extent2d::Extent2d;
use crate::geom::extent3d::Extent3d;
use crate::geom::global_solver::{SolutionRequested, SolverOperation};
use crate::geom::tol::is_zero;
use crate::geom::vector2d::{Point2, Vec2};
use crate::geom::vector3d::{sqrt, Point3, Vec3};
use crate::intersect::surface_drop_lib::knot_lines::KnotLines;
use crate::kernel::Kernel;
use crate::math::det;
use crate::math::{
    max2, max3, min2, EFF_ZERO, EFF_ZERO_RAD, EFF_ZERO_SQ, EFF_ZERO_SQRT, INFINITE_PARAMETER, PI,
};
use crate::nurbs::b_spline_curve::{BSplineCurve, BSplineCurveForm, CanonicalData, KnotType};
use crate::nurbs::b_spline_surface::SurfParamType;
use crate::nurbs::knots::Side;
use crate::surface::surface::p2::TsectCurveType;
use crate::surface::surface::{Surface, SurfaceKind};

use super::sphere_span;

/// The singular parameter of a curve point at a pole
/// ([`SurfaceIntersector::pole_singular_parameter`]).
#[derive(Debug, Clone, Copy, PartialEq)]
struct PoleParameter {
    /// The parameter the point keeps: the image of the curve's direction nearest the
    /// curve's side, clamped to the domain.
    kept: f64,
    /// The parameter of the curve's direction in the domain, where the derivatives are
    /// taken: `kept`, or across the seam from it when the clamp moved `kept` onto the seam.
    along: f64,
}

const OP_POINT: &str = "intersect::surface_intersector::p1::SurfaceIntersector::point";
const OP_LIST: &str = "intersect::surface_intersector::p1::SurfaceIntersector::add_to_list";
const OP_DELTA: &str =
    "intersect::surface_intersector::p1::SurfaceIntersector::compute_point_values_delta";
const OP_SING: &str =
    "intersect::surface_intersector::p1::SurfaceIntersector::compute_singularity_point";
const OP_SPAN: &str = "intersect::surface_intersector::p1::SurfaceIntersector::test_span_accuracy";
const OP_REVERSE: &str =
    "intersect::surface_intersector::p1::SurfaceIntersector::reverse_curve_direction";
const OP_LAW: &str = "intersect::surface_intersector::p1::SurfaceIntersector::evaluate_law_point";

/// `SM_MAX_USER_DOUBLES`.
pub const MAX_USER_DOUBLES: usize = 4;

/// `NUM_TEST_POINTS` of `TestSpanAccuracy`.
const NUM_SPAN_TEST_POINTS: usize = 5;

/// The sine of the crossing angle from which [`SurfaceIntersector::span_near_crossing`] asks
/// nothing: the surfaces' own distance bounds that of the crossing within twice.
pub(super) const STEEP_CROSSING_SIN: f64 = 0.5;

/// Spans whose ends both cross steeper than this sine are not measured: a span turns too
/// little to reach [`STEEP_CROSSING_SIN`] between them.
const SKIPPED_CROSSING_SIN: f64 = 0.75;

/// The least sine of the crossing angle [`SurfaceIntersector::span_near_crossing`] holds a
/// span to the whole tolerance at. Towards a tangency the crossing has no place to measure
/// from, and the asked closeness of the surfaces stops at this part of the tolerance.
const LEAST_CROSSING_SIN: f64 = 1.0 / 64.0;

/// Spans of at most this many tolerances are not asked to be nearer the crossing.
const SHORT_SPAN_TOLERANCES: f64 = 100.0;

// ---- intersection point ------------------------------------------------------------------

/// The type of an intersection point (`SmIntersectionPointType`); the order is
/// upstream's (some code compares ranks).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub enum IntersectionPointType {
    /// `SM_IP_UNDEFINED`: cleared value of a deleted point.
    Undefined = 0,
    /// `SM_IP_UNKNOWN`.
    #[default]
    Unknown = 1,
    /// `SM_IP_CROSSING`: the surface normals are not parallel.
    Crossing = 2,
    /// `SM_IP_TANGENT_POINT`: the surfaces touch at the point.
    TangentPoint = 3,
    /// `SM_IP_TANGENT_CURVE`: the point is on a tangent curve.
    TangentCurve = 4,
    /// `SM_IP_SINGULARITY`: the nexus of 4 or 6 intersection curves.
    Singularity = 5,
    /// `SM_IP_COINCIDENCE`: the second fundamental forms match.
    Coincidence = 6,
    /// `SM_IP_TOUCHING`: the only point of intersection of two natural boundaries.
    Touching = 7,
}

impl IntersectionPointType {
    /// A tangent point, tangent curve or coincidence point (the fork's
    /// `sm_IsTangentType`, fix WR-76, #392).
    #[must_use]
    pub const fn is_tangent_type(self) -> bool {
        matches!(
            self,
            Self::TangentPoint | Self::TangentCurve | Self::Coincidence
        )
    }

    /// The upstream enum value.
    #[must_use]
    pub const fn code(self) -> i32 {
        self as i32
    }

    /// The type of an upstream enum value.
    #[must_use]
    pub const fn from_code(code: i32) -> Option<Self> {
        Some(match code {
            0 => Self::Undefined,
            1 => Self::Unknown,
            2 => Self::Crossing,
            3 => Self::TangentPoint,
            4 => Self::TangentCurve,
            5 => Self::Singularity,
            6 => Self::Coincidence,
            7 => Self::Touching,
            _ => return None,
        })
    }
}

/// Which of the two intersected surfaces (upstream `ULONG lSrf`, 0 or 1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SrfIndex {
    /// `m_cpSurface[0]`.
    First,
    /// `m_cpSurface[1]`.
    Second,
}

impl SrfIndex {
    /// The upstream index (0 or 1).
    #[must_use]
    pub const fn index(self) -> usize {
        match self {
            Self::First => 0,
            Self::Second => 1,
        }
    }
}

const fn pick<T>(a: &[T; 2], s: SrfIndex) -> &T {
    match s {
        SrfIndex::First => &a[0],
        SrfIndex::Second => &a[1],
    }
}

fn pick_mut<T>(a: &mut [T; 2], s: SrfIndex) -> &mut T {
    match s {
        SrfIndex::First => &mut a[0],
        SrfIndex::Second => &mut a[1],
    }
}

/// An intersection point (`SmTsectPnt`): a point on both surfaces with its UV
/// positions and tangents, both surfaces' evaluation matrices and the 3D position and
/// tangent of the intersection curve.
#[derive(Debug, Clone, PartialEq)]
pub struct TsectPnt {
    /// `m_ePointType`.
    pub point_type: IntersectionPointType,
    /// `m_eUVParamType[srf][0 = u, 1 = v]`: the UV point against the target domain.
    pub uv_param_type: [[ExtentPointType; 2]; 2],
    /// `m_vUVCurvePV[srf][0 = uv position, 1 = uv tangent]`.
    pub uv_curve_pv: [[Vec2; 2]; 2],
    /// `m_vSurfacePV[srf][i][j]`: `[0][0]` position, `[1][0]` `Su`, `[0][1]` `Sv`,
    /// `[2][0]` `Suu`, `[1][1]` `Suv`, `[0][2]` `Svv`, `[2][2]` normal; `[1][2]` and
    /// `[2][1]` are unused.
    pub surface_pv: [[[Vec3; 3]; 3]; 2],
    /// `m_v3DCurvePV`: intersection curve position and tangent.
    pub curve_pv: [Vec3; 2],
    /// `m_dCurveParameter`.
    pub curve_parameter: f64,
    /// `m_dTangentPlaneAngleRad`: angle between the surface normals.
    pub tangent_plane_angle_rad: f64,
    /// `m_dDeviation`: largest distance to each surface.
    pub deviation: f64,
    /// `m_adUserDoubles`: per-algorithm scratch values.
    pub user_doubles: [f64; MAX_USER_DOUBLES],
    /// `m_apUserPointer[0..2]` (`None`: `NULL`). SMLib's only writer
    /// (`SmFilletGeom::MakeRailEdgeuse`) stores surfaces in them; their only reader,
    /// `SmFilletNx2Corner::AdjustTangentCorner`, went with the fork's smlib#113 (34288e5,
    /// #2400).
    pub user_pointer: [Option<UserSurface>; 2],
    /// Not upstream (#18488): the second point of a corner the trace turns on a `C0` knot
    /// line (`SurfaceIntersector::corner_at_stall`): the point before it in the curve,
    /// at the same curve parameter, seen from the line's other side.
    /// [`SurfaceIntersector::flush_curve`] starts the next span at it.
    pub corner: bool,
}

/// A surface held by an intersection point's user pointer (`(void*)pSrf`). Copies of
/// the point share it; two user pointers are equal when they hold the same surface
/// (pointer identity, as upstream compares `void*`).
#[derive(Debug, Clone)]
pub struct UserSurface(pub std::sync::Arc<Surface>);

impl PartialEq for UserSurface {
    fn eq(&self, other: &Self) -> bool {
        std::sync::Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Default for TsectPnt {
    fn default() -> Self {
        Self::new()
    }
}

/// `m_eUVParamType[s][t]` is a natural boundary classification (start, end or both).
const fn is_boundary_type(t: ExtentPointType) -> bool {
    matches!(
        t,
        ExtentPointType::Start | ExtentPointType::End | ExtentPointType::Both
    )
}

impl TsectPnt {
    /// The default point (`SmTsectPnt()`): type unknown, parameters zero, vectors
    /// uninitialised ([`Vec3::UNDEF`], the `SmVector3d` member initialisers).
    #[must_use]
    pub const fn new() -> Self {
        Self {
            point_type: IntersectionPointType::Unknown,
            uv_param_type: [[ExtentPointType::Unknown; 2]; 2],
            uv_curve_pv: [[Vec2::UNDEF; 2]; 2],
            surface_pv: [[[Vec3::UNDEF; 3]; 3]; 2],
            curve_pv: [Vec3::UNDEF; 2],
            curve_parameter: 0.0,
            tangent_plane_angle_rad: 0.0,
            deviation: 0.0,
            user_doubles: [0.0; MAX_USER_DOUBLES],
            user_pointer: [None, None],
            corner: false,
        }
    }

    /// `operator=`: copies everything but the unused `[1][2]` and `[2][1]` entries of
    /// the evaluation matrices.
    pub fn assign(&mut self, other: &Self) {
        if core::ptr::eq(self, other) {
            return;
        }
        self.point_type = other.point_type;
        self.uv_param_type = other.uv_param_type;
        self.uv_curve_pv = other.uv_curve_pv;
        for (dst, src) in self.surface_pv.iter_mut().zip(other.surface_pv.iter()) {
            dst[0] = src[0];
            dst[1][0] = src[1][0];
            dst[1][1] = src[1][1];
            dst[2][0] = src[2][0];
            dst[2][2] = src[2][2];
        }
        self.curve_pv = other.curve_pv;
        self.curve_parameter = other.curve_parameter;
        self.tangent_plane_angle_rad = other.tangent_plane_angle_rad;
        self.deviation = other.deviation;
        self.user_doubles = other.user_doubles;
        self.user_pointer.clone_from(&other.user_pointer);
        self.corner = other.corner;
    }

    /// Not upstream (#27201): true when the UV point on surface `srf` is classified on a
    /// side of its domain (start, end or both, in u or in v).
    #[must_use]
    pub const fn is_on_domain_side(&self, srf: SrfIndex) -> bool {
        is_boundary_type(self.u_param_type(srf)) || is_boundary_type(self.v_param_type(srf))
    }

    /// True when either UV point is classified on a natural domain boundary or
    /// outside it (`IsBounded`).
    #[must_use]
    pub fn is_bounded(&self) -> bool {
        self.uv_param_type
            .iter()
            .flatten()
            .any(|&t| t != ExtentPointType::Inside && t != ExtentPointType::Unknown)
    }

    /// Classifies the UV points `uvs` against the target domains `uv_domains`
    /// (`ClassifyPointParams`; upstream default `tol_3d = SM_EFF_ZERO`). The UV
    /// tolerance of a surface is `tol_3d / max(0.99, |S_u|)` (resp. `S_v`, from this
    /// point's evaluation matrix) capped at a tenth of the domain; without a surface
    /// it is that tenth. Only the presence of `surfaces` matters.
    pub fn classify_point_params(
        &mut self,
        uvs: [Point2; 2],
        surfaces: [Option<&Surface>; 2],
        uv_domains: &[Extent2d; 2],
        tol_3d: f64,
    ) {
        let [uv0, uv1] = uvs;
        let [s0, s1] = surfaces;
        let [d0, d1] = uv_domains;
        self.uv_param_type[0] = classify_one(
            uv0,
            s0.is_some(),
            d0,
            self.surface_pv[0][1][0],
            self.surface_pv[0][0][1],
            tol_3d,
        );
        self.uv_param_type[1] = classify_one(
            uv1,
            s1.is_some(),
            d1,
            self.surface_pv[1][1][0],
            self.surface_pv[1][0][1],
            tol_3d,
        );
    }

    /// `PointType()`.
    #[must_use]
    pub const fn point_type(&self) -> IntersectionPointType {
        self.point_type
    }

    /// `UParamType(srf)`.
    #[must_use]
    pub const fn u_param_type(&self, srf: SrfIndex) -> ExtentPointType {
        pick(&self.uv_param_type, srf)[0]
    }

    /// `VParamType(srf)`.
    #[must_use]
    pub const fn v_param_type(&self, srf: SrfIndex) -> ExtentPointType {
        pick(&self.uv_param_type, srf)[1]
    }

    /// `UVPos(srf)`.
    #[must_use]
    pub const fn uv_pos(&self, srf: SrfIndex) -> Point2 {
        pick(&self.uv_curve_pv, srf)[0]
    }

    /// `UVPos(srf)`, mutable.
    pub fn uv_pos_mut(&mut self, srf: SrfIndex) -> &mut Point2 {
        &mut pick_mut(&mut self.uv_curve_pv, srf)[0]
    }

    /// `UVDeriv(srf)`.
    #[must_use]
    pub const fn uv_deriv(&self, srf: SrfIndex) -> Vec2 {
        pick(&self.uv_curve_pv, srf)[1]
    }

    /// `UVDeriv(srf)`, mutable.
    pub fn uv_deriv_mut(&mut self, srf: SrfIndex) -> &mut Vec2 {
        &mut pick_mut(&mut self.uv_curve_pv, srf)[1]
    }

    /// `SrfPos(srf)`.
    #[must_use]
    pub const fn srf_pos(&self, srf: SrfIndex) -> Point3 {
        pick(&self.surface_pv, srf)[0][0]
    }

    /// `SrfPos(srf)`, mutable.
    pub fn srf_pos_mut(&mut self, srf: SrfIndex) -> &mut Point3 {
        &mut pick_mut(&mut self.surface_pv, srf)[0][0]
    }

    /// `SrfDu(srf)`.
    #[must_use]
    pub const fn srf_du(&self, srf: SrfIndex) -> Vec3 {
        pick(&self.surface_pv, srf)[1][0]
    }

    /// `SrfDu(srf)`, mutable.
    pub fn srf_du_mut(&mut self, srf: SrfIndex) -> &mut Vec3 {
        &mut pick_mut(&mut self.surface_pv, srf)[1][0]
    }

    /// `SrfDv(srf)`.
    #[must_use]
    pub const fn srf_dv(&self, srf: SrfIndex) -> Vec3 {
        pick(&self.surface_pv, srf)[0][1]
    }

    /// `SrfDv(srf)`, mutable.
    pub fn srf_dv_mut(&mut self, srf: SrfIndex) -> &mut Vec3 {
        &mut pick_mut(&mut self.surface_pv, srf)[0][1]
    }

    /// `SrfDuu(srf)`.
    #[must_use]
    pub const fn srf_duu(&self, srf: SrfIndex) -> Vec3 {
        pick(&self.surface_pv, srf)[2][0]
    }

    /// `SrfDuv(srf)`.
    #[must_use]
    pub const fn srf_duv(&self, srf: SrfIndex) -> Vec3 {
        pick(&self.surface_pv, srf)[1][1]
    }

    /// `SrfDvv(srf)`.
    #[must_use]
    pub const fn srf_dvv(&self, srf: SrfIndex) -> Vec3 {
        pick(&self.surface_pv, srf)[0][2]
    }

    /// `SrfNorm(srf)`.
    #[must_use]
    pub const fn srf_norm(&self, srf: SrfIndex) -> Vec3 {
        pick(&self.surface_pv, srf)[2][2]
    }

    /// `CrvPos()`.
    #[must_use]
    pub const fn crv_pos(&self) -> Point3 {
        self.curve_pv[0]
    }

    /// `CrvPos()`, mutable.
    pub fn crv_pos_mut(&mut self) -> &mut Point3 {
        &mut self.curve_pv[0]
    }

    /// `CrvDeriv()`.
    #[must_use]
    pub const fn crv_deriv(&self) -> Vec3 {
        self.curve_pv[1]
    }

    /// `CrvDeriv()`, mutable.
    pub fn crv_deriv_mut(&mut self) -> &mut Vec3 {
        &mut self.curve_pv[1]
    }

    /// `SrfEvalMatrix(srf)`: the evaluation matrix of a surface.
    #[must_use]
    pub const fn srf_eval_matrix(&self, srf: SrfIndex) -> &[[Vec3; 3]; 3] {
        pick(&self.surface_pv, srf)
    }

    /// `SrfEvalMatrix(srf)`, mutable.
    pub fn srf_eval_matrix_mut(&mut self, srf: SrfIndex) -> &mut [[Vec3; 3]; 3] {
        pick_mut(&mut self.surface_pv, srf)
    }

    /// Both bounded-intersection tests of `AddStartPoint`: the deviation exceeds
    /// `scaled_zero` and both UV points are on a natural boundary.
    fn is_bounded_start(&self, scaled_zero: f64) -> bool {
        let [[u0, v0], [u1, v1]] = self.uv_param_type;
        self.deviation > scaled_zero
            && (is_boundary_type(u0) || is_boundary_type(v0))
            && (is_boundary_type(u1) || is_boundary_type(v1))
    }
}

/// One surface's half of `ClassifyPointParams`.
fn classify_one(
    uv: Point2,
    has_surface: bool,
    domain: &Extent2d,
    du: Vec3,
    dv: Vec3,
    tol_3d: f64,
) -> [ExtentPointType; 2] {
    let u_ivl = domain.u_interval();
    let v_ivl = domain.v_interval();
    let u_band = u_ivl.length() / 10.0;
    let v_band = v_ivl.length() / 10.0;

    let (mut tol_u, mut tol_v);
    if has_surface {
        let mut u_size = du.length();
        if u_size < EFF_ZERO {
            u_size = EFF_ZERO;
        }
        let mut v_size = dv.length();
        if v_size < EFF_ZERO {
            v_size = EFF_ZERO;
        }
        tol_u = min2(u_band, tol_3d / max2(0.99, u_size));
        tol_v = min2(v_band, tol_3d / max2(0.99, v_size));
    } else {
        tol_u = u_band;
        tol_v = v_band;
    }
    if tol_u < EFF_ZERO {
        tol_u = EFF_ZERO;
    }
    if tol_v < EFF_ZERO {
        tol_v = EFF_ZERO;
    }
    [
        u_ivl.classify_point(uv.x, tol_u),
        v_ivl.classify_point(uv.y, tol_v),
    ]
}

// ---- the intersector -----------------------------------------------------------------------

/// The index of a [`TsectPnt`] in a [`SurfaceIntersector`]'s point arena (upstream
/// an `SmTsectPnt*` from `m_vTSPntMgr`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TsectId(pub usize);

impl TsectId {
    /// The arena index.
    #[must_use]
    pub const fn index(self) -> usize {
        self.0
    }
}

/// The result of [`SurfaceIntersector::test_span_accuracy`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpanAccuracy {
    /// `rbFoundGoodPoint`: the span passed the angle and distance tests.
    pub found_good_point: bool,
    /// `rdDeviationFound`: the largest curve/surface distance of the test points;
    /// `None` when upstream leaves it unset (the span failed the angle test).
    pub deviation_found: Option<f64>,
    /// `rdAngleFoundRad`: the angle between the two curve tangents.
    pub angle_found_rad: f64,
}

/// The surface/surface intersector (`SmSurfaceIntersector`): two surfaces with
/// their target domains, the tracing tolerances and state, and the intersection
/// points it collects.
#[derive(Debug, Clone)]
#[allow(clippy::struct_excessive_bools)] // upstream's SmBoolean members
pub struct SurfaceIntersector<'s> {
    /// `m_cpSurface`.
    surfaces: [&'s Surface; 2],
    /// Interior C0 lines of the B-spline patches, in the trace domains.
    pub(super) trace_knot_lines: [Option<KnotLines>; 2],
    /// The departing side of a knot crossing, kept until the tracer accepts the arriving point.
    pub(super) knot_departure: Option<(TsectId, TsectPnt)>,
    /// Where the step tried now runs over a `C0` knot line within the tolerance of the trace's
    /// start ([`SurfaceIntersector::start_as_past_the_line`]).
    pub(super) start_past_line: Option<[Point2; 2]>,
    /// The start points put on a `C0` knot line
    /// ([`SurfaceIntersector::put_starts_on_knot_lines`]), of those not traced yet.
    pub(super) knot_line_starts: Vec<TsectId>,
    /// `m_vUVDomain`: the domain of each surface.
    pub uv_domains: [Extent2d; 2],
    /// `m_bClosedU`.
    pub closed_u: [bool; 2],
    /// `m_bClosedV`.
    pub closed_v: [bool; 2],
    /// `m_bUseSurfaceEdges`: look for start points on the surface boundaries.
    pub use_surface_edges: [bool; 2],
    /// `m_dThisAngTolRad`: largest tangent change between curve samples.
    pub this_ang_tol_rad: f64,
    /// `m_dThisApproxTol3d`: largest distance between the curve and the surfaces.
    pub this_approx_tol_3d: f64,
    /// `m_dSteppingParallelTolRadians`.
    pub stepping_parallel_tol_radians: f64,
    /// `m_dStartParallelTolRadians`.
    pub start_parallel_tol_radians: f64,
    /// `m_dCurveTraceDirection`: `+1` along `N0 x N1`, `-1` against it.
    pub curve_trace_direction: f64,
    /// `m_dLastThroughParmeter`: while clipping an extension
    /// ([`Self::doing_extension_clipping`]), where the clipped extension is measured
    /// from; `0` until the trace reaches it. Not upstream (#26569): during the extension
    /// back from the start of a trace that reached it, the start's parameter on the
    /// reversed curve.
    pub last_through_parameter: f64,
    /// `m_dExtensionDistance`.
    pub extension_distance: f64,
    /// `m_bDoingExtensionClipping`.
    pub doing_extension_clipping: bool,
    /// Not upstream (#2500): an extension of the trace (past its end without an end
    /// point, or back from its start) stops where it comes back onto the curve already
    /// traced, compared in 3D only ([`is_point_on_tsect_span_3d`]): where a surface is
    /// extended round past the closure of its turn, a closed intersection does not
    /// repeat its UV, and the end-point and loop checks, which compare UV too, do not
    /// see it close. Off by default.
    pub extension_stops_on_closure: bool,
    /// Not upstream (#17218): each surface's `[u, v]` period, for a through point a period away.
    pub uv_periods: [[Option<f64>; 2]; 2],
    /// Not upstream (#2500): while an extension runs with
    /// [`Self::extension_stops_on_closure`], the traced curve's point it must not pass:
    /// the start for the extension after the end, the end for the one back from the
    /// start.
    pub extension_closes_at: Option<Point3>,
    /// Not upstream (#2500): whether that extension has left
    /// [`Self::extension_closes_at`] (by ten times the tolerance) since it was set: only
    /// then does coming back onto it close the curve.
    pub extension_left_closure: bool,
    /// Not upstream (#2500): that extension came back onto
    /// [`Self::extension_closes_at`]: the curve is closed, and the extension keeps half of
    /// the gap it ran over (the other half is the other end's), as the extension of a
    /// surface of revolution round its axis keeps half the gap of its turn either end
    /// (WR-650).
    pub extension_closed: bool,
    /// Not upstream (#2500, SolidCraft #19684): the curve parameter of the trace's last
    /// through point, once the trace has reached it (the traced curve's end, where its
    /// extension past the end begins); `None` before. The half of the gap an extension
    /// past the end keeps when it comes back onto the start
    /// ([`Self::extension_closed`]) is measured from there.
    /// [`Self::last_through_parameter`] is not that point: upstream records it only while
    /// clipping an extension of an arc ([`Self::doing_extension_clipping`]).
    pub traced_end_parameter: Option<f64>,
    /// Not upstream (tangency-labs/solidcraft#41804): the last `DoPointIntersection`'s trace came
    /// to where it could not go on, off the domains' sides: no step however small gave a good
    /// point, it stalled or it failed.
    pub trace_broke_off: bool,
    /// Not upstream (#30537): the trace is running the extension back from its start (the
    /// second pass of `DoPointIntersection`), for [`Self::on_extension`].
    pub extending_back: bool,
    /// `m_bCurveIsClosed`.
    pub curve_is_closed: bool,
    /// Not upstream: the `trace_step` calls left to the start-point loop of
    /// `DoIntersection` (`u64::MAX` outside it: no bound); see
    /// [`MAX_START_LOOP_TRACE_STEPS`](super::p4::MAX_START_LOOP_TRACE_STEPS).
    pub trace_steps_left: u64,
    /// Not upstream: the bound `set_trace_budget` starts a start-point loop with,
    /// [`MAX_START_LOOP_TRACE_STEPS`](super::p4::MAX_START_LOOP_TRACE_STEPS) (lowered by
    /// tests only).
    pub(crate) start_loop_trace_steps: u64,
    /// Not upstream: a `trace_step` call was refused because `trace_steps_left` ran out.
    pub trace_budget_refused: bool,
    /// Not upstream (fix WR-76): the curve's only point, when `TraceCurve` stopped
    /// because the first span from it lies on a found curve
    /// ([`SurfaceIntersector::span_on_found_curve`], which requires that point within
    /// `this_approx_tol_3d` of a found curve). [`SurfaceIntersector::flush_curve`]
    /// flushes nothing for that point alone: it is a point of a curve already found,
    /// not a touching point. Cleared with `curve_points` (a new trace, a flush, and each
    /// `curve_points.clear()`).
    pub lone_start_on_found_curve: Option<TsectId>,
    /// `m_bCheckForInteriorCurves` (no longer used upstream).
    pub check_for_interior_curves: bool,
    /// `m_bDoingSelfIntersection`: both surfaces are the same object.
    pub doing_self_intersection: bool,
    /// `m_bClippedByThroughPoint`.
    pub clipped_by_through_point: bool,
    /// `m_bDoBoundaryPointOnCurveTest`.
    pub do_boundary_point_on_curve_test: bool,
    /// `m_vTSPntMgr`: the point arena.
    pub(crate) points: Vec<TsectPnt>,
    /// `m_pStartPoint`.
    pub start_point: Option<TsectId>,
    /// Not upstream (tangency-labs/solidcraft#38726): the surfaces are proved to cross in one
    /// closed curve, so a trace from [`Self::start_point`] closes only where it comes back the
    /// way it left, not across a loop narrower than the widened closing tolerance
    /// ([`is_point_across_tsect_loop`]).
    pub(crate) crosses_once: bool,
    /// Not upstream: the boundary start point the trace running now began at. A closed curve
    /// that only touches the domain's boundary, at that point, comes back round to it, and the
    /// trace closes there as one from [`Self::start_point`] does; without it the trace went round
    /// the curve until it reached [`MAX_TRACE_POINTS`](super::p4::MAX_TRACE_POINTS) (a sphere
    /// cut touching a cylinder's seam went round nine times).
    pub boundary_start: Option<TsectId>,
    /// `m_pEndPoint`.
    pub end_point: Option<TsectId>,
    /// `m_vCurvePoints`.
    pub curve_points: Vec<TsectId>,
    /// `m_vStartPoints`.
    pub(crate) start_points: Vec<TsectId>,
    /// `m_vThroughPoints`.
    pub(crate) through_points: Vec<TsectId>,
    /// Touching points [`SurfaceIntersector::find_boundary_start_points`] left out
    /// because a start point lies on them: added at the end of `DoIntersection` when
    /// no curve found covers them
    /// ([`SurfaceIntersector::add_deferred_touching_points`]; not upstream, which
    /// drops them for good).
    pub(crate) deferred_touching: Vec<super::p3::DeferredTouching>,
    /// The object is an `SmAdvSurfaceIntersector`: the virtual
    /// `ComputeSingularityPoint` that `ComputePointValues` calls is that class's
    /// override, not the basic `SM_ERR` one.
    pub(crate) advanced: bool,
    /// Cached interior `C0` knot lines for both surfaces and the domains they were built for.
    pub(crate) knot_lines: Option<([Extent2d; 2], [KnotLines; 2])>,
}

fn bad_id() -> SolidError {
    SolidError::invalid_input(OP_POINT, "no such intersection point")
}

/// A status upstream ignores: the value, else `fallback` (`Unported` propagates).
fn or_keep<T>(r: Result<T>, fallback: T) -> Result<T> {
    match r {
        Ok(v) => Ok(v),
        Err(e) if e.is_unported_or_cancelled() => Err(e),
        Err(_) => Ok(fallback),
    }
}

/// What one surface over the caller's domain gives the default tolerance of
/// [`SurfaceIntersector::new`]: each value only when it counts.
#[derive(Debug, Clone, Copy, PartialEq)]
struct ToleranceMeasure {
    /// Upstream's size, `|P(min) P(mid)| + |P(mid) P(max)|`.
    size: Option<f64>,
    /// The size for a bounded domain; with exactly one parameter range unbounded, the
    /// same polyline along the bounded range at the point of the unbounded range nearest
    /// 0; none when both ranges are unbounded.
    scale: Option<f64>,
}

/// `|P(a) P(m)| + |P(m) P(b)|` on `surface`: `None` unless all three evaluations
/// succeed and the length is finite and positive (`Unported` and cancellation
/// propagate).
fn polyline_length(k: &Kernel, surface: &Surface, uvs: [Point2; 3]) -> Result<Option<f64>> {
    let mut pts = [Vec3::UNDEF; 3];
    for (p, uv) in pts.iter_mut().zip(uvs) {
        match or_keep(surface.evaluate_point(k, uv).map(Some), None)? {
            Some(q) => *p = q,
            None => return Ok(None),
        }
    }
    let [a, m, b] = pts;
    let length = a.distance(m) + m.distance(b);
    Ok((length.is_finite() && length > 0.0).then_some(length))
}

/// Not upstream (tangency-labs/solidcraft#17720): the size and scale of `surface` over
/// `domain` for the default tolerance of [`SurfaceIntersector::new`]. A domain with an
/// inverted range (the inside-out extent among them) gives neither. A parameter range is
/// unbounded when it is at least [`INFINITE_PARAMETER`] long. With exactly one
/// unbounded range the scale is taken at `clamp(0, lo, hi)` of that range: an
/// extrusion's profile, a cylinder's reference circle, an unbounded cone's base circle.
///
/// # Errors
///
/// `Unported` and cancellation from the surface's evaluations.
fn default_tolerance_measure(
    k: &Kernel,
    surface: &Surface,
    domain: &Extent2d,
) -> Result<ToleranceMeasure> {
    if domain.has_negative_area() {
        return Ok(ToleranceMeasure {
            size: None,
            scale: None,
        });
    }
    let size = polyline_length(
        k,
        surface,
        [domain.min(), domain.evaluate(0.5, 0.5), domain.max()],
    )?;
    let unbounded = |lo: f64, hi: f64| hi - lo >= INFINITE_PARAMETER;
    let nearest_zero = |lo: f64, hi: f64| min2(max2(0.0, lo), hi);
    let (u0, u1, v0, v1) = (
        domain.u_min(),
        domain.u_max(),
        domain.v_min(),
        domain.v_max(),
    );
    let (um, vm) = (0.5 * (u0 + u1), 0.5 * (v0 + v1));
    let scale = match (unbounded(u0, u1), unbounded(v0, v1)) {
        (false, false) => size,
        (false, true) => {
            let v = nearest_zero(v0, v1);
            let uvs = [Point2::new(u0, v), Point2::new(um, v), Point2::new(u1, v)];
            polyline_length(k, surface, uvs)?
        }
        (true, false) => {
            let u = nearest_zero(u0, u1);
            let uvs = [Point2::new(u, v0), Point2::new(u, vm), Point2::new(u, v1)];
            polyline_length(k, surface, uvs)?
        }
        (true, true) => None,
    };
    Ok(ToleranceMeasure { size, scale })
}

impl<'s> SurfaceIntersector<'s> {
    /// The intersector of `surface1` over `uv_domain1` and `surface2` over
    /// `uv_domain2` (`SmSurfaceIntersector(...)`; upstream default
    /// `from_fillet_intersector = FALSE`).
    ///
    /// Unless `from_fillet_intersector`, a domain not contained in its surface's
    /// natural domain is cut to the overlap (reset to the inside-out extent when they
    /// are disjoint). The closedness flags and the default tolerance are taken on the
    /// given domains: `this_approx_tol_3d` is the smaller scale of the two surfaces over
    /// 1000; with no scale, the smaller size; with no size either, upstream's
    /// `(|P(min) P(mid)| + |P(mid) P(max)|) / 1000` of `surface1`
    /// (`default_tolerance_measure`).
    ///
    /// # Errors
    ///
    /// `Unported` and cancellation from either surface's evaluations, and those of the
    /// natural domains and closedness tests.
    pub fn new(
        k: &Kernel,
        surface1: &'s Surface,
        uv_domain1: &Extent2d,
        surface2: &'s Surface,
        uv_domain2: &Extent2d,
        from_fillet_intersector: bool,
    ) -> Result<Self> {
        let mut surf1_uv_domain = surface1.natural_uv_domain_with_nurb(k)?;
        let mut surf2_uv_domain = surface2.natural_uv_domain_with_nurb(k)?;

        // check input - given Surf XSect domains fit within Surface NaturalUVDomains
        //               unless bFromFilletIntersector == TRUE
        if from_fillet_intersector || uv_domain1.is_contained_by(&surf1_uv_domain, EFF_ZERO) {
            surf1_uv_domain = *uv_domain1;
        } else {
            // change input domain to intersection of input and natural domains
            match surf1_uv_domain.intersect(uv_domain1) {
                Ok(d) => surf1_uv_domain = d,
                Err(_) => surf1_uv_domain.init(),
            }
        }
        if from_fillet_intersector || uv_domain2.is_contained_by(&surf2_uv_domain, EFF_ZERO) {
            surf2_uv_domain = *uv_domain2;
        } else {
            match surf2_uv_domain.intersect(uv_domain2) {
                Ok(d) => surf2_uv_domain = d,
                Err(_) => surf2_uv_domain.init(),
            }
        }

        let closed_u0 = surface_is_closed(k, surface1, uv_domain1, SurfParamType::U)?;
        let closed_v0 = surface_is_closed(k, surface1, uv_domain1, SurfParamType::V)?;
        let closed_u1 = surface_is_closed(k, surface2, uv_domain2, SurfParamType::U)?;
        let closed_v1 = surface_is_closed(k, surface2, uv_domain2, SurfParamType::V)?;

        // Compute a reasonable default tolerance for intersection based on the sizes
        // of the surfaces (not upstream, which sizes it from surface1 alone; see
        // `default_tolerance_measure`).
        let m1 = default_tolerance_measure(k, surface1, uv_domain1)?;
        let m2 = default_tolerance_measure(k, surface2, uv_domain2)?;
        let least = |a: Option<f64>, b: Option<f64>| match (a, b) {
            (Some(a), Some(b)) => Some(min2(a, b)),
            (a, b) => a.or(b),
        };
        let this_approx_tol_3d = match (least(m1.scale, m2.scale), least(m1.size, m2.size)) {
            (Some(scale), _) => scale / 1000.0,
            (None, Some(size)) => size / 1000.0,
            // degenerate input on both sides: upstream's size of surface1 (statuses
            // are only reported upstream)
            (None, None) => {
                let p1 = or_keep(surface1.evaluate_point(k, uv_domain1.min()), Vec3::UNDEF)?;
                let p_mid = or_keep(
                    surface1.evaluate_point(k, uv_domain1.evaluate(0.5, 0.5)),
                    Vec3::UNDEF,
                )?;
                let p2 = or_keep(surface1.evaluate_point(k, uv_domain1.max()), Vec3::UNDEF)?;
                let size = p1.distance(p_mid) + p_mid.distance(p2);
                size / 1000.0 // accuracy is 1/1000th size of surface
            }
        };

        let trace_knot_lines = [surface1, surface2].map(|surface| {
            (from_fillet_intersector || !matches!(surface.kind(), SurfaceKind::BSpline(_)))
                .then(KnotLines::none)
        });
        Ok(Self {
            surfaces: [surface1, surface2],
            trace_knot_lines,
            knot_departure: None,
            start_past_line: None,
            knot_line_starts: Vec::new(),
            uv_domains: [surf1_uv_domain, surf2_uv_domain],
            closed_u: [closed_u0, closed_u1],
            closed_v: [closed_v0, closed_v1],
            use_surface_edges: [true, true],
            this_ang_tol_rad: 20.0 * (PI / 180.0),
            this_approx_tol_3d,
            stepping_parallel_tol_radians: EFF_ZERO,
            start_parallel_tol_radians: EFF_ZERO_RAD,
            curve_trace_direction: 1.0,
            last_through_parameter: 0.0,
            extension_distance: 0.0,
            doing_extension_clipping: false,
            extension_stops_on_closure: false,
            uv_periods: [[None; 2]; 2],
            extension_closes_at: None,
            extension_left_closure: false,
            extension_closed: false,
            trace_broke_off: false,
            traced_end_parameter: None,
            extending_back: false,
            curve_is_closed: false,
            trace_steps_left: u64::MAX,
            start_loop_trace_steps: super::p4::MAX_START_LOOP_TRACE_STEPS,
            trace_budget_refused: false,
            lone_start_on_found_curve: None,
            check_for_interior_curves: true,
            doing_self_intersection: core::ptr::eq(surface1, surface2),
            clipped_by_through_point: false,
            do_boundary_point_on_curve_test: true,
            points: Vec::new(),
            start_point: None,
            crosses_once: false,
            boundary_start: None,
            end_point: None,
            curve_points: Vec::new(),
            start_points: Vec::new(),
            through_points: Vec::new(),
            deferred_touching: Vec::new(),
            advanced: false,
            knot_lines: None,
        })
    }

    /// `GetSurface(index)`.
    #[must_use]
    pub const fn surface(&self, srf: SrfIndex) -> &'s Surface {
        match srf {
            SrfIndex::First => self.surfaces[0],
            SrfIndex::Second => self.surfaces[1],
        }
    }

    /// `GetThisApproxTol3d()`.
    #[must_use]
    pub const fn this_approx_tol_3d(&self) -> f64 {
        self.this_approx_tol_3d
    }

    /// `GetThisAngTolRad()`.
    #[must_use]
    pub const fn this_ang_tol_rad(&self) -> f64 {
        self.this_ang_tol_rad
    }

    /// `SetExtensionDistance`.
    pub fn set_extension_distance(&mut self, extension_distance: f64) {
        self.extension_distance = extension_distance;
    }

    /// `SetUseSurfaceEdges`.
    pub fn set_use_surface_edges(&mut self, use_surface1_edges: bool, use_surface2_edges: bool) {
        self.use_surface_edges = [use_surface1_edges, use_surface2_edges];
    }

    // ---- point arena and lists ------------------------------------------------------------

    /// Stores a new point in the arena (upstream: allocated from `m_vTSPntMgr`).
    pub fn alloc_point(&mut self, point: TsectPnt) -> TsectId {
        self.points.push(point);
        TsectId(self.points.len() - 1)
    }

    /// The point `id`.
    pub fn point(&self, id: TsectId) -> Result<&TsectPnt> {
        self.points.get(id.0).ok_or_else(bad_id)
    }

    /// The point `id`, mutable.
    pub fn point_mut(&mut self, id: TsectId) -> Result<&mut TsectPnt> {
        self.points.get_mut(id.0).ok_or_else(bad_id)
    }

    /// Every point of the arena, by id.
    #[must_use]
    pub fn points(&self) -> &[TsectPnt] {
        &self.points
    }

    /// `m_vCurvePoints`, in list order.
    #[must_use]
    pub fn curve_points(&self) -> &[TsectId] {
        &self.curve_points
    }

    /// `m_vStartPoints`, in list order.
    #[must_use]
    pub fn start_points(&self) -> &[TsectId] {
        &self.start_points
    }

    /// `m_vThroughPoints`, in list order.
    #[must_use]
    pub fn through_points(&self) -> &[TsectId] {
        &self.through_points
    }

    /// Not upstream (#30537): whether the trace has no given point left to reach: it has
    /// passed its last through point and has no end point, or it runs back from its
    /// start. From there on it follows the surfaces' continuations past the points it was
    /// given, until a side of their extended domains or one of the extension's limits.
    #[must_use]
    pub fn on_extension(&self) -> bool {
        self.extending_back || (self.through_points.is_empty() && self.end_point.is_none())
    }

    /// True when `id` is linked on one of the three lists.
    #[must_use]
    pub fn is_linked(&self, id: TsectId) -> bool {
        self.curve_points.contains(&id)
            || self.start_points.contains(&id)
            || self.through_points.contains(&id)
    }

    /// Checks that `id` exists and is on no list (linking it again is undefined
    /// upstream).
    fn check_linkable(&self, id: TsectId) -> Result<()> {
        self.point(id)?;
        if self.is_linked(id) {
            return Err(SolidError::invalid_input(
                OP_LIST,
                "intersection point is already on a list",
            ));
        }
        Ok(())
    }

    // ---- simple virtuals -------------------------------------------------------------------

    /// `ComputePointValuesDelta`: not implemented by the basic intersector (`SM_ERR`).
    ///
    /// # Errors
    ///
    /// Always [`IntersectFailure::DeltaStepUnsupported`], status `SM_ERR`: a law intersection
    /// run on the basic intersector asks for it (and tries larger steps, then gives up).
    pub fn compute_point_values_delta(&self) -> Result<()> {
        Err(SolidError::intersect(
            OP_DELTA,
            IntersectFailure::DeltaStepUnsupported,
        ))
    }

    /// `ComputeSingularityPoint`: the basic intersector does not handle singular or
    /// tangent points; it reports and returns `SM_ERR`.
    ///
    /// # Errors
    ///
    /// Always [`IntersectFailure::Tangent`], status `SM_ERR`: a contact the basic
    /// intersector cannot prove is refused by name (`docs/ssi.md` §1).
    pub fn compute_singularity_point(
        &self,
        _uv_values: [Point2; 2],
        _point: TsectId,
        _previous: Option<TsectId>,
    ) -> Result<()> {
        Err(SolidError::intersect(OP_SING, IntersectFailure::Tangent))
    }

    /// `ComputeStepSize`: `100 * this_approx_tol_3d` when `old_step_size` is zero
    /// (`SM_IS_ZERO`), else `old_step_size`.
    #[must_use]
    pub fn compute_step_size(&self, old_step_size: f64) -> f64 {
        if is_zero(old_step_size) {
            100.0 * self.this_approx_tol_3d // default if nothing else goes right
        } else {
            old_step_size
        }
    }

    // ---- singularities -------------------------------------------------------------------------

    /// Steps back from a surface pole along the curve and recomputes good first
    /// derivatives of surface `srf` (`StepBackFromSingularity`): leaves each point its
    /// own curve tangent (WR-550; upstream copies one point's over the other's), drops
    /// the point at `t = 0.01` (from
    /// `previous`) or `t = 0.99` (from `current`, when `step_off_current`) of the
    /// Hermite span onto the surface, and stores the derivatives and the singular
    /// parameter found there in that point. For a point on the degenerate boundary (not
    /// upstream) the singular parameter is the one along the curve's tangent
    /// ([`SurfaceIntersector::pole_singular_parameter`]), and the derivatives are taken
    /// along the curve's direction at the stepped-back point's other parameter.
    pub fn step_back_from_singularity(
        &mut self,
        k: &Kernel,
        sing_dir: SurfParamType,
        srf: SrfIndex,
        step_off_current: bool,
        previous: TsectId,
        current: TsectId,
        step_size: f64,
    ) -> Result<()> {
        let mut prev = self.point(previous)?.clone();
        let mut curr = self.point(current)?.clone();
        let r = self.step_back_from_singularity_points(
            k,
            sing_dir,
            srf,
            step_off_current,
            &mut prev,
            &mut curr,
            step_size,
        );
        // write the point stepped off last (they may be the same point)
        if step_off_current {
            *self.point_mut(previous)? = prev;
            *self.point_mut(current)? = curr;
        } else {
            *self.point_mut(current)? = curr;
            *self.point_mut(previous)? = prev;
        }
        r
    }

    /// [`SurfaceIntersector::step_back_from_singularity`] on points outside the arena
    /// (upstream takes the points by reference).
    pub(crate) fn step_back_from_singularity_points(
        &self,
        k: &Kernel,
        sing_dir: SurfParamType,
        srf: SrfIndex,
        step_off_current: bool,
        prev: &mut TsectPnt,
        curr: &mut TsectPnt,
        step_size: f64,
    ) -> Result<()> {
        // Not upstream (WR-550; the fork's tangency-labs/smlib@8d95600): the points keep
        // their own curve tangents, where upstream copies the tangent of the point
        // stepped off to the other one. The tangent at the singular point comes from the
        // surface's limit normal there (`ComputePointValues`), so it is exact; copying
        // the other point's tangent over it bent the fitted span into the pole. Only the
        // surface derivatives are taken from the stepped-back point.

        let herm = HermiteCurve::new(
            prev.crv_pos(),
            prev.crv_deriv() * step_size,
            curr.crv_pos(),
            curr.crv_deriv() * step_size,
            3,
        );
        let ivl = herm.natural_interval();
        let t_val = if step_off_current { 0.99 } else { 0.01 };
        let pnt = herm.evaluate_point(ivl.evaluate(t_val));

        let surface = self.surface(srf);
        let domain = *pick(&self.uv_domains, srf);
        let (mut found_answer, mut solution) =
            surface_local_point_solve(k, surface, &domain, pnt, prev.uv_pos(srf))?;
        if !found_answer {
            let solutions =
                surface_global_point_solve(k, surface, &domain, pnt, self.this_approx_tol_3d)?;
            if let Some(first) = solutions.first() {
                solution = *first;
                found_answer = true;
            }
        }

        if found_answer {
            let mut uv = Point2::new(solution[0], solution[1]);
            // Not upstream: a point at the pole itself takes the singular parameter along
            // the curve's tangent (`pole_singular_parameter`), the derivatives there
            let (pole, other, toward) = if step_off_current {
                (&*curr, &*prev, -curr.crv_deriv())
            } else {
                (&*prev, &*curr, prev.crv_deriv())
            };
            // the derivatives are taken along the curve's direction, `along`, which on a
            // closed surface may lie across the seam from the parameter the point keeps
            let mut uv_along = uv;
            if let Some(PoleParameter { kept, along }) = self.pole_singular_parameter(
                k,
                srf,
                sing_dir,
                pole.uv_pos(srf),
                other.uv_pos(srf),
                toward,
            )? {
                if sing_dir == SurfParamType::U {
                    uv.x = kept;
                    uv_along.x = along;
                } else {
                    uv.y = kept;
                    uv_along.y = along;
                }
            }
            let (_, du, dv) = evaluate_1st_derivatives(k, surface, uv_along)?;
            let p = if step_off_current { curr } else { prev };
            *p.srf_du_mut(srf) = du;
            *p.srf_dv_mut(srf) = dv;
            if sing_dir == SurfParamType::U {
                p.uv_pos_mut(srf).x = uv.x;
            } else {
                p.uv_pos_mut(srf).y = uv.y;
            }
        }
        Ok(())
    }

    /// Not upstream: the singular parameter of a curve point at a pole of surface `srf`,
    /// when `pole` (its UV point) is on the degenerate boundary along which `srf`
    /// collapses (`sing_dir` [`SurfParamType::U`] or [`SurfParamType::V`]), `None`
    /// elsewhere.
    ///
    /// A smooth curve through a pole leaves it along a single tangent `T`, so the limit of
    /// its singular parameter there is the parameter along the degenerate boundary whose
    /// tangent across it (`S_v` for a pole of constant `v`) points from the pole along the
    /// curve, `toward` (`-T` arriving, `T` leaving): `FindDegenParamForDirection`, a
    /// Newton solve to `SM_EFF_ZERO` from the best of its samples, as the vertex-use code
    /// places an edge at a pole. `StepBackFromSingularity` estimates the same limit by
    /// sampling the span 1 % from the pole; where the pole lies only within the tolerance
    /// of the curve, the curve's direction seen from that close is set by the pole's
    /// offset (an angle of about the offset over the distance), not by the curve, and the
    /// pole point got a singular parameter off by up to a quarter turn and a UV tangent of
    /// order 1e5: every span into the pole then failed the span test, the steps shrank
    /// until a last span of about the tolerance, and the trims failed the body check. On
    /// a surface closed along the boundary the parameter the point keeps,
    /// [`PoleParameter::kept`], is the period's image nearest the curve's side, `near`
    /// (the other point of the span), clamped to the domain: the seam's two parameters
    /// name one direction.
    ///
    /// When the curve's direction lies just past the seam from `near` (its last step
    /// crossed the seam into the pole), that clamp names the seam's direction, not the
    /// curve's: the parameter of the curve's direction is then the image across the seam,
    /// [`PoleParameter::along`], where the derivatives are taken. Elsewhere the two are
    /// equal.
    ///
    /// Both are clamped to the intersector's domain (the solve runs over the
    /// surface's natural domain). Where the solve fails or does not converge, `None`: the
    /// step-back's sampled parameter stays, as before this construction.
    ///
    /// # Errors
    ///
    /// [`SolidError::Unported`] and [`SolidError::Cancelled`] from the solve.
    fn pole_singular_parameter(
        &self,
        k: &Kernel,
        srf: SrfIndex,
        sing_dir: SurfParamType,
        pole: Point2,
        near: Point2,
        toward: Vec3,
    ) -> Result<Option<PoleParameter>> {
        let domain = *pick(&self.uv_domains, srf);
        let (across, across_lo, across_hi, lo, hi, near, closed) = match sing_dir {
            SurfParamType::U => (
                pole.y,
                domain.min().y,
                domain.max().y,
                domain.min().x,
                domain.max().x,
                near.x,
                *pick(&self.closed_u, srf),
            ),
            SurfParamType::V => (
                pole.x,
                domain.min().x,
                domain.max().x,
                domain.min().y,
                domain.max().y,
                near.y,
                *pick(&self.closed_v, srf),
            ),
            _ => return Ok(None),
        };
        if across != across_lo && across != across_hi {
            return Ok(None);
        }
        // the sample tie-break prefers the parameter nearest the curve's side
        let guess = if sing_dir == SurfParamType::U {
            Point2::new(near, pole.y)
        } else {
            Point2::new(pole.x, near)
        };
        // a solve that fails or does not converge leaves the step-back's parameter
        let degen = match self
            .surface(srf)
            .find_degen_param_for_direction(k, guess, toward, true, sing_dir, EFF_ZERO)
        {
            Ok(d) if d.converged => d,
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Ok(_) | Err(_) => return Ok(None),
        };
        let mut s = if sing_dir == SurfParamType::U {
            degen.uv.x
        } else {
            degen.uv.y
        };
        let mut along = s;
        if closed {
            let period = hi - lo;
            if s - near > period / 2.0 {
                s -= period;
            } else if near - s > period / 2.0 {
                s += period;
            }
            // the curve's direction is the image of `s` in the domain: past the seam, the
            // other end's parameter names it (`s` is within half a period of `near`, which
            // is inside the domain, so one period brings it back)
            along = if s < lo {
                s + period
            } else if s > hi {
                s - period
            } else {
                s
            };
        }
        // the solve runs over the natural domain; the trace stays in its own
        Ok(Some(PoleParameter {
            kept: s.max(lo).min(hi),
            along: along.max(lo).min(hi),
        }))
    }

    // ---- refinement and span tests ------------------------------------------------------------------

    /// Refines a guess near a surface/surface intersection to an intersection
    /// (`RefinePoint`): crossing points are refined with `this_approx_tol_3d`, tangent
    /// curve and singular points with ten times that, a tangent point is not refined
    /// (the result is the default solution, `(0, 0)`, clamped); other types fail
    /// (`None`). Returns the refined UV points clamped to the domains, `None` when the
    /// refinement fails.
    pub fn refine_point(
        &self,
        k: &Kernel,
        uv0: Point2,
        uv1: Point2,
        ip_type: IntersectionPointType,
        plane_normal: Option<Vec3>,
        previous_uv: Option<&[Point2]>,
        do_boundary_testing: bool,
    ) -> Result<Option<[Point2; 2]>> {
        let (xsect, tol) = match ip_type {
            IntersectionPointType::TangentCurve | IntersectionPointType::Singularity => {
                (true, self.this_approx_tol_3d * 10.00)
            }
            IntersectionPointType::Crossing => (true, self.this_approx_tol_3d),
            IntersectionPointType::TangentPoint => (false, 0.0),
            _ => return Ok(None),
        };

        let mut sol = [0.0; 4];
        if xsect {
            // do local surface/surface intersection from nextTSP to find next point
            let (found_answer, s) = surface_local_surface_intersect(
                k,
                self.surfaces[0],
                &self.uv_domains[0],
                self.surfaces[1],
                &self.uv_domains[1],
                tol,
                uv0,
                uv1,
                plane_normal,
                previous_uv,
                do_boundary_testing,
            )?;
            if !found_answer {
                return Ok(None);
            }
            sol = s;
        }

        // clamp the refined point to the surface boundaries
        let [s0, s1, s2, s3] = sol;
        Ok(Some([
            self.uv_domains[0].clamp_point(Point2::new(s0, s1)),
            self.uv_domains[1].clamp_point(Point2::new(s2, s3)),
        ]))
    }

    /// Tests the span from point `point` to point `next` (`TestSpanAccuracy`): the
    /// next curve tangent must not be shorter than `stepping_parallel_tol_radians`
    /// (`SM_ERR`), the tangent turn must not exceed `this_ang_tol_rad`, and at five
    /// interior parameters the Hermite span and the two Hermite UV spans mapped onto
    /// their surfaces must agree within `this_approx_tol_3d` (both tests only for a
    /// step longer than `100 * SM_EFF_ZERO`). A rejected span turns a singular `next`
    /// into a crossing point.
    pub fn test_span_accuracy(
        &mut self,
        k: &Kernel,
        point: TsectId,
        next: TsectId,
    ) -> Result<SpanAccuracy> {
        let tsect = self.point(point)?.clone();
        let next_tsp = self.point(next)?.clone();

        // check 3D space tangent vector length
        if next_tsp.crv_deriv().length() < self.stepping_parallel_tol_radians {
            return Err(SolidError::intersect(
                OP_SPAN,
                IntersectFailure::StepTangentTooShort,
            ));
        }

        // get xsect curve parameter StepSize
        let step_size = next_tsp.curve_parameter - tsect.curve_parameter;

        // angle between TsectPnt.3DTangent and NextTSP.3DTangent
        let angle_found_rad = tsect.crv_deriv().angle_between(next_tsp.crv_deriv())?;

        // First do a quick angular test to see if we can reject this span
        if angle_found_rad > self.this_ang_tol_rad && step_size > EFF_ZERO * 100.0 {
            self.demote_singularity(next)?;
            return Ok(SpanAccuracy {
                found_good_point: false,
                deviation_found: None,
                angle_found_rad,
            });
        }

        // Create two parameter space Hermite curves and a 3D Hermite curve.
        let uv_crv0 = HermiteCurve::from_2d(
            tsect.uv_pos(SrfIndex::First),
            tsect.uv_deriv(SrfIndex::First) * step_size,
            next_tsp.uv_pos(SrfIndex::First),
            next_tsp.uv_deriv(SrfIndex::First) * step_size,
            2,
        );
        let uv_crv1 = HermiteCurve::from_2d(
            tsect.uv_pos(SrfIndex::Second),
            tsect.uv_deriv(SrfIndex::Second) * step_size,
            next_tsp.uv_pos(SrfIndex::Second),
            next_tsp.uv_deriv(SrfIndex::Second) * step_size,
            2,
        );
        let crv_3d = HermiteCurve::new(
            tsect.crv_pos(),
            tsect.crv_deriv() * step_size,
            next_tsp.crv_pos(),
            next_tsp.crv_deriv() * step_size,
            3,
        );

        let adjusted_tolerance = self.this_approx_tol_3d;
        let tol_sq = adjusted_tolerance * adjusted_tolerance;
        let mut max_dist_sq = 0.0;

        // for every test point - do a distance check
        for i in 0..NUM_SPAN_TEST_POINTS {
            let param = (i as f64 + 1.0) / (NUM_SPAN_TEST_POINTS as f64 + 1.0);

            // get UV points from UV curves
            let uv3d0 = uv_crv0.evaluate_point(param);
            let uv3d1 = uv_crv1.evaluate_point(param);
            let uv0 = Point2::new(uv3d0.x, uv3d0.y);
            let uv1 = Point2::new(uv3d1.x, uv3d1.y);

            // clamp UV points to surface domains
            let uv0 = self.uv_domains[0].clamp_point(uv0);
            let uv1 = self.uv_domains[1].clamp_point(uv1);

            // get surface points from UVpoints
            let pnt0 = self.surfaces[0].evaluate_point(k, uv0)?;
            let pnt1 = self.surfaces[1].evaluate_point(k, uv1)?;

            // get 3D xyz point from 3D curve
            let crv_pnt = crv_3d.evaluate_point(param);

            // get distances between 3D points
            let dist_sq = pnt0.distance_squared(pnt1);
            let dist_sq_c0 = pnt0.distance_squared(crv_pnt);
            let dist_sq_c1 = pnt1.distance_squared(crv_pnt);

            // get max curve/surface distance
            let dist_sq = max3(dist_sq, dist_sq_c0, dist_sq_c1);

            if dist_sq > max_dist_sq {
                max_dist_sq = dist_sq;
            }

            // when max curve/surface dist is bad
            if dist_sq > tol_sq && step_size > EFF_ZERO * 100.0 {
                self.demote_singularity(next)?;
                return Ok(SpanAccuracy {
                    found_good_point: false,
                    deviation_found: Some(sqrt(max_dist_sq)),
                    angle_found_rad,
                });
            }

            // save max curve/surface distance
            if dist_sq > max_dist_sq {
                max_dist_sq = dist_sq;
            }
        }

        // Not upstream (#16669): the samples above are clamped to the domains and see five
        // parameters; a span is accepted only once its UV images are certified within the
        // tolerance of the 3D span over the whole span, or a shorter step is taken.
        if !self.span_images_certified(k, &tsect, &next_tsp, step_size) {
            self.demote_singularity(next)?;
            return Ok(SpanAccuracy {
                found_good_point: false,
                deviation_found: Some(sqrt(max_dist_sq)),
                angle_found_rad,
            });
        }

        Ok(SpanAccuracy {
            found_good_point: true,
            deviation_found: Some(sqrt(max_dist_sq)),
            angle_found_rad,
        })
    }

    /// Not upstream (WR-697 addendum): whether the span
    /// from `a` to `b` passes the tests [`Self::test_span_accuracy`] makes of a traced
    /// span, without touching either point: the tangent turn within `this_ang_tol_rad`,
    /// and at the same five interior parameters the 3D Hermite span and the two UV
    /// Hermite spans mapped onto their surfaces within `this_approx_tol_3d` of each other.
    /// A span no longer than `100 * SM_EFF_ZERO` passes, as there.
    ///
    /// # Errors
    ///
    /// Those of the angle and the surface evaluations.
    pub(crate) fn span_keeps_accuracy(
        &self,
        k: &Kernel,
        a: &TsectPnt,
        b: &TsectPnt,
    ) -> Result<bool> {
        let step_size = b.curve_parameter - a.curve_parameter;
        // a span this short passes the sampled tests; on a sphere it is still certified
        // (#16669: a snapped seam point can be a whole period away in u)
        if step_size <= EFF_ZERO * 100.0 {
            return Ok(self.span_images_certified(k, a, b, step_size));
        }
        if a.crv_deriv().angle_between(b.crv_deriv())? > self.this_ang_tol_rad {
            return Ok(false);
        }
        let uv_crv0 = HermiteCurve::from_2d(
            a.uv_pos(SrfIndex::First),
            a.uv_deriv(SrfIndex::First) * step_size,
            b.uv_pos(SrfIndex::First),
            b.uv_deriv(SrfIndex::First) * step_size,
            2,
        );
        let uv_crv1 = HermiteCurve::from_2d(
            a.uv_pos(SrfIndex::Second),
            a.uv_deriv(SrfIndex::Second) * step_size,
            b.uv_pos(SrfIndex::Second),
            b.uv_deriv(SrfIndex::Second) * step_size,
            2,
        );
        let crv_3d = HermiteCurve::new(
            a.crv_pos(),
            a.crv_deriv() * step_size,
            b.crv_pos(),
            b.crv_deriv() * step_size,
            3,
        );
        let tol_sq = self.this_approx_tol_3d * self.this_approx_tol_3d;
        for i in 0..NUM_SPAN_TEST_POINTS {
            let param = (i as f64 + 1.0) / (NUM_SPAN_TEST_POINTS as f64 + 1.0);
            let uv3d0 = uv_crv0.evaluate_point(param);
            let uv3d1 = uv_crv1.evaluate_point(param);
            let uv0 = self.uv_domains[0].clamp_point(Point2::new(uv3d0.x, uv3d0.y));
            let uv1 = self.uv_domains[1].clamp_point(Point2::new(uv3d1.x, uv3d1.y));
            let pnt0 = self.surfaces[0].evaluate_point(k, uv0)?;
            let pnt1 = self.surfaces[1].evaluate_point(k, uv1)?;
            let crv_pnt = crv_3d.evaluate_point(param);
            let dist_sq = max3(
                pnt0.distance_squared(pnt1),
                pnt0.distance_squared(crv_pnt),
                pnt1.distance_squared(crv_pnt),
            );
            if dist_sq > tol_sq {
                return Ok(false);
            }
        }
        Ok(self.span_images_certified(k, a, b, step_size))
    }

    /// Not upstream (solidcore#3781): whether the 3D Hermite span from the crossing point `a`
    /// to the crossing point `b` stays within `this_approx_tol_3d` of the surfaces' crossing
    /// at the test parameters, where they cross at less than 30 degrees
    /// ([`STEEP_CROSSING_SIN`]). The crossing beside a point of the span is where the tangent
    /// planes at the images of the point meet, in the plane square to both.
    ///
    /// True with nothing measured for a span that is short ([`SHORT_SPAN_TOLERANCES`]) or
    /// ends in a point that is no plain crossing, and at a parameter where a surface has no
    /// normal.
    ///
    /// # Errors
    /// `Unported` and cancellation from the surfaces' evaluations.
    pub(super) fn span_near_crossing(
        &self,
        k: &Kernel,
        a: &TsectPnt,
        b: &TsectPnt,
    ) -> Result<bool> {
        let step_size = b.curve_parameter - a.curve_parameter;
        let crossing = |p: &TsectPnt| p.point_type == IntersectionPointType::Crossing;
        if step_size <= SHORT_SPAN_TOLERANCES * self.this_approx_tol_3d
            || !crossing(a)
            || !crossing(b)
            || [a, b]
                .into_iter()
                .all(|p| det::sin(p.tangent_plane_angle_rad).abs() > SKIPPED_CROSSING_SIN)
        {
            return Ok(true);
        }
        // (the derivatives the span is stored with)
        let speed = step_size;
        let uv_curves = [SrfIndex::First, SrfIndex::Second].map(|s| {
            HermiteCurve::from_2d(
                a.uv_pos(s),
                a.uv_deriv(s) * speed,
                b.uv_pos(s),
                b.uv_deriv(s) * speed,
                2,
            )
        });
        let crv_3d = HermiteCurve::new(
            a.crv_pos(),
            a.crv_deriv() * speed,
            b.crv_pos(),
            b.crv_deriv() * speed,
            3,
        );
        for i in 0..NUM_SPAN_TEST_POINTS {
            let param = (i as f64 + 1.0) / (NUM_SPAN_TEST_POINTS as f64 + 1.0);
            let on_curve = crv_3d.evaluate_point(param);
            // the tangent plane of each surface: its unit normal, and its height over the span
            let mut planes = [(Vec3::ZERO, 0.0); 2];
            for (((plane, surface), uv_curve), domain) in planes
                .iter_mut()
                .zip(self.surfaces)
                .zip(&uv_curves)
                .zip(&self.uv_domains)
            {
                let uv = uv_curve.evaluate_point(param);
                let uv = domain.clamp_point(Point2::new(uv.x, uv.y));
                let point = surface.evaluate_point(k, uv)?;
                let Some(normal) =
                    crate::error::ignored(surface.evaluate_normal(k, uv, Side::Left, Side::Left))?
                else {
                    return Ok(true);
                };
                *plane = (normal, normal.dot(point - on_curve));
            }
            let [(n0, h0), (n1, h1)] = planes;
            let along = n0.cross(n1);
            let sin = along.length();
            if !(sin < STEEP_CROSSING_SIN && sin > EFF_ZERO) {
                continue;
            }
            let to_crossing = (n1.cross(along) * h0 + along.cross(n0) * h1) / (sin * sin);
            let held = min2(1.0, sin / LEAST_CROSSING_SIN);
            if to_crossing.length() * held > self.this_approx_tol_3d {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Not upstream (#16669): whether, on each surface that is an analytic sphere, the UV
    /// Hermite span from `a` to `b` maps within `this_approx_tol_3d` of the 3D Hermite span
    /// at every parameter, certified ([`sphere_span::sphere_span_image`]); other surface
    /// kinds keep the sampled test alone. The spans are those [`Self::test_span_accuracy`]
    /// builds, their derivatives scaled by `step_size`.
    pub(super) fn span_images_certified(
        &self,
        k: &Kernel,
        a: &TsectPnt,
        b: &TsectPnt,
        step_size: f64,
    ) -> bool {
        let lift = |p: Point2| Vec3::new(p.x, p.y, 0.0);
        let lift_d = |d: Vec2| Vec3::new(d.x * step_size, d.y * step_size, 0.0);
        let xyz = [
            a.crv_pos(),
            a.crv_deriv() * step_size,
            b.crv_pos(),
            b.crv_deriv() * step_size,
        ];
        [SrfIndex::First, SrfIndex::Second]
            .into_iter()
            .zip(self.surfaces)
            .all(|(srf, surface)| {
                let uv = [
                    lift(a.uv_pos(srf)),
                    lift_d(a.uv_deriv(srf)),
                    lift(b.uv_pos(srf)),
                    lift_d(b.uv_deriv(srf)),
                ];
                !matches!(
                    sphere_span::sphere_span_image_kept(
                        k,
                        surface,
                        uv,
                        xyz,
                        self.this_approx_tol_3d
                    ),
                    sphere_span::SpanImage::NotCertified(_)
                )
            })
    }

    /// A rejected span: a singular point becomes a crossing point.
    fn demote_singularity(&mut self, id: TsectId) -> Result<()> {
        let p = self.point_mut(id)?;
        if p.point_type == IntersectionPointType::Singularity {
            p.point_type = IntersectionPointType::Crossing;
        }
        Ok(())
    }

    // ---- point lists ----------------------------------------------------------------------------

    /// Appends point `id` to the curve points (`AddPointToCurve`).
    pub fn add_point_to_curve(&mut self, id: TsectId) -> Result<()> {
        self.check_linkable(id)?;
        self.curve_points.push(id);
        Ok(())
    }

    /// Adds point `id` to the start points unless it duplicates one
    /// (`AddStartPoint`): same UV points on both surfaces (squared distances below
    /// `SM_EFF_ZERO_SQ`); a bounded/exact pair (one bounded, one not, within
    /// `2 * this_approx_tol_3d` in 3D, a tenth of the natural domains in UV, and with
    /// curve tangents closer than a curvature-scaled angle), where the bounded one is
    /// dropped; or UV points within `SM_EFF_ZERO` (squared) whose surface points are
    /// within `this_approx_tol_3d`. Crossing points are appended, others prepended.
    pub fn add_start_point(&mut self, k: &Kernel, id: TsectId) -> Result<()> {
        self.check_linkable(id)?;
        let start = self.point(id)?.clone();
        let mut found_match = false;

        // Is rStartTSP a bounded intersection
        let scaled_zero = EFF_ZERO * 100.0 * (1.0 + start.srf_pos(SrfIndex::First).max_dimension());
        let bounded_start = start.is_bounded_start(scaled_zero);

        // fix (WR-76, #392): keep one start point per tangent cluster, the
        // tangent-curve point with the smallest deviation
        if start.point_type.is_tangent_type() {
            for i in 0..self.start_points.len() {
                let Some(&tid) = self.start_points.get(i) else {
                    break;
                };
                let target = self.point(tid)?.clone();
                if !self.is_same_tangent_cluster(k, &start, &target, false)? {
                    continue;
                }
                if tangent_start_rank(&start) < tangent_start_rank(&target) {
                    // the new point is the better representative: it takes the
                    // target's place, keeping the target's direction. The sign of
                    // a tangent sample's direction depends only on the boundary
                    // that produced it, and `TestPoint` snaps a trace onto a start
                    // point whose direction opposes the trace: flipping it with
                    // the representative would let a trace from the contact band's
                    // edge stop on the cluster after one step, short of the
                    // contact curve, and the cluster would then go with that stub.
                    if start.crv_deriv().dot(target.crv_deriv()) < 0.0 {
                        let p = self.point_mut(id)?;
                        p.curve_pv[1] = -p.curve_pv[1];
                        for uv in &mut p.uv_curve_pv {
                            uv[1] = -uv[1];
                        }
                    }
                    if let Some(slot) = self.start_points.get_mut(i) {
                        *slot = id;
                    }
                }
                return Ok(());
            }
        }

        // check every StartPoint for a match to input point
        for &tid in &self.start_points {
            let tsp = self.point(tid)?;
            let bounded_target = tsp.is_bounded_start(scaled_zero);

            // get UVDist to TargetPoint on both surfaces
            let dist_uv1_sq = start
                .uv_pos(SrfIndex::First)
                .distance_squared(tsp.uv_pos(SrfIndex::First));
            let dist_uv2_sq = start
                .uv_pos(SrfIndex::Second)
                .distance_squared(tsp.uv_pos(SrfIndex::Second));

            // when UVDists for both Surfs are zero
            if dist_uv1_sq < EFF_ZERO_SQ && dist_uv2_sq < EFF_ZERO_SQ {
                found_match = true;
                break;
            }

            // Look for Exact/bounded intersection start point pairs
            if bounded_start != bounded_target
                && start
                    .srf_pos(SrfIndex::First)
                    .distance(tsp.srf_pos(SrfIndex::First))
                    < 2.0 * self.this_approx_tol_3d
                && start
                    .srf_pos(SrfIndex::Second)
                    .distance(tsp.srf_pos(SrfIndex::Second))
                    < 2.0 * self.this_approx_tol_3d
            {
                // get UV distances
                let uv_tol1 = self.surfaces[0]
                    .natural_uv_domain_with_nurb(k)?
                    .max_dimension()
                    / 10.0;
                let uv_tol2 = self.surfaces[1]
                    .natural_uv_domain_with_nurb(k)?
                    .max_dimension()
                    / 10.0;

                // UV Points must be close enough
                if start
                    .uv_pos(SrfIndex::First)
                    .distance(tsp.uv_pos(SrfIndex::First))
                    < uv_tol1
                    && start
                        .uv_pos(SrfIndex::Second)
                        .distance(tsp.uv_pos(SrfIndex::Second))
                        < uv_tol2
                {
                    // get XSectCurve tangent directions and a tangent angle tolerance value
                    let curvature0 = or_keep(
                        evaluate_normal_section(
                            &start.surface_pv[0],
                            Vec3::from(start.uv_deriv(SrfIndex::First)),
                        ),
                        0.0,
                    )?;
                    let curvature1 = or_keep(
                        evaluate_normal_section(
                            &start.surface_pv[1],
                            Vec3::from(start.uv_deriv(SrfIndex::Second)),
                        ),
                        0.0,
                    )?;
                    let curvature = max2(curvature0.abs(), curvature1.abs());
                    let c_radius = if is_zero(curvature) {
                        100.0 * self.this_approx_tol_3d
                    } else {
                        min2(1.0 / curvature, 100.0 * self.this_approx_tol_3d)
                    };
                    let ang_tol_rad = 0.01 + det::atan2(self.this_approx_tol_3d, c_radius);

                    // status ignored upstream (a zero tangent gives an angle of 0); fork
                    // bcc6f01: an angle that cannot be computed does not meet the test.
                    // When tangent angles are the same - these are an exact/bounded
                    // startPoint pair: keep the exact one. (Upstream "replaces" the
                    // bounded target by assigning a local pointer only, so either way
                    // the candidate is not added.)
                    let ang = start.crv_deriv().angle_between(tsp.crv_deriv());
                    if ang.is_ok_and(|ang_between_rad| ang_between_rad < ang_tol_rad) {
                        found_match = true;
                        break;
                    }
                }
            }

            // when UVDists for both Surfs are small
            if dist_uv1_sq < EFF_ZERO && dist_uv2_sq < EFF_ZERO {
                // get TargetPoint 3d position
                let p1 = self.surfaces[0].evaluate_point(k, tsp.uv_pos(SrfIndex::First))?;
                let p2 = self.surfaces[1].evaluate_point(k, tsp.uv_pos(SrfIndex::Second))?;

                // CurrentPoint surf/surf distance is less than tolerance
                if p1.distance(p2) < self.this_approx_tol_3d {
                    found_match = true;
                    break;
                }
            }
        }

        // add Point to m_vStartPoints list
        if !found_match {
            // put crossing points in front of tangent, coincident, and singular points
            if start.point_type == IntersectionPointType::Crossing {
                self.start_points.push(id);
            } else {
                self.start_points.insert(0, id);
            }
        }
        Ok(())
    }

    /// True when two tangent-type boundary start points are two samples of one
    /// tangential contact crossing a boundary, not two intersection branches
    /// (`IsSameTangentCluster`, fix WR-76, #392; the SolidCraft fork's
    /// tangency-labs/smlib@0ce09f2): they lie on a common boundary side of both
    /// surfaces, within `10 sqrt(this_approx_tol_3d (1 + size))` of each other, and
    /// the surfaces stay within `this_approx_tol_3d` of each other at three points of
    /// the boundary between them. `any_type_a` lets `a` be of any type (a traced
    /// curve's end).
    ///
    /// # Errors
    ///
    /// [`SolidError::Unported`] from the surface evaluations; other failures read as
    /// `false`, as the fork ignores their statuses.
    pub fn is_same_tangent_cluster(
        &self,
        k: &Kernel,
        a: &TsectPnt,
        b: &TsectPnt,
        any_type_a: bool,
    ) -> Result<bool> {
        if (!a.point_type.is_tangent_type() && !any_type_a) || !b.point_type.is_tangent_type() {
            return Ok(false);
        }
        // both on a common boundary side of each surface
        for srf in [SrfIndex::First, SrfIndex::Second] {
            let same_u = a.u_param_type(srf) != ExtentPointType::Inside
                && a.u_param_type(srf) == b.u_param_type(srf)
                && (a.uv_pos(srf).x - b.uv_pos(srf).x).abs() < EFF_ZERO_SQRT;
            let same_v = a.v_param_type(srf) != ExtentPointType::Inside
                && a.v_param_type(srf) == b.v_param_type(srf)
                && (a.uv_pos(srf).y - b.uv_pos(srf).y).abs() < EFF_ZERO_SQRT;
            if !same_u && !same_v {
                return Ok(false);
            }
        }
        // near each other: a contact of order n smears the boundary solution over
        // ~ tol^(1/n); stay within a few sqrt(tol) (order 2) of each other
        let size = 1.0 + a.srf_pos(SrfIndex::First).max_dimension();
        let radius = 10.0 * sqrt(self.this_approx_tol_3d * size);
        if a.srf_pos(SrfIndex::First)
            .distance(b.srf_pos(SrfIndex::First))
            > radius
        {
            return Ok(false);
        }
        // the surfaces stay within tolerance along the boundary in between
        let dom1 = self.uv_domains[1];
        for i in 1..4 {
            let t = 0.25 * f64::from(i);
            let uv0 = a.uv_pos(SrfIndex::First)
                + t * (b.uv_pos(SrfIndex::First) - a.uv_pos(SrfIndex::First));
            let uv1 = a.uv_pos(SrfIndex::Second)
                + t * (b.uv_pos(SrfIndex::Second) - a.uv_pos(SrfIndex::Second));
            let Some(p0) = crate::error::ignored(self.surfaces[0].evaluate_point(k, uv0))? else {
                return Ok(false);
            };
            let opts = crate::surface::surface::p5::DropPointOptions {
                guess_uv: Some(uv1),
                ..Default::default()
            };
            let dropped = crate::error::ignored(
                self.surfaces[1]
                    .drop_point::<crate::surface::surface::p4::NoObject>(k, p0, &dom1, &opts),
            )?;
            match dropped {
                Some(d) if d.success && d.gap <= self.this_approx_tol_3d => {}
                _ => return Ok(false),
            }
        }
        Ok(true)
    }

    /// Removes the start points in a tangent cluster
    /// ([`SurfaceIntersector::is_same_tangent_cluster`], the end of any type) with the
    /// first or the last curve point, when those differ: the trace reaches the
    /// boundary within tolerance but not necessarily at the cluster's representative
    /// start point, which would otherwise be traced again from that end (the
    /// SolidCraft fork's `DoIntersection` block before `FlushCurve`, fix
    /// WR-76, #392; tangency-labs/smlib@0ce09f2).
    ///
    /// # Errors
    ///
    /// As [`SurfaceIntersector::is_same_tangent_cluster`].
    pub(crate) fn remove_end_tangent_clusters(&mut self, k: &Kernel) -> Result<()> {
        let (Some(&first), Some(&last)) = (self.curve_points.first(), self.curve_points.last())
        else {
            return Ok(());
        };
        if first == last {
            return Ok(());
        }
        for end in [first, last] {
            let end = self.point(end)?.clone();
            let left = self.start_points.clone();
            for q in left {
                let candidate = self.point(q)?.clone();
                if self.is_same_tangent_cluster(k, &end, &candidate, true)? {
                    self.start_points.retain(|&id| id != q);
                }
            }
        }
        Ok(())
    }

    /// Appends point `id` to the through points unless its UV points match one's
    /// (squared distances below `SM_EFF_ZERO_SQ`) (`AddThroughPoint`).
    pub fn add_through_point(&mut self, id: TsectId) -> Result<()> {
        self.check_linkable(id)?;
        let through = self.point(id)?;
        let mut found_match = false;
        for &tid in &self.through_points {
            let tsp = self.point(tid)?;
            let dist_uv1_sq = through
                .uv_pos(SrfIndex::First)
                .distance_squared(tsp.uv_pos(SrfIndex::First));
            let dist_uv2_sq = through
                .uv_pos(SrfIndex::Second)
                .distance_squared(tsp.uv_pos(SrfIndex::Second));
            if dist_uv1_sq < EFF_ZERO_SQ && dist_uv2_sq < EFF_ZERO_SQ {
                found_match = true;
                break;
            }
        }
        if !found_match {
            self.through_points.push(id);
        }
        Ok(())
    }

    /// Reverses the traced curve (`ReverseCurveDirection`): negates every point's
    /// curve and UV tangents, re-parameterises so the old end is `0` (same range),
    /// and reverses the curve point order. An empty curve is the caller's
    /// [`IntersectFailure::NoCurveToReverse`] (`SM_ERR_NULL_POINTER`).
    ///
    /// Not upstream (#18488): the mark [`TsectPnt::corner`] moves to the other point of its
    /// corner, which comes second in the reversed order.
    pub fn reverse_curve_direction(&mut self) -> Result<()> {
        if self.curve_points.is_empty() {
            return Err(SolidError::intersect(
                OP_REVERSE,
                IntersectFailure::NoCurveToReverse,
            ));
        }
        let pnts = core::mem::take(&mut self.curve_points);
        let corners = pnts
            .iter()
            .map(|&id| self.point(id).map(|p| p.corner))
            .collect::<Result<Vec<_>>>()?;

        let mut curr_param = 0.0;
        for i in (1..=pnts.len()).rev() {
            let id = *pnts.get(i - 1).ok_or_else(bad_id)?;
            let before = if i > 1 {
                let bid = *pnts.get(i - 2).ok_or_else(bad_id)?;
                Some(self.point(bid)?.curve_parameter)
            } else {
                None
            };
            let p = self.point_mut(id)?;

            // negate the tangent directions
            p.curve_pv[1] = -p.curve_pv[1];
            p.uv_curve_pv[0][1] = -p.uv_curve_pv[0][1];
            p.uv_curve_pv[1][1] = -p.uv_curve_pv[1][1];
            // the corner's second point is now the one that came before it
            p.corner = corners.get(i).copied().unwrap_or(false);

            // change parameters so that old end is parameter = 0
            let delta_param = before.map_or(0.0, |b| p.curve_parameter - b);
            p.curve_parameter = curr_param;
            curr_param += delta_param;
            self.curve_points.push(id);
        }
        Ok(())
    }

    // ---- point predicates ---------------------------------------------------------------------

    /// True when `point` lies on one of `curves_3d` (skipping index `skip`)
    /// (`IsPointOnCurve`): a degenerate curve (`IsDegenerate()`, tolerance
    /// `SM_EFF_ZERO`) within `4 * this_approx_tol_3d` of its start; another within
    /// `this_approx_tol_3d` of its drop point (`DropPoint`, `SM_SO_INTERSECT` with
    /// `10 * this_approx_tol_3d`), or within ten times that when the surfaces do not
    /// diverge between the point and the curve point. Not upstream (#18488): the drop
    /// within `this_approx_tol_3d` is asked for first at that tolerance, since the one at
    /// ten times it need not answer with the nearest curve point.
    ///
    /// A failing `EvaluatePoint` (`:7376`) or `DropPoint` (`:7391`) status propagates
    /// as `Err(...)` (`WR-52`); upstream maps it to `TRUE` (`SER` inside `SmBoolean`).
    pub fn is_point_on_curve(
        &self,
        k: &Kernel,
        point: Point3,
        curves_3d: &[Curve],
        skip: Option<usize>,
    ) -> Result<bool> {
        self.is_point_on_curve_cached(k, point, curves_3d, skip, &mut DropPointCaches::default())
    }

    /// [`SurfaceIntersector::is_point_on_curve`] keeping the caches of the curves'
    /// drops in `caches` across calls: slot `i` belongs to `curves_3d[i]`, which must
    /// not change while the slots are used (curves may be appended).
    ///
    /// # Errors
    ///
    /// As [`SurfaceIntersector::is_point_on_curve`].
    pub(crate) fn is_point_on_curve_cached(
        &self,
        k: &Kernel,
        point: Point3,
        curves_3d: &[Curve],
        skip: Option<usize>,
        caches: &mut DropPointCaches,
    ) -> Result<bool> {
        for (jj, curve) in curves_3d.iter().enumerate() {
            // when given an optional skip index - skip it
            if skip == Some(jj) {
                continue;
            }

            // if the curve is degenerate (can be treated as a single point)
            if curve.is_degenerate(k, EFF_ZERO, None)? {
                let ivl = curve.natural_interval();
                let crv_pnt = curve.evaluate_point(k, ivl.min())?;
                if crv_pnt.distance(point) < self.this_approx_tol_3d * 4.0 {
                    return Ok(true);
                }
            } else {
                let ivl = curve.natural_interval();

                // Not upstream (#18488): a curve point within the tolerance, asked for at
                // the tolerance. The drop at ten times it answers with the first curve
                // point it finds within that, not the nearest: beside a sharp corner of a
                // curve (a C0 knot line it crosses) that can be a point on the other branch
                // while the point lies on this one
                let near = curve.drop_point_in(
                    k,
                    &ivl,
                    point,
                    None,
                    self.this_approx_tol_3d,
                    None,
                    SolverOperation::Intersect,
                    caches,
                    jj,
                )?;
                if near.success && near.distance < self.this_approx_tol_3d {
                    return Ok(true);
                }

                // Find a point on curve to test point within 10*tolerance.
                let drop = curve.drop_point_in(
                    k,
                    &ivl,
                    point,
                    None,
                    self.this_approx_tol_3d * 10.0,
                    None,
                    SolverOperation::Intersect,
                    caches,
                    jj,
                )?;
                let (success, crv_param, dist) = (drop.success, drop.parameter, drop.distance);

                // If the point is within tolerance, it's on the curve.
                if success && dist < self.this_approx_tol_3d {
                    return Ok(true);
                }

                // If within 10x tol, then check whether the surfaces diverge in
                // between (two separate intersection curves).
                if success
                    && dist < self.this_approx_tol_3d * 10.0
                    // fork bcc6f01: each drop (its status and its bOk) and evaluation must
                    // succeed; without all the points there is no evidence that the point
                    // lies on this curve.
                    && self.is_point_on_curve_gap_checked(k, curve, point, crv_param)?
                        == Some(true)
                {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    /// The mid-gap test of [`SurfaceIntersector::is_point_on_curve`] as the fork runs it
    /// (tangency-labs/smlib bcc6f01, `IsPointOnCurve`): `None` when a drop fails (its
    /// status or its `bOk`) or a point cannot be evaluated, so there is no evidence;
    /// otherwise whether the surfaces stay together between `point` and the curve
    /// point at `crv_param`. Unported callees still propagate.
    fn is_point_on_curve_gap_checked(
        &self,
        k: &Kernel,
        curve: &Curve,
        point: Point3,
        crv_param: f64,
    ) -> Result<Option<bool>> {
        let srf1 = self.surfaces[0];
        let srf2 = self.surfaces[1];
        let dom1 = srf1.natural_uv_domain_with_nurb(k)?;
        let dom2 = srf2.natural_uv_domain_with_nurb(k)?;
        let drop = |srf: &Surface, p: Point3, dom: &Extent2d, guess: Option<Point2>| {
            let opts = crate::surface::surface::p5::DropPointOptions {
                guess_uv: guess,
                ..Default::default()
            };
            crate::error::ignored(
                srf.drop_point::<crate::surface::surface::p4::NoObject>(k, p, dom, &opts),
            )
            .map(|d| d.filter(|d| d.success).map(|d| (d.result_uv, d.gap)))
        };
        let Some((int_pt_uv1, int_pt_gap1)) = drop(srf1, point, &dom1, None)? else {
            return Ok(None);
        };
        let Some((int_pt_uv2, int_pt_gap2)) = drop(srf2, point, &dom2, None)? else {
            return Ok(None);
        };
        let Some(crv_pt) = crate::error::ignored(curve.evaluate_point(k, crv_param))? else {
            return Ok(None);
        };
        let Some((crv_pt_uv1, crv_pt_gap1)) = drop(srf1, crv_pt, &dom1, Some(int_pt_uv1))? else {
            return Ok(None);
        };
        let Some((crv_pt_uv2, crv_pt_gap2)) = drop(srf2, crv_pt, &dom2, Some(int_pt_uv2))? else {
            return Ok(None);
        };
        let mid_pt_uv1 = (int_pt_uv1 + crv_pt_uv1) / 2.0;
        let mid_pt_uv2 = (int_pt_uv2 + crv_pt_uv2) / 2.0;
        let Some(mid_srf1) = crate::error::ignored(srf1.evaluate_point(k, mid_pt_uv1))? else {
            return Ok(None);
        };
        let Some(mid_srf2) = crate::error::ignored(srf2.evaluate_point(k, mid_pt_uv2))? else {
            return Ok(None);
        };
        let gap_mid = mid_srf1.distance(mid_srf2);
        Ok(Some(
            gap_mid < (int_pt_gap1 + int_pt_gap2) + (crv_pt_gap1 + crv_pt_gap2),
        ))
    }

    /// True when both surface points of `point` are closer than `this_approx_tol_3d`
    /// to those of a start point in `start_points` (skipping position `skip`)
    /// (`IsPointOnStartPoint`).
    ///
    /// The distances themselves are compared with the tolerance (WR-51). Upstream
    /// compares the squared distance with the tolerance, whose radius is `sqrt(tol)`:
    /// far wider than the tolerance below 1 and narrower above it.
    pub fn is_point_on_start_point(
        &self,
        point: &TsectPnt,
        start_points: &[TsectId],
        skip: Option<usize>,
    ) -> Result<bool> {
        let tol = self.this_approx_tol_3d;
        let test_pt0 = point.srf_pos(SrfIndex::First);
        let test_pt1 = point.srf_pos(SrfIndex::Second);
        for (jj, &id) in start_points.iter().enumerate() {
            if skip == Some(jj) {
                continue;
            }
            let sp = self.point(id)?;
            if sp.srf_pos(SrfIndex::First).distance(test_pt0) < tol
                && sp.srf_pos(SrfIndex::Second).distance(test_pt1) < tol
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    // ---- fillet laws ---------------------------------------------------------------------------

    /// The UV points of the offset surface / offset surface / plane intersection near
    /// `uv0`, `uv1` for the fillet radius of `law` at `parameter`
    /// (`EvaluateLawPoint`). Both surfaces must be offset surfaces; their offsets are
    /// set to the radius times `surface_orientations`.
    ///
    /// `law` is `const` upstream, but its evaluation caches a B-spline law's extension
    /// through a `const` cast; here it is `&mut`.
    ///
    /// # Errors
    ///
    /// Those of [`FilletLaw::evaluate`] (`SM_ERR` for the base `SmFilletLaw`);
    /// `SM_ERR_NULL_POINTER` for a surface that is not an offset surface (a `NULL`
    /// dereference upstream); those of `LocalPlaneSurfaceIntersect`; `SM_ERR` when it
    /// finds no answer.
    pub fn evaluate_law_point(
        &self,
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
    ) -> Result<[Point2; 2]> {
        // get fillet radius and its derivatives at a point along a fillet edge
        let offsets = law.evaluate(parameter, point_curve_interval, law_orient)?;

        // set Offset Surface Offset signed distances
        let [o0, o1] = surface_orientations;
        set_offset_distance(self.surfaces[0], 0, offsets[0] * o0)?;
        set_offset_distance(self.surfaces[1], 1, offsets[0] * o1)?;

        // do surf/surf/plane intersection
        let (found_answer, sol) = surface_local_plane_surface_intersect(
            k,
            self.surfaces[0],
            &self.uv_domains[0],
            self.surfaces[1],
            &self.uv_domains[1],
            self.this_approx_tol_3d,
            uv0,
            uv1,
            plane_origin,
            plane_normal,
        )?;
        if !found_answer {
            return Err(SolidError::intersect(
                OP_LAW,
                IntersectFailure::NoIntersection,
            ));
        }

        let [s0, s1, s2, s3] = sol;
        Ok([
            self.uv_domains[0].clamp_point(Point2::new(s0, s1)),
            self.uv_domains[1].clamp_point(Point2::new(s2, s3)),
        ])
    }
}

// ---- file-static helpers ---------------------------------------------------------------------

/// The fractions of the UV curves' intervals at which [`compute_curve_type`] may judge
/// the curve, in the order tried: the mid parameter (upstream's only one), then the
/// quarters, eighths and sixteenths of the interval, each level from the middle out.
const CURVE_TYPE_FRACTIONS: [f64; 15] = [
    0.5, 0.25, 0.75, 0.375, 0.625, 0.125, 0.875, 0.4375, 0.5625, 0.3125, 0.6875, 0.1875, 0.8125,
    0.0625, 0.9375,
];

/// The kind of the intersection curve with UV curves `uv_curve1` on `surface1` and
/// `uv_curve2` on `surface2` (`sm_ComputeCurveType`): crossing unless the normals are
/// parallel within `1e-4`, then tangent, or coincident when the principal curvatures
/// (signed by the normals' sense) agree.
///
/// The curve is judged at its mid parameters, as upstream, when everything the label
/// needs evaluates there: both UV points and both surface normals, and where the normals
/// are parallel both surfaces' principal curvatures. Where something does not (#21636:
/// the curve's middle lies on a singular point of a surface, such as a patch collapsed
/// to a point, where the curvatures are undefined, or a UV curve or a normal fails to
/// evaluate there) the curve is judged at the first fraction of [`CURVE_TYPE_FRACTIONS`]
/// where it does: the label is a property of the whole curve, and one point where the
/// surfaces have no normal or curvature says nothing about the others. A normal
/// "evaluates" when its evaluator succeeds with a vector of unit length:
/// `SmSurface::EvaluateNormal` reports a point where every one of its tricks fails as
/// the zero vector, not as a failure, and the zero vector is perpendicular to everything.
///
/// When no fraction decides:
/// - a curve with parallel normals at some fraction but curvatures at none is
///   [`TsectCurveType::Tangent`]: the normals show the tangency (upstream's "at least
///   TAN"), nothing shows the coincidence;
/// - a curve with both normals at no fraction (no point of the curve shows how the
///   surfaces meet) stays [`TsectCurveType::Crossing`], the type it starts with
///   (upstream and the fork's bcc6f01). It is the label that claims no contact: the
///   traced-curve output (`p3`) keeps the curve as an ordinary intersection edge (it
///   keeps `check_for_interior_curves` set, the singular-point splits of crossing curves
///   apply to it, and it passes the probation of low-angle loops in
///   `adv_surface_intersector`, which drops tangent and coincident ones), and nothing
///   measured could justify dropping it.
///
/// Neither case is a refusal: that would turn valid input into one (#21636).
///
/// # Errors
///
/// [`SolidError::Unported`] and [`SolidError::Cancelled`] (never read as a missing
/// point, normal or curvature, [`crate::error::ignored`]).
pub fn compute_curve_type(
    k: &Kernel,
    surface1: &Surface,
    surface2: &Surface,
    uv_curve1: &Curve,
    uv_curve2: &Curve,
) -> Result<TsectCurveType> {
    let ivl1 = uv_curve1.natural_interval();
    let ivl2 = uv_curve2.natural_interval();
    // parallel normals were seen where the curvatures did not evaluate
    let mut tangent = false;
    for fraction in CURVE_TYPE_FRACTIONS {
        let Some((uv1, uv2, norm1, norm2)) = curve_type_normals(
            k,
            surface1,
            surface2,
            uv_curve1.evaluate_point(k, ivl1.evaluate(fraction)),
            uv_curve2.evaluate_point(k, ivl2.evaluate(fraction)),
        )?
        else {
            continue;
        };
        match classify_curve_type(k, surface1, surface2, uv1, uv2, norm1, norm2)? {
            Some(kind) => return Ok(kind),
            None => tangent = true,
        }
    }
    Ok(if tangent {
        TsectCurveType::Tangent
    } else {
        TsectCurveType::Crossing
    })
}

/// The UV points and unit normals of [`compute_curve_type`] at one curve parameter, from
/// the UV curves' point evaluations there: `None` when a point or a normal does not
/// evaluate (a failed evaluation, or a normal that is not of unit length).
/// [`SolidError::Unported`] and [`SolidError::Cancelled`] propagate
/// ([`crate::error::ignored`]).
fn curve_type_normals(
    k: &Kernel,
    surface1: &Surface,
    surface2: &Surface,
    p1: Result<Point3>,
    p2: Result<Point3>,
) -> Result<Option<(Point2, Point2, Vec3, Vec3)>> {
    let (Some(p1), Some(p2)) = (crate::error::ignored(p1)?, crate::error::ignored(p2)?) else {
        return Ok(None);
    };
    let uv1 = Point2::new(p1.x, p1.y);
    let uv2 = Point2::new(p2.x, p2.y);
    let (Some(norm1), Some(norm2)) = (
        crate::error::ignored(surface_evaluate_normal(k, surface1, uv1))?,
        crate::error::ignored(surface_evaluate_normal(k, surface2, uv2))?,
    ) else {
        return Ok(None);
    };
    let unit = |n: Vec3| {
        let len = n.length();
        len.is_finite() && len > 0.5
    };
    Ok((unit(norm1) && unit(norm2)).then_some((uv1, uv2, norm1, norm2)))
}

/// The [`compute_curve_type`] label from the unit normals `norm1` and `norm2` of the
/// surfaces at `uv1` and `uv2` (the body of `sm_ComputeCurveType` after its
/// evaluations): `None` when the normals are parallel and a surface's principal
/// curvatures do not evaluate there (a singular point).
fn classify_curve_type(
    k: &Kernel,
    surface1: &Surface,
    surface2: &Surface,
    uv1: Point2,
    uv2: Point2,
    norm1: Vec3,
    norm2: Vec3,
) -> Result<Option<TsectCurveType>> {
    let mut ret = TsectCurveType::Crossing;
    let mut sign = 1.0;
    let dot = norm1.dot(norm2);
    if dot < 0.0 {
        sign = -1.0;
    }

    let limit = 0.0001; // was SM_EFF_ZERO_SQRT [B162]

    // Test to see if normals coincide
    if dot.abs() > 1.0 - limit {
        // We're at least TAN.
        ret = TsectCurveType::Tangent;
        let (Some(g1), Some(g2)) = (
            unless_singular(surface_evaluate_geometric(k, surface1, uv1))?,
            unless_singular(surface_evaluate_geometric(k, surface2, uv2))?,
        ) else {
            return Ok(None);
        };
        let (prin_cur11, prin_cur12, prin_kv11) = (g1.k1, g1.k2, g1.kv1);
        let (prin_cur21, prin_cur22, prin_kv21, prin_kv22) = (g2.k1, g2.k2, g2.kv1, g2.kv2);

        // First check to see if we have coincident umbilical points
        let scale = 1.0 + prin_cur11.abs();
        if (prin_cur11 - prin_cur12).abs() < limit * scale {
            // Surf1 is umbilical. If Surf2 is not umbilical, return TAN.
            if (prin_cur21 - prin_cur22).abs() > limit * scale {
                return Ok(Some(ret));
            }
            // Surf2 is also umbilical.  If radii of curvatures are equal, then COINC.
            if (prin_cur11 - sign * prin_cur21).abs() > limit * scale {
                return Ok(Some(ret));
            }
            return Ok(Some(TsectCurveType::Coincident));
        }
        // Here, Srf1 is not umbilical. If Srf2 is umbilical, just quit now.
        if (prin_cur21 - prin_cur22).abs() < limit * scale {
            return Ok(Some(ret));
        }

        // Now check to see if we have curvature vectors and magnitudes which are
        // equivalent.
        if prin_kv11.dot(prin_kv21).abs() > 1.0 - limit {
            // First prin crv vectors line up.  Compare the appropriate curvatures.
            if (prin_cur11 - sign * prin_cur21).abs() > limit * scale {
                return Ok(Some(ret));
            }
            let scale2 = 1.0 + prin_cur12.abs();
            if (prin_cur12 - sign * prin_cur22).abs() > limit * scale2 {
                return Ok(Some(ret));
            }
            ret = TsectCurveType::Coincident;
        }
        if prin_kv11.dot(prin_kv22).abs() > 1.0 - limit {
            // First prin crv vector of Surf1 lines up with 2nd prin crv vector
            // of Surf2.  Compare the appropriate curvatures.
            if (prin_cur11 - sign * prin_cur22).abs() > limit * scale {
                return Ok(Some(ret));
            }
            let scale2 = 1.0 + prin_cur12.abs();
            if (prin_cur12 - sign * prin_cur21).abs() > limit * scale2 {
                return Ok(Some(ret));
            }
            ret = TsectCurveType::Coincident;
        }
    }
    Ok(Some(ret))
}

/// True when `point_to_test` lies on the traced curve span from `prev` to `next`
/// (`sm_IsPointOnCurve`): the tolerance is widened by `1 / tan(angle / 2)` of the
/// larger surface angle (at most 1000 times); the point must pass box tests in 3D
/// and in both UV spaces, then drop onto the Hermite span within the tolerance with
/// a tangent pointing back along it, or onto its interior within half the chord's
/// largest coordinate.
///
/// A failing Hermite `LocalPointSolve` (`:4195`) status propagates as `Err(...)`
/// (`WR-52`); upstream maps it to `TRUE` (`SER` inside `SmBoolean`).
pub fn is_point_on_tsect_curve(
    k: &Kernel,
    point_to_test: &TsectPnt,
    prev: &TsectPnt,
    next: &TsectPnt,
    approx_tol_3d: f64,
) -> Result<bool> {
    Ok(foot_on_tsect_curve(k, point_to_test, prev, next, approx_tol_3d)?.is_some())
}

/// The foot of `point_to_test` on the traced curve span from `prev` to `next` and its distance
/// from it, where [`is_point_on_tsect_curve`] holds; `None` where it does not.
///
/// # Errors
///
/// As [`is_point_on_tsect_curve`].
pub(super) fn foot_on_tsect_curve(
    k: &Kernel,
    point_to_test: &TsectPnt,
    prev: &TsectPnt,
    next: &TsectPnt,
    approx_tol_3d: f64,
) -> Result<Option<(Point3, f64)>> {
    let mut tol = approx_tol_3d;

    // get max surfNorm/surfNorm angle at XSectCurve Segment endPoints
    let ang = max2(prev.tangent_plane_angle_rad, next.tangent_plane_angle_rad);

    // when the angle is not exactly zero (tangent xSectCurve Segment)
    if ang > 0.0 {
        let mut tan = det::tan(ang / 2.0);
        if tan < 0.001 {
            tan = 0.001;
        }
        tol /= tan;
    }

    // Get xSect Segment domain interval.
    let delta_t = next.curve_parameter - prev.curve_parameter;

    // Build 3d hermite curve from PrevTSP to NextTSP.
    let p1 = prev.crv_pos();
    let p2 = next.crv_pos();
    let herm_3d = HermiteCurve::new(
        p1,
        prev.crv_deriv() * delta_t,
        p2,
        next.crv_deriv() * delta_t,
        3,
    );

    // Get rough distance between PrevTSP and NextTSP.
    let length = (p2 - p1).max_dimension();

    // let s3DBox = bounding box for hermite curve
    let mut box_3d = Extent3d::new();
    let hermite_domain = herm_3d.natural_interval();
    herm_3d.calculate_bounding_box(Some(&mut box_3d), None, None)?;

    // let sPntBox = HalfSize+Tol Sized box centered on the crPointToTest
    let mut pnt_box = Extent3d::from_point(point_to_test.crv_pos());
    pnt_box.expand_absolute(tol * 2.0 + length / 4.0);

    // Not on curve if the bounding box tests fails.
    if box_3d.are_disjoint(&pnt_box, 0.0) {
        return Ok(None);
    }

    // Do bounding-box checks in the uv-space of both surfaces.
    for srf in [SrfIndex::First, SrfIndex::Second] {
        let herm_uv = HermiteCurve::from_2d(
            prev.uv_pos(srf),
            prev.uv_deriv(srf) * delta_t,
            next.uv_pos(srf),
            next.uv_deriv(srf) * delta_t,
            2,
        );

        let mut uv_box = Extent3d::new();
        herm_uv.calculate_bounding_box(Some(&mut uv_box), None, None)?;

        // Expand u and v separately (zero-length domains by a hundredth of the
        // diagonal).
        let diag = uv_box.size().length();

        let mut temp = uv_box.u_interval();
        let mut len = temp.length();
        if len < diag / 100.0 {
            len = diag / 100.0;
        }
        temp.expand_absolute(len);
        uv_box.set_u_interval(&temp);

        let mut temp = uv_box.v_interval();
        let mut len = temp.length();
        if len < diag / 100.0 {
            len = diag / 100.0;
        }
        temp.expand_absolute(len);
        uv_box.set_v_interval(&temp);

        // If point is not contained by the expanded UVBounding Box - return FALSE.
        let uv = Vec3::from(point_to_test.uv_pos(srf));
        if !uv_box.contains_point(uv, 0.0) {
            return Ok(None);
        }
    }

    // Find closest point on the Hermite Curve to the Point, from the midpoint.
    let guess = hermite_domain.evaluate(0.5);
    let herm_curve = Curve::from(herm_3d);
    let (success, sol) = herm_curve.local_point_solve::<()>(
        k,
        &hermite_domain,
        SolverOperation::Minimize,
        point_to_test.crv_pos(),
        &PointSolveOptions::default(),
        guess,
    )?;

    // If the test point dropped to the interior of the Hermite curve,
    // then we've moved past it.  [B391]
    if success {
        // First, if distance is within tolerance, it's good.
        let dist = sol.start.solution_value;
        let t = sol.start.parameters[0];
        if dist <= tol {
            // crPointToTest has a direction: check that too.  [B401]
            let pv = herm_3d.evaluate(t, 1, true)?;
            let tangent = pv.get(1).copied().unwrap_or(Vec3::ZERO);
            if point_to_test.crv_deriv().dot(tangent) < 0.0 {
                return Ok(Some((herm_3d.evaluate_point(t), dist)));
            }
        }

        // Check value on interior.  (Pass negative tol: just excludes end points.)
        if hermite_domain.contains_value(t, -EFF_ZERO) {
            let cbi_dist_limit = length / 2.0;
            return Ok((dist <= cbi_dist_limit).then(|| (herm_3d.evaluate_point(t), dist)));
        }
    }

    // The point is not on the curve.
    Ok(None)
}

/// Not upstream (tangency-labs/solidcraft#38726): whether the traced span from `prev` to `next`
/// passes `point`, a point of the same trace, on the far side of a narrow loop: its foot on the
/// span's 3D Hermite curve is past `approx_tol_3d` from it, and the span runs the other way there.
///
/// Two surfaces that cross in a loop change sides across it, so the trace, which keeps the sign of
/// the cross product of their normals, comes back to a point of it in the direction it left in.
/// [`is_point_on_tsect_curve`] does not ask that: its tolerance is widened by the small angle the
/// surfaces cross at (to 0.0187 where they cross at 0.00214, a cylinder of radius 0.18 and one of
/// radius 0.39 overlapping by 1.5e-5), which can be more than the loop is wide (0.0039 there), and
/// a trace that turned one of the loop's ends was closed straight across it.
///
/// Only crossing points have such a direction: `false` where one of the three is of another type.
///
/// # Errors
///
/// Those of the Hermite curve's point solve.
pub(crate) fn is_point_across_tsect_loop(
    k: &Kernel,
    point: &TsectPnt,
    prev: &TsectPnt,
    next: &TsectPnt,
    approx_tol_3d: f64,
) -> Result<bool> {
    if [point, prev, next]
        .iter()
        .any(|p| p.point_type != IntersectionPointType::Crossing)
    {
        return Ok(false);
    }
    let delta_t = next.curve_parameter - prev.curve_parameter;
    let herm_3d = HermiteCurve::new(
        prev.crv_pos(),
        prev.crv_deriv() * delta_t,
        next.crv_pos(),
        next.crv_deriv() * delta_t,
        3,
    );
    let domain = herm_3d.natural_interval();
    let curve = Curve::from(herm_3d);
    let (success, sol) = curve.local_point_solve::<()>(
        k,
        &domain,
        SolverOperation::Minimize,
        point.crv_pos(),
        &PointSolveOptions::default(),
        domain.evaluate(0.5),
    )?;
    if !success || sol.start.solution_value <= approx_tol_3d {
        return Ok(false);
    }
    let pv = herm_3d.evaluate(sol.start.parameters[0], 1, true)?;
    let tangent = pv.get(1).copied().unwrap_or(Vec3::ZERO);
    Ok(point.crv_deriv().dot(tangent) < 0.0)
}

/// Not upstream (#2500): whether `point` lies on the traced span from `prev` to `next`
/// in 3D, within `approx_tol_3d`: its foot on the span's 3D Hermite curve (as
/// [`is_point_on_tsect_curve`] builds it) is within the tolerance. Neither the UV boxes
/// nor the point's direction are tested: a curve traced round a surface extended past its
/// turn comes back to its own points in 3D with other UV.
///
/// # Errors
///
/// Those of the Hermite curve's point solve.
pub fn is_point_on_tsect_span_3d(
    k: &Kernel,
    point: Point3,
    prev: &TsectPnt,
    next: &TsectPnt,
    approx_tol_3d: f64,
) -> Result<bool> {
    let delta_t = next.curve_parameter - prev.curve_parameter;
    let herm_3d = HermiteCurve::new(
        prev.crv_pos(),
        prev.crv_deriv() * delta_t,
        next.crv_pos(),
        next.crv_deriv() * delta_t,
        3,
    );
    let domain = herm_3d.natural_interval();
    let mut box_3d = Extent3d::new();
    herm_3d.calculate_bounding_box(Some(&mut box_3d), None, None)?;
    let mut pnt_box = Extent3d::from_point(point);
    pnt_box.expand_absolute(approx_tol_3d);
    if box_3d.are_disjoint(&pnt_box, 0.0) {
        return Ok(false);
    }
    let curve = Curve::from(herm_3d);
    let (success, sol) = curve.local_point_solve::<()>(
        k,
        &domain,
        SolverOperation::Minimize,
        point,
        &PointSolveOptions::default(),
        domain.evaluate(0.5),
    )?;
    Ok(success && sol.start.solution_value <= approx_tol_3d)
}

/// Appends the piecewise cubic, C0 B-spline of `cntrl_poly` over the unique `knots`
/// (end multiplicity 4, interior 3) to `curves` (`sm_FlushCrv`); nothing when there
/// are no knots.
pub fn flush_crv(
    dimension: u64,
    cntrl_poly: &[Point3],
    knots: &[f64],
    curves: &mut Vec<Curve>,
) -> Result<()> {
    // no work - no knots
    if knots.is_empty() {
        return Ok(());
    }

    // make a piecewise C0, degree 3, knot multiplicity array
    // 4 knots on each end, 3 knots for each internal knot
    let mut knot_mult = vec![3usize; knots.len()];
    if let Some(first) = knot_mult.first_mut() {
        *first = 4;
    }
    if let Some(last) = knot_mult.last_mut() {
        *last = 4;
    }

    // make the degree 3 SmBsplineCurve
    let new_bsp = BSplineCurve::create_canonical(&CanonicalData {
        dim: dimension,
        degree: 3,
        control_points: cntrl_poly,
        form: BSplineCurveForm::Unspecified,
        knot_multiplicities: &knot_mult,
        knots,
        knot_type: KnotType::Unspecified,
        weights: None,
        trim: None,
    })?;

    curves.push(Curve::from(new_bsp));
    Ok(())
}

// ---- co-ported callees ----------------------------------------------------------------------

/// `crSurface.IsClosed(crUVDomain, eSurfParam)` (default tolerance, no continuity):
/// [`Surface::is_closed`] (`surface::surface::p7`, with the `SmPlane` override).
fn surface_is_closed(
    k: &Kernel,
    surface: &Surface,
    domain: &Extent2d,
    surf_param: SurfParamType,
) -> Result<bool> {
    Ok(surface.is_closed(k, domain, surf_param, None, false)?.0)
}

/// `SmSurface::Evaluate1stDerivatives(uv, TRUE, TRUE, ..)`
/// (`surface::surface::p7::evaluate_1st_derivatives`).
fn evaluate_1st_derivatives(
    k: &Kernel,
    surface: &Surface,
    uv: Point2,
) -> Result<(Point3, Vec3, Vec3)> {
    crate::surface::surface::p1::evaluate_1st_derivatives(k, surface, uv, Side::Left, Side::Left)
}

// ---- unported callees ---------------------------------------------------------------------------

/// `crSurface.EvaluateNormal(uv, TRUE, TRUE, ..)`: the plane override; other kinds
/// run `SmSurface::EvaluateNormal`.
pub(crate) fn surface_evaluate_normal(k: &Kernel, surface: &Surface, uv: Point2) -> Result<Vec3> {
    surface.evaluate_normal(k, uv, Side::Left, Side::Left)
}

/// The principal curvatures and directions of `SmSurface::EvaluateGeometric`.
#[derive(Debug, Clone, Copy)]
struct Principal {
    k1: f64,
    k2: f64,
    kv1: Vec3,
    kv2: Vec3,
}

/// `crSurface.EvaluateGeometric(uv, TRUE, TRUE, ..)`.
fn surface_evaluate_geometric(k: &Kernel, surface: &Surface, uv: Point2) -> Result<Principal> {
    let g = surface.evaluate_geometric(k, uv, Side::Left, Side::Left)?;
    Ok(Principal {
        k1: g.principle_curvature1,
        k2: g.principle_curvature2,
        kv1: g.principle_curvature_vector1,
        kv2: g.principle_curvature_vector2,
    })
}

/// A surface's principal curvatures for [`classify_curve_type`]: `None` where the point is a
/// singular point of the surface ([`SurfaceFailure::SingularPoint`]: a pole, an apex, a
/// collapsed patch edge, where curvatures are undefined and another point of the curve may
/// decide). Every other refusal propagates as before (#21996 review): a surface that cannot
/// give its curvatures at a regular point (a procedural sweep refusing second partials)
/// proves no contact, and its refusal is named, not read as a tangency.
fn unless_singular(g: Result<Principal>) -> Result<Option<Principal>> {
    match g {
        Ok(g) => Ok(Some(g)),
        Err(e) if matches!(e.surface_failure(), Some(SurfaceFailure::SingularPoint)) => Ok(None),
        Err(e) => Err(e),
    }
}

/// `smsurf_EvaluateNormalSection(eval, direction, ..)`: the curvature in `direction`.
fn evaluate_normal_section(eval: &[[Vec3; 3]; 3], direction: Vec3) -> Result<f64> {
    // (upstream may rebuild a vanishing first derivative of the caller's matrix in
    // place; the caller only reads the curvature, so a copy is evaluated)
    let mut eval = *eval;
    Ok(crate::surface::surface::p1::evaluate_normal_section(&mut eval, direction)?.1)
}

/// `crSurface.LocalPointSolve(domain, SM_SO_MINIMIZE, point, guess, ..)`: found flag
/// and the solution's start parameters.
pub(crate) fn surface_local_point_solve(
    k: &Kernel,
    surface: &Surface,
    domain: &Extent2d,
    point: Point3,
    guess: Point2,
) -> Result<(bool, [f64; 2])> {
    let r = surface.local_point_solve::<crate::surface::surface::p4::NoObject>(
        k,
        domain,
        SolverOperation::Minimize,
        point,
        guess,
    )?;
    Ok((
        r.found,
        [r.solution.start.param(0)?, r.solution.start.param(1)?],
    ))
}

/// `crSurface.GlobalPointSolve(domain, SM_SO_MINIMIZE, point, tol, NULL, SM_SR_ALL,
/// ..)` without trim-boundary point testing: the solutions' start parameters.
/// Only called by [`SurfaceIntersector::step_back_from_singularity_points`] as a
/// fallback when [`surface_local_point_solve`] misses a Hermite point stepped back
/// from a surface pole; `SurfaceIntersector` holds no face context and the local
/// solve does not classify against face trim boundaries either.
fn surface_global_point_solve(
    k: &Kernel,
    surface: &Surface,
    domain: &Extent2d,
    point: Point3,
    tol: f64,
) -> Result<Vec<[f64; 2]>> {
    let solutions = surface
        .global_point_solve_point_test_off::<crate::surface::surface::p4::NoObject>(
            k,
            Some(crate::surface::surface::p4::NoObject),
            domain,
            SolverOperation::Minimize,
            point,
            tol,
            None,
            SolutionRequested::All,
        )?;
    solutions
        .as_slice()
        .iter()
        .map(|s| Ok([s.start.param(0)?, s.start.param(1)?]))
        .collect()
}

/// The rank of a tangent start point as a cluster's representative, lower is better:
/// a traceable tangent-curve point first, then the smallest deviation (the fork's
/// `sm_TangentStartRank`, fix WR-76, #392).
fn tangent_start_rank(tsp: &TsectPnt) -> f64 {
    (if tsp.point_type == IntersectionPointType::TangentCurve {
        0.0
    } else {
        1.0
    }) + min2(tsp.deviation, 0.5)
}

/// `m_cpSurface[0]->LocalSurfaceIntersect(..)`: found flag and the solution's start
/// parameters `[u0, v0, u1, v1]` (`surface::surface::p11`; `cpOptPreviousUV` is the
/// first point of `previous_uv`, upstream's `&rPrevTSP.UVPos(0)`). The status is
/// checked (`SER`) by every caller; `LocalSurfaceIntersect` is not virtual and
/// evaluates each surface through its own kind.
pub(crate) fn surface_local_surface_intersect(
    k: &Kernel,
    surface: &Surface,
    domain: &Extent2d,
    other: &Surface,
    other_domain: &Extent2d,
    tol: f64,
    uv0: Point2,
    uv1: Point2,
    plane_normal: Option<Vec3>,
    previous_uv: Option<&[Point2]>,
    do_boundary_testing: bool,
) -> Result<(bool, [f64; 4])> {
    let opts = crate::surface::surface::p11::LocalSurfaceIntersectOptions {
        plane_normal,
        previous_uv: previous_uv.and_then(|p| p.first().copied()),
        do_boundary_testing,
    };
    // (the solution is only written when found; upstream callers read it then only)
    Ok(
        match surface.local_surface_intersect(
            k,
            domain,
            other,
            other_domain,
            tol,
            uv0,
            uv1,
            &opts,
        )? {
            Some(r) => (true, [r.uv.x, r.uv.y, r.other_uv.x, r.other_uv.y]),
            None => (false, [0.0; 4]),
        },
    )
}

/// `pOffSet1->LocalPlaneSurfaceIntersect(..)`: found flag and the solution's start
/// parameters `[u0, v0, u1, v1]`.
fn surface_local_plane_surface_intersect(
    k: &Kernel,
    surface: &Surface,
    domain: &Extent2d,
    other: &Surface,
    other_domain: &Extent2d,
    tol: f64,
    uv0: Point2,
    uv1: Point2,
    plane_origin: Point3,
    plane_normal: Vec3,
) -> Result<(bool, [f64; 4])> {
    Ok(
        match surface.local_plane_surface_intersect(
            k,
            domain,
            other,
            other_domain,
            tol,
            uv0,
            uv1,
            plane_origin,
            plane_normal,
        )? {
            Some(s) => (true, [s.uv.x, s.uv.y, s.other_uv.x, s.other_uv.y]),
            None => (false, [0.0; 4]),
        },
    )
}

/// `SM_CAST_PTR(SmOffsetSurface, surface)->SetOffsetDistance(distance)` (`NULL`
/// dereferenced upstream for a surface that is not an offset). The intersector shares
/// the surface with its owner, as upstream (the offset distance is a `Cell`).
/// `index` is the surface's place in the intersector (0 or 1), for the error.
fn set_offset_distance(surface: &Surface, index: usize, distance: f64) -> Result<()> {
    match surface.kind() {
        SurfaceKind::OffsetSurface(o) => {
            o.set_offset_distance(distance);
            Ok(())
        }
        _ => Err(SolidError::intersect(
            "intersect::surface_intersector::p1::set_offset_distance",
            IntersectFailure::SurfaceNotOffset { surface: index },
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::SM_ERR_NULL_POINTER;
    use crate::surface::plane::Plane;

    fn plane(o: [f64; 3], x: [f64; 3], y: [f64; 3]) -> Surface {
        Surface::from(Plane::new(
            Vec3::from_array(o),
            Vec3::from_array(x),
            Vec3::from_array(y),
            Vec2::new(1.0, 1.0),
            &Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0),
        ))
    }

    /// fork bcc6f01 (`sm_ComputeCurveType`, "normals that cannot be evaluated show no
    /// tangency"): the first UV curve cannot be evaluated at any parameter, so no point of
    /// the curve shows how the surfaces meet. Upstream reads its unset point and goes on
    /// to compare normals there; the port keeps the crossing type, as the fork does
    /// (#21636: the label that claims no contact).
    #[test]
    fn compute_curve_type_without_a_uv_point_is_crossing() {
        let s1 = plane([0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        let s2 = plane([0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        let bad = Curve::from(crate::curve::offset_curve::OffsetCurve::empty());
        let uv2 = Curve::from(
            crate::curve::line::Line::create_line_segment(
                2,
                Vec3::new(0.0, 0.0, 0.0),
                Vec3::new(1.0, 1.0, 0.0),
                None,
            )
            .unwrap(),
        );
        let k = Kernel::default();
        let r = compute_curve_type(&k, &s1, &s2, &bad, &uv2);
        assert_eq!(r.unwrap(), TsectCurveType::Crossing);
    }

    /// A degree 1 B-spline on `[0, 1]^2` in the plane `z = 0` whose first u span
    /// `[0, 0.5]` collapses to the origin (its four control points are the origin) and
    /// whose second span is the triangle from the origin to the edge `x = 1`,
    /// `-1 <= y <= 1`: normal `+z` on the triangle and, as a limit, on the collapsed
    /// span, where the curvatures are undefined.
    fn collapsed_patch() -> Surface {
        use crate::nurbs::b_spline_surface::{
            BSplineSurface, BSplineSurfaceForm, CanonicalSurfaceData,
        };
        let o = Point3::new(0.0, 0.0, 0.0);
        let pts = [
            o,
            o,
            o,
            o,
            Point3::new(1.0, -1.0, 0.0),
            Point3::new(1.0, 1.0, 0.0),
        ];
        Surface::from(
            BSplineSurface::create_canonical(&CanonicalSurfaceData {
                u_degree: 1,
                v_degree: 1,
                control_points: &pts,
                form: BSplineSurfaceForm::Unspecified,
                u_multiplicities: &[2, 1, 2],
                v_multiplicities: &[2, 2],
                u_knots: &[0.0, 0.5, 1.0],
                v_knots: &[0.0, 1.0],
                knot_type: KnotType::Unspecified,
                weights: None,
                uv_domain: None,
            })
            .unwrap(),
        )
    }

    fn uv_line(from: [f64; 2], to: [f64; 2]) -> Curve {
        Curve::from(
            crate::curve::line::Line::create_line_segment(
                2,
                Vec3::new(from[0], from[1], 0.0),
                Vec3::new(to[0], to[1], 0.0),
                None,
            )
            .unwrap(),
        )
    }

    /// #21636: a curve on a degenerate NURBS patch and the plane `z = 0` that holds it,
    /// with its midpoint on the patch's collapsed span: the patch's normal there is the
    /// limit `+z`, parallel to the plane's, but its curvatures are undefined (a singular
    /// point), which refused the whole intersection. The two surfaces coincide: both are
    /// flat with normal `+z` on the rest of the curve, so the curve is coincident (both
    /// umbilical with zero curvatures).
    #[test]
    fn compute_curve_type_judges_a_curve_with_a_singular_midpoint_elsewhere() {
        let k = Kernel::default();
        let patch = collapsed_patch();
        let flat = plane([0.0, -0.5, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        // u from 0 to 0.9 at v = 0.5: the midpoint u = 0.45 is on the collapsed span
        let uv1 = uv_line([0.0, 0.5], [0.9, 0.5]);
        // the curve's image, the segment from the origin to (0.8, 0, 0), on the plane
        let uv2 = uv_line([0.0, 0.5], [0.8, 0.5]);
        let mid = Point2::new(0.45, 0.5);
        let at_mid = surface_evaluate_normal(&k, &patch, mid).unwrap();
        assert!((at_mid.z - 1.0).abs() < 1e-12, "{at_mid:?}");
        assert!(surface_evaluate_geometric(&k, &patch, mid).is_err());
        let r = compute_curve_type(&k, &patch, &flat, &uv1, &uv2);
        assert_eq!(r.unwrap(), TsectCurveType::Coincident);
        // the surfaces taken the other way round
        let r = compute_curve_type(&k, &flat, &patch, &uv2, &uv1);
        assert_eq!(r.unwrap(), TsectCurveType::Coincident);
    }

    /// #21636: a curve that lies on the patch's collapsed span from end to end has
    /// normals parallel to the plane's everywhere and curvatures nowhere: the normals show
    /// the tangency and nothing shows a coincidence, so it is tangent, not a refusal.
    #[test]
    fn compute_curve_type_with_parallel_normals_and_no_curvatures_is_tangent() {
        let k = Kernel::default();
        let patch = collapsed_patch();
        let flat = plane([0.0, -0.5, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        let uv1 = uv_line([0.05, 0.2], [0.45, 0.8]);
        // the curve's image is the origin; the plane's normal is +z everywhere
        let uv2 = uv_line([0.0, 0.5], [0.8, 0.5]);
        let r = compute_curve_type(&k, &patch, &flat, &uv1, &uv2);
        assert_eq!(r.unwrap(), TsectCurveType::Tangent);
    }

    /// #21996 review: only a singular point's missing curvatures leave the label to another
    /// point of the curve; any other refusal to give them (a procedural sweep refusing its
    /// second partials at a regular point) is named, not read as a tangency.
    #[test]
    fn only_a_singular_points_missing_curvatures_are_passed_over() {
        let op = "test";
        let singular = SolidError::surface(op, SurfaceFailure::SingularPoint);
        assert!(unless_singular(Err(singular)).unwrap().is_none());
        let other = SolidError::surface(
            op,
            SurfaceFailure::Defect {
                why: "no second partials",
            },
        );
        let e = unless_singular(Err(other)).unwrap_err();
        assert!(
            matches!(e.surface_failure(), Some(SurfaceFailure::Defect { .. })),
            "{e}"
        );
        let cancelled = SolidError::cancelled(op);
        assert!(unless_singular(Err(cancelled)).unwrap_err().is_cancelled());
    }

    /// `m_apUserPointer` follows copies and assignment, and compares by identity.
    #[test]
    fn user_pointers_follow_copies() {
        let held = UserSurface(std::sync::Arc::new(plane(
            [0.0; 3],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
        )));
        let mut a = TsectPnt::new();
        assert_eq!(a.user_pointer, [None, None]);
        a.user_pointer = [Some(held.clone()), None];
        let copied = a.clone();
        assert_eq!(copied.user_pointer, a.user_pointer);
        let mut assigned = TsectPnt::zeroed();
        assigned.assign(&a);
        assert_eq!(assigned.user_pointer, a.user_pointer);
        let other = UserSurface(std::sync::Arc::new((*held.0).clone()));
        assert_ne!(Some(other), a.user_pointer[0]);
    }

    #[test]
    fn default_point() {
        let p = TsectPnt::new();
        assert_eq!(p.point_type, IntersectionPointType::Unknown);
        assert!(!p.is_bounded());
        assert_eq!(p.crv_pos(), Vec3::UNDEF);
    }

    #[test]
    fn assign_skips_unused_entries() {
        let mut a = TsectPnt::new();
        let mut b = TsectPnt::new();
        b.surface_pv[0][1][2] = Vec3::new(1.0, 2.0, 3.0);
        b.surface_pv[0][2][2] = Vec3::new(0.0, 0.0, 1.0);
        a.assign(&b);
        assert_eq!(a.surface_pv[0][1][2], Vec3::UNDEF);
        assert_eq!(a.surface_pv[0][2][2], Vec3::new(0.0, 0.0, 1.0));
    }

    #[test]
    fn construct_two_planes() {
        let k = &Kernel::default();
        let s1 = plane([0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        let s2 = plane([0.0; 3], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]);
        let d = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let si = SurfaceIntersector::new(k, &s1, &d, &s2, &d, false).unwrap();
        assert!(!si.doing_self_intersection);
        assert!(!si.closed_u[0] && !si.closed_v[1]);
        let expect = (2.0f64.sqrt() / 2.0 * 2.0) / 1000.0;
        assert!((si.this_approx_tol_3d - expect).abs() < 1e-15);
        assert_eq!(si.compute_step_size(0.0), 100.0 * si.this_approx_tol_3d);
        assert_eq!(si.compute_step_size(0.5), 0.5);
        let same = SurfaceIntersector::new(k, &s1, &d, &s1, &d, false).unwrap();
        assert!(same.doing_self_intersection);
    }

    /// The default tolerances of `s1` over `d1` with `s2` over `d2`, in both orders.
    fn default_tolerances(
        k: &Kernel,
        (s1, d1): (&Surface, &Extent2d),
        (s2, d2): (&Surface, &Extent2d),
    ) -> [f64; 2] {
        let tol = |a, da, b, db| {
            SurfaceIntersector::new(k, a, da, b, db, false)
                .unwrap()
                .this_approx_tol_3d
        };
        [tol(s1, d1, s2, d2), tol(s2, d2, s1, d1)]
    }

    fn assert_near(got: [f64; 2], want: f64) {
        for t in got {
            assert!((t - want).abs() <= 1e-12 * want, "{got:?}, want {want}");
        }
    }

    fn frame(
        o: [f64; 3],
        x: [f64; 3],
        y: [f64; 3],
    ) -> crate::geom::axis2_placement::Axis2Placement {
        let mut f = crate::geom::axis2_placement::Axis2Placement::default();
        f.set_canonical(
            Vec3::from_array(o),
            Vec3::from_array(x),
            Vec3::from_array(y),
        )
        .unwrap();
        f
    }

    /// The plane through `o` spanned by `x` and `y` over its natural domain,
    /// `[-1234567, 1234567]^2`.
    fn infinite_plane(o: [f64; 3], x: [f64; 3], y: [f64; 3]) -> Surface {
        Surface::from(Plane::create_canonical(&frame(o, x, y)).unwrap())
    }

    fn horizontal_plane(z: f64) -> Surface {
        infinite_plane([0.0, 0.0, z], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0])
    }

    /// The cone with no height of base radius `2 s` at `(1, 2, 3) s` and semi-angle
    /// `semi_angle_deg`: its base circle is its cross-section at height 0.
    fn unbounded_cone(k: &Kernel, s: f64, semi_angle_deg: f64, swap_uv: bool) -> Surface {
        Surface::from(
            crate::surface::cone::Cone::create_canonical_with_semi_angle(
                k,
                &frame([s, 2.0 * s, 3.0 * s], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
                2.0 * s,
                semi_angle_deg,
                None,
                swap_uv,
                false,
            )
            .unwrap(),
        )
    }

    /// The extrusion along z of the profile from (0, 0, 0) to (3, 0, 0) (a cubic Bezier
    /// with evenly spaced control points, so `x = 3u`), over `[-1234567, 1234567]` in v.
    fn extrusion(k: &Kernel) -> Surface {
        let profile: Vec<Point3> = (0..4).map(|i| Vec3::new(f64::from(i), 0.0, 0.0)).collect();
        let profile = Curve::from(crate::primitive::api_curves::create_curve(&profile).unwrap());
        Surface::from(
            crate::surface::surf_of_extrusion::SurfOfExtrusion::create_canonical(
                k,
                profile,
                Vec3::new(0.0, 0.0, 1.0),
            )
            .unwrap(),
        )
    }

    /// tangency-labs/solidcraft#17720: two planes over their natural domains have no
    /// scale (both ranges unbounded), so the default falls back to the smaller size,
    /// `2 sqrt(2) 1234567 / 1000 = 3491.9`, upstream's value, in either order.
    #[test]
    fn two_infinite_planes_keep_the_size_default() {
        let k = &Kernel::default();
        let a = horizontal_plane(0.0);
        let b = infinite_plane([5.0, -1.0, 2.0], [0.0, 0.6, 0.8], [1.0, 0.0, 0.0]);
        let (da, db) = (
            a.natural_uv_domain_with_nurb(k).unwrap(),
            b.natural_uv_domain_with_nurb(k).unwrap(),
        );
        let got = default_tolerances(k, (&a, &da), (&b, &db));
        assert_near(got, 2.0 * 2.0f64.sqrt() * INFINITE_PARAMETER / 1000.0);
    }

    /// tangency-labs/solidcraft#17720: a cone with no height runs over `[apex, 1234567]`
    /// in v (`[-1234567, apex]` for a negative semi-angle, WR-713), unbounded, so its
    /// scale is its cross-section at height 0, the base circle, `4 r` along its u range.
    /// Against a plane over its natural domain (no scale) the default is `4 r / 1000` in
    /// either order, and it scales with the model.
    #[test]
    fn an_unbounded_cone_scales_by_its_base_circle() {
        let k = Kernel::default();
        for s in [1.0, 10.0] {
            for semi_angle in [30.0, -30.0] {
                let cone = unbounded_cone(&k, s, semi_angle, false);
                let dc = cone.natural_uv_domain_with_nurb(&k).unwrap();
                assert!(dc.v_max() - dc.v_min() >= INFINITE_PARAMETER, "{dc:?}");
                let plane = horizontal_plane(7.0 * s);
                let dp = plane.natural_uv_domain_with_nurb(&k).unwrap();
                let got = default_tolerances(&k, (&cone, &dc), (&plane, &dp));
                assert_near(got, 4.0 * 2.0 * s / 1000.0);
            }
        }
    }

    /// tangency-labs/solidcraft#17720: swapped, the cone's unbounded range is u, and its
    /// scale is taken along v at the u nearest 0: the same default as unswapped.
    #[test]
    fn a_swapped_cone_scales_as_the_unswapped_one() {
        let k = &Kernel::default();
        let plane = horizontal_plane(0.0);
        let dp = plane.natural_uv_domain_with_nurb(k).unwrap();
        let tol = |swap| {
            let cone = unbounded_cone(k, 1.0, 30.0, swap);
            let dc = cone.natural_uv_domain_with_nurb(k).unwrap();
            let long_u = dc.u_max() - dc.u_min() >= INFINITE_PARAMETER;
            assert_eq!(long_u, swap, "{dc:?}");
            default_tolerances(k, (&cone, &dc), (&plane, &dp))
        };
        let unswapped = tol(false);
        assert_near(unswapped, 8.0 / 1000.0);
        assert_near(tol(true), unswapped[0]);
    }

    /// tangency-labs/solidcraft#17720: an extrusion's scale is its profile (length 3)
    /// whenever its sweep range is unbounded, `[-1234567, 1234567]` or the half-infinite
    /// `[0, 1234567]`. A range one shorter is bounded, and the scale is then the size
    /// along the diagonal, `2 sqrt(1.5^2 + 617283^2)`: the default jumps by about 4e5 at
    /// that cut, which this rule inherits from upstream's `INFINITE_PARAMETER` (a limit,
    /// not a fix).
    #[test]
    fn an_extrusion_scales_by_its_profile_over_an_unbounded_sweep() {
        let k = &Kernel::default();
        let e = extrusion(k);
        let plane = horizontal_plane(2.0);
        let dp = plane.natural_uv_domain_with_nurb(k).unwrap();
        let natural = e.natural_uv_domain_with_nurb(k).unwrap();
        let (u0, u1) = (natural.u_min(), natural.u_max());
        for d in [
            natural,
            Extent2d::from_bounds(u0, 0.0, u1, INFINITE_PARAMETER),
        ] {
            assert_near(default_tolerances(k, (&e, &d), (&plane, &dp)), 3.0 / 1000.0);
        }
        let short = Extent2d::from_bounds(u0, 0.0, u1, INFINITE_PARAMETER - 1.0);
        let half = 0.5 * (INFINITE_PARAMETER - 1.0);
        let diagonal = 2.0 * (1.5f64 * 1.5 + half * half).sqrt();
        assert_near(
            default_tolerances(k, (&e, &short), (&plane, &dp)),
            diagonal / 1000.0,
        );
    }

    /// tangency-labs/solidcraft#17720: a surface counts for the default only over a domain
    /// of positive area and where all its evaluations succeed; otherwise the other surface
    /// decides, in either order. Here the unit plane (size `sqrt 2`) over the inside-out
    /// extent, and a STEP surface with no base surface (every evaluation `InvalidInput`),
    /// leave the cone's `8 / 1000`.
    #[test]
    fn a_surface_that_cannot_be_measured_leaves_the_other_one() {
        let k = &Kernel::default();
        let cone = unbounded_cone(k, 1.0, 30.0, false);
        let dc = cone.natural_uv_domain_with_nurb(k).unwrap();
        let unit = plane([0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        let measured = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        assert_near(
            default_tolerances(k, (&unit, &measured), (&cone, &dc)),
            2.0f64.sqrt() / 1000.0,
        );
        assert_near(
            default_tolerances(k, (&unit, &Extent2d::new()), (&cone, &dc)),
            8.0 / 1000.0,
        );
        let empty = Surface::from(crate::surface::surface::StepSurface::empty());
        assert!(empty.evaluate_point(k, Point2::new(0.5, 0.5)).is_err());
        assert_near(
            default_tolerances(k, (&empty, &measured), (&cone, &dc)),
            8.0 / 1000.0,
        );
    }

    #[test]
    fn lists_and_reverse() {
        let k = &Kernel::default();
        let s1 = plane([0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        let d = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let mut si = SurfaceIntersector::new(k, &s1, &d, &s1, &d, false).unwrap();
        let mut ids = Vec::new();
        for i in 0..3 {
            let mut p = TsectPnt::new();
            p.curve_parameter = f64::from(i) * 2.0;
            p.curve_pv[1] = Vec3::new(1.0, 0.0, 0.0);
            p.uv_curve_pv = [[Vec2::new(0.0, 0.0), Vec2::new(1.0, 0.0)]; 2];
            ids.push(si.alloc_point(p));
        }
        for &id in &ids {
            si.add_point_to_curve(id).unwrap();
        }
        assert!(si.add_point_to_curve(ids[0]).is_err());
        si.reverse_curve_direction().unwrap();
        assert_eq!(si.curve_points(), &[ids[2], ids[1], ids[0]]);
        assert_eq!(si.point(ids[2]).unwrap().curve_parameter, 0.0);
        assert_eq!(si.point(ids[0]).unwrap().curve_parameter, 4.0);
        assert_eq!(
            si.point(ids[0]).unwrap().crv_deriv(),
            Vec3::new(-1.0, 0.0, 0.0)
        );
    }

    /// #18488: a corner's mark stays on the point that starts the span after it, which is
    /// the other point of the pair once the curve runs the other way (a trace back).
    #[test]
    fn reverse_moves_the_corner_mark() {
        let k = &Kernel::default();
        let s1 = plane([0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        let d = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let mut si = SurfaceIntersector::new(k, &s1, &d, &s1, &d, false).unwrap();
        let ids: Vec<TsectId> = [0.0, 2.0, 2.0, 4.0]
            .into_iter()
            .enumerate()
            .map(|(i, t)| {
                let mut p = TsectPnt::new();
                p.curve_parameter = t;
                p.corner = i == 2;
                si.alloc_point(p)
            })
            .collect();
        for &id in &ids {
            si.add_point_to_curve(id).unwrap();
        }
        let marks = |si: &SurfaceIntersector<'_>| -> Vec<bool> {
            si.curve_points()
                .iter()
                .map(|&id| si.point(id).unwrap().corner)
                .collect()
        };
        let params = |si: &SurfaceIntersector<'_>| -> Vec<f64> {
            si.curve_points()
                .iter()
                .map(|&id| si.point(id).unwrap().curve_parameter)
                .collect()
        };
        si.reverse_curve_direction().unwrap();
        assert_eq!(si.curve_points(), &[ids[3], ids[2], ids[1], ids[0]]);
        assert_eq!(marks(&si), [false, false, true, false]);
        assert_eq!(params(&si), [0.0, 2.0, 2.0, 4.0]);
        si.reverse_curve_direction().unwrap();
        assert_eq!(si.curve_points(), ids.as_slice());
        assert_eq!(marks(&si), [false, false, true, false]);
    }

    #[test]
    fn empty_reverse_is_null_pointer() {
        use crate::error::SM_ERR;
        let k = &Kernel::default();
        let s1 = plane([0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        let d = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let mut si = SurfaceIntersector::new(k, &s1, &d, &s1, &d, false).unwrap();
        let e = si.reverse_curve_direction().unwrap_err();
        assert_eq!(
            e.intersect_failure(),
            Some(&IntersectFailure::NoCurveToReverse)
        );
        assert_eq!(e.kind(), crate::error::ErrorKind::InvalidInput);
        assert_eq!(e.upstream_status(), Some(1006));
        assert!(!e.is_defect());
        // the basic intersector's unimplemented delta step answers SM_ERR, unsupported
        let e = si.compute_point_values_delta().unwrap_err();
        assert_eq!(
            e.intersect_failure(),
            Some(&IntersectFailure::DeltaStepUnsupported)
        );
        assert_eq!(e.upstream_status(), Some(SM_ERR));
        assert!(!e.is_defect());
        // a singular or tangent point is refused by name, keeping SM_ERR
        let e = si
            .compute_singularity_point([Point2::new(0.0, 0.0); 2], TsectId(0), None)
            .unwrap_err();
        assert_eq!(e.intersect_failure(), Some(&IntersectFailure::Tangent));
        assert_eq!(e.upstream_status(), Some(SM_ERR));
        assert!(!e.is_defect());
    }

    /// WR-51: `IsPointOnStartPoint` compares each distance with the tolerance, so it
    /// accepts a point within a real distance of `tol` of a start point on both
    /// surfaces, and refuses one between `tol` and `sqrt(tol)` (which the
    /// pinned C++ accepted, comparing the squared distance with the tolerance itself).
    #[test]
    fn is_point_on_start_point_accepts_a_real_distance() {
        // A 0.1-sized plane, so the intersector's own tolerance
        // (|P(min) P(mid)| + |P(mid) P(max)|) / 1000 is about 1.4e-4.
        let s1 = Surface::from(Plane::new(
            Vec3::from_array([0.0; 3]),
            Vec3::from_array([1.0, 0.0, 0.0]),
            Vec3::from_array([0.0, 1.0, 0.0]),
            Vec2::new(0.1, 0.1),
            &Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0),
        ));
        let dom = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        // The intersector's own tolerance: (|P(min) P(mid)| + |P(mid) P(max)|) / 1000.
        let tol = 2.0 * 0.05 * 2.0f64.sqrt() / 1000.0;
        let k = Kernel::default();
        let mut si = SurfaceIntersector::new(&k, &s1, &dom, &s1, &dom, false).unwrap();
        assert!((si.this_approx_tol_3d - tol).abs() < 1e-15);

        let mut start = TsectPnt::new();
        *start.srf_pos_mut(SrfIndex::First) = Vec3::new(0.0, 0.0, 0.0);
        *start.srf_pos_mut(SrfIndex::Second) = Vec3::new(0.0, 0.0, 0.0);
        let start_id = si.alloc_point(start);
        si.start_points.push(start_id);
        let starts = si.start_points().to_vec();
        let at = |d0: f64, d1: f64| {
            let mut p = TsectPnt::new();
            *p.srf_pos_mut(SrfIndex::First) = Vec3::new(d0, 0.0, 0.0);
            *p.srf_pos_mut(SrfIndex::Second) = Vec3::new(0.0, d1, 0.0);
            p
        };

        // 1e-3 from the start point on both surfaces: the squared distance 1e-6 is
        // below the tolerance (the pinned test accepted it), but the real distance
        // 1e-3 is above it, so it is refused.
        let off = 1.0e-3;
        assert!(!si
            .is_point_on_start_point(&at(off, off), &starts, None)
            .unwrap());
        // Both surface comparisons count: either one alone at `off` refuses.
        assert!(!si
            .is_point_on_start_point(&at(off, 0.0), &starts, None)
            .unwrap());
        assert!(!si
            .is_point_on_start_point(&at(0.0, off), &starts, None)
            .unwrap());
        // Just inside and just outside the real distance `tol` on both surfaces.
        let inside = at(0.99 * tol, 0.99 * tol);
        assert!(si.is_point_on_start_point(&inside, &starts, None).unwrap());
        assert!(!si
            .is_point_on_start_point(&at(1.01 * tol, 1.01 * tol), &starts, None)
            .unwrap());
        // A point on the start point is accepted, unless that start point is skipped.
        assert!(si
            .is_point_on_start_point(&at(0.0, 0.0), &starts, None)
            .unwrap());
        assert!(!si
            .is_point_on_start_point(&at(0.0, 0.0), &starts, Some(0))
            .unwrap());
    }

    #[test]
    fn flush_needs_knots() {
        let mut curves = Vec::new();
        flush_crv(3, &[], &[], &mut curves).unwrap();
        assert!(curves.is_empty());
        let pts = [
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(2.0, 1.0, 0.0),
            Vec3::new(3.0, 1.0, 0.0),
        ];
        flush_crv(3, &pts, &[0.0, 1.0], &mut curves).unwrap();
        assert_eq!(curves.len(), 1);
    }

    /// `WR-52` (`SmSurfaceIntersector.cpp:7376`): when `pCurve->IsDegenerate()` holds
    /// and `pCurve->EvaluatePoint` fails, pinned C++ returns the non-zero `SmStatus`
    /// from `SmBoolean` as `TRUE` (`Ok(true)`); the port propagates `Err`.
    #[test]
    fn wr52_is_point_on_curve_degenerate_eval_failure() {
        use crate::curve::ellipse::Ellipse;
        use crate::curve::offset_curve::OffsetCurve;
        use crate::error::SM_ERR;

        let dom = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let s1 = plane([0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        let s2 = plane([0.0; 3], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]);

        let k_fix = Kernel::default();
        let si = SurfaceIntersector::new(&k_fix, &s1, &dom, &s2, &dom, false).unwrap();

        let far = Vec3::new(100.0, 100.0, 100.0);

        // 1. Degenerate `Ellipse` without NURB: `IsDegenerate` is `true` (zero radii),
        //    `EvaluatePoint` fails with `SM_ERR` (1001).
        let bad_ellipse = Curve::from(Ellipse::empty(3));
        assert!(bad_ellipse.is_degenerate(&k_fix, EFF_ZERO, None).unwrap());
        let err = si
            .is_point_on_curve(&k_fix, far, core::slice::from_ref(&bad_ellipse), None)
            .unwrap_err();
        assert_eq!(err.sm_status(), Some(SM_ERR), "{err:?}");

        // Skipping index 0 bypasses the broken curve.
        assert_eq!(
            si.is_point_on_curve(&k_fix, far, core::slice::from_ref(&bad_ellipse), Some(0)),
            Ok(false)
        );

        // 2. Empty `OffsetCurve`: `EvaluatePoint` fails with `SM_ERR_NULL_POINTER` (1006),
        //    so `IsDegenerate` is `false` (the fork shows nothing it could not evaluate,
        //    tangency-labs/smlib 8311f8e; upstream read the unset points as one point)
        let bad_offset = Curve::from(OffsetCurve::empty());
        assert!(!bad_offset.is_degenerate(&k_fix, EFF_ZERO, None).unwrap());
        let err = si
            .is_point_on_curve(&k_fix, far, core::slice::from_ref(&bad_offset), None)
            .unwrap_err();
        assert_eq!(err.sm_status(), Some(SM_ERR_NULL_POINTER), "{err:?}");
    }

    /// `WR-52` (`SmSurfaceIntersector.cpp:7391`): when `pCurve->IsDegenerate()` is
    /// `false` and `pCurve->DropPoint` fails, pinned C++ returns `TRUE` (`Ok(true)`);
    /// the port propagates `Err`.
    #[test]
    fn wr52_is_point_on_curve_nondegenerate_drop_failure() {
        use crate::curve::ellipse::Ellipse;
        use crate::curve::line::Line;

        let dom = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let s1 = plane([0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        let s2 = plane([0.0; 3], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]);

        let k_fix = Kernel::default();
        let si = SurfaceIntersector::new(&k_fix, &s1, &dom, &s2, &dom, false).unwrap();

        // Non-degenerate `Ellipse` (`r = 1`, `[0, 90]` deg) without NURB or polar
        // conversion table: `IsDegenerate` is `false`, and `DropPoint` fails in global
        // point solve cache setup with `SM_ERR_NULL_POINTER` (1006).
        let mut e = Ellipse::empty(3);
        e.set_radius(1.0);
        e.set_step_interval(Extent1d::from_min_max(0.0, 90.0));
        let bad_nondegen = Curve::from(e);
        assert!(!bad_nondegen.is_degenerate(&k_fix, EFF_ZERO, None).unwrap());

        let far = Vec3::new(100.0, 100.0, 100.0);
        let err = si
            .is_point_on_curve(&k_fix, far, core::slice::from_ref(&bad_nondegen), None)
            .unwrap_err();
        assert_eq!(err.sm_status(), Some(SM_ERR_NULL_POINTER), "{err:?}");

        let mut caches_fix = DropPointCaches::default();
        let cached_err = si
            .is_point_on_curve_cached(
                &k_fix,
                far,
                core::slice::from_ref(&bad_nondegen),
                None,
                &mut caches_fix,
            )
            .unwrap_err();
        assert_eq!(
            cached_err.sm_status(),
            Some(SM_ERR_NULL_POINTER),
            "{cached_err:?}"
        );

        // An earlier matching curve short-circuits to `Ok(true)`; a
        // non-matching curve advances to the broken curve and exposes the failure.
        let valid_line = Curve::from(
            Line::create_line_segment(3, Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0), None)
                .unwrap(),
        );
        let curves = [valid_line, bad_nondegen];
        let on_line = Vec3::new(0.5, 0.0, 0.0);
        assert_eq!(
            si.is_point_on_curve(&k_fix, on_line, &curves, None),
            Ok(true)
        );
        let slice_err = si
            .is_point_on_curve(&k_fix, far, &curves, None)
            .unwrap_err();
        assert_eq!(
            slice_err.sm_status(),
            Some(SM_ERR_NULL_POINTER),
            "{slice_err:?}"
        );
    }

    /// `WR-52`: valid degenerate curves, valid non-degenerate curves, and traced
    /// Hermite spans (`is_point_on_tsect_curve`, `SmSurfaceIntersector.cpp:4195`) give
    /// the same answers as upstream for both on-curve and off-curve points.
    #[test]
    fn wr52_valid_curves_and_tsect_span_parity() {
        use crate::curve::line::Line;

        fn span_point(t: f64, pos: Vec3, deriv: Vec3, uv: Vec2) -> TsectPnt {
            let mut p = TsectPnt::new();
            p.curve_parameter = t;
            p.tangent_plane_angle_rad = 0.0;
            p.curve_pv = [pos, deriv];
            p.uv_curve_pv = [[uv, Vec2::new(1.0, 0.0)], [uv, Vec2::new(1.0, 0.0)]];
            p
        }

        let dom = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let s1 = plane([0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        let s2 = plane([0.0; 3], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]);

        let degen_pos = Vec3::new(0.25, 0.0, 0.0);
        let degen_bspline =
            Curve::from(BSplineCurve::create_degenerate_curve(3, degen_pos).unwrap());
        let degen_hermite = Curve::from(HermiteCurve::new(
            degen_pos,
            Vec3::ZERO,
            degen_pos,
            Vec3::ZERO,
            3,
        ));
        let valid_line = Curve::from(
            Line::create_line_segment(3, Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0), None)
                .unwrap(),
        );

        let prev = span_point(
            0.0,
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec2::new(0.0, 0.0),
        );
        let next = span_point(
            1.0,
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec2::new(1.0, 0.0),
        );
        let end_back = span_point(
            1.0,
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(-1.0, 0.0, 0.0),
            Vec2::new(1.0, 0.0),
        );
        let end_forward = span_point(
            1.0,
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec2::new(1.0, 0.0),
        );
        let interior = span_point(
            0.5,
            Vec3::new(0.5, 0.2, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec2::new(0.5, 0.0),
        );
        let disjoint = span_point(
            2.0,
            Vec3::new(5.0, 5.0, 0.0),
            Vec3::new(-1.0, 0.0, 0.0),
            Vec2::new(5.0, 5.0),
        );

        {
            let k = Kernel::default();
            let si = SurfaceIntersector::new(&k, &s1, &dom, &s2, &dom, false).unwrap();

            for degen in [&degen_bspline, &degen_hermite] {
                assert_eq!(
                    si.is_point_on_curve(&k, degen_pos, core::slice::from_ref(degen), None),
                    Ok(true)
                );
                assert_eq!(
                    si.is_point_on_curve(
                        &k,
                        Vec3::new(10.0, 10.0, 10.0),
                        core::slice::from_ref(degen),
                        None,
                    ),
                    Ok(false)
                );
            }

            assert_eq!(
                si.is_point_on_curve(
                    &k,
                    Vec3::new(0.5, 0.0, 0.0),
                    core::slice::from_ref(&valid_line),
                    None,
                ),
                Ok(true)
            );
            assert_eq!(
                si.is_point_on_curve(
                    &k,
                    Vec3::new(0.5, 0.5, 0.0),
                    core::slice::from_ref(&valid_line),
                    None,
                ),
                Ok(false)
            );

            assert_eq!(
                is_point_on_tsect_curve(&k, &end_back, &prev, &next, 1.0e-3),
                Ok(true)
            );
            assert_eq!(
                is_point_on_tsect_curve(&k, &end_forward, &prev, &next, 1.0e-3),
                Ok(false)
            );
            assert_eq!(
                is_point_on_tsect_curve(&k, &interior, &prev, &next, 1.0e-3),
                Ok(true)
            );
            assert_eq!(
                is_point_on_tsect_curve(&k, &disjoint, &prev, &next, 1.0e-3),
                Ok(false)
            );
        }
    }

    /// #38726: a span along x from 0 to 1 passes a point 0.01 beside its middle. Where the trace
    /// left that point the other way, the span is the far side of a loop; where it left it the
    /// span's way, or the point is within the tolerance, or one of the three has no direction of a
    /// crossing, it is not.
    #[test]
    fn a_span_the_other_way_beside_a_point_is_across_a_loop() {
        let at = |t: f64, y: f64, way: f64| {
            let mut p = TsectPnt::new();
            p.point_type = IntersectionPointType::Crossing;
            p.curve_parameter = t;
            p.curve_pv = [Vec3::new(t, y, 0.0), Vec3::new(way, 0.0, 0.0)];
            p
        };
        let k = Kernel::default();
        let (prev, next) = (at(0.0, 0.0, 1.0), at(1.0, 0.0, 1.0));
        let across = |p: &TsectPnt, tol: f64| is_point_across_tsect_loop(&k, p, &prev, &next, tol);
        assert_eq!(across(&at(0.5, 0.01, -1.0), 1e-3), Ok(true));
        assert_eq!(across(&at(0.5, 0.01, 1.0), 1e-3), Ok(false));
        assert_eq!(across(&at(0.5, 0.01, -1.0), 2e-2), Ok(false));
        let mut singular = at(0.5, 0.01, -1.0);
        singular.point_type = IntersectionPointType::Singularity;
        assert_eq!(across(&singular, 1e-3), Ok(false));
    }

    #[test]
    fn surface_global_point_solve_accepts_face_owned_surface() {
        use crate::geom::assert_array::labels::FACE_TYPE;
        use crate::geom::attribute::ObjectKey;
        use crate::geom::object::ObjectRef;
        use crate::surface::plane::Plane;

        let dom = Extent2d::from_bounds(-10.0, -10.0, 10.0, 10.0);
        let mut surface = Surface::from(Plane::new(
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            Vec2::new(1.0, 1.0),
            &dom,
        ));
        surface.set_owner(Some(ObjectRef {
            type_code: FACE_TYPE,
            key: ObjectKey(1),
        }));
        surface.set_owner_zone_tol_3d(Some(1e-5));

        let point = Vec3::new(1.5, -2.5, 0.0);
        for doing_boolean in [false, true] {
            let mut k = Kernel::default();
            k.context.set_doing_boolean(doing_boolean);
            let sols = surface_global_point_solve(&k, &surface, &dom, point, 1e-4)
                .expect("step-back point solve must not require SmFace");
            assert_eq!(sols.len(), 1);
            assert!((sols[0][0] - 1.5).abs() < 1e-12);
            assert!((sols[0][1] + 2.5).abs() < 1e-12);
        }
    }
}
