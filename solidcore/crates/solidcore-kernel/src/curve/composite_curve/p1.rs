//! `SmCompositeCurve`, part 1: the composite curve object ([`CompositeCurve`]) with
//! its segment records ([`CompositeCurveSegment`]), construction, copying, equality,
//! the curve virtuals it overrides (natural interval, knots, bounding boxes,
//! approximation by one B-spline, transformation), connecting unordered curves into
//! composites, the projected orientation of a loop of curves, the offset corner
//! builder and classifier and the sorted break-list helpers used by the offsetters
//! (unit `curve.composite_curve_p2`), the type queries of
//! `SmCompositeCurveRegion`, and the offset bookkeeping attribute
//! ([`OffsetMapAttribute`]).
//!
//! Upstream: `source/SMLib/src/SmCompositeCurve.cpp`, `source/SMLib/inc/SmCompositeCurve.h`.
//!
//! | Rust                                                   | Upstream                                              |
//! |--------------------------------------------------------|-------------------------------------------------------|
//! | [`OffsetMapAttribute`], [`OffsetMapAttribute::new`], `Clone` | `SmOffsetMapAttribute` (constructor, copy constructor, `~`) |
//! | [`OffsetMapAttribute::corner_offset`], [`OffsetMapAttribute::curve`], [`OffsetMapAttribute::other_curve`], [`OffsetMapAttribute::orig_curve`] | `GetCornerOffset`, `GetCurve`, `GetOtherCurve`, `GetOrigCurve` |
//! | [`OFFSET_MAP_ATTRIBUTE_TYPE`], [`OffsetMapAttribute::type_string`], [`OffsetMapAttribute::is_kind_of`] | `GetType`, `GetTypeString`, `IsKindOf` (`SM_COMMON`) |
//! | [`CompositeCurveSegment`], `Drop` (implicit)           | `SmCompositeCurveSegment` (data, `~`)                 |
//! | [`CompositeCurveSegment::approx_eq`]                   | `SmCompositeCurveSegment::operator==`                 |
//! | [`CompositeCurveSegment::curve`]                       | `SmCompositeCurveSegment::GetCurve`                   |
//! | [`CompositeCurveSegment::is_kind_of`]                  | `SmCompositeCurveSegment::IsKindOf` (`SM_COMMON_ONLY_BASE`) |
//! | [`REGION_TYPE`], [`REGION_TYPE_STRING`], [`REGION_CLASS_STRING`], [`region_is_kind_of`] | `SmCompositeCurveRegion::GetType`, `GetTypeString`, `GetClassString`, `IsKindOf` |
//! | [`CompositeCurve`], [`CompositeCurve::new`]            | `SmCompositeCurve`, `SmCompositeCurve(ULONG)`         |
//! | [`CompositeCurve::with_curves`]                        | `SmCompositeCurve(lDim, crCurves, bIsClosed, cpSenses, cpGaps)` |
//! | [`CompositeCurve::copy`]                               | copy constructor, `Copy`                              |
//! | `Drop` (implicit)                                      | `~SmCompositeCurve`                                   |
//! | [`TYPE`], [`TYPE_STRING`], [`CLASS_STRING`], [`is_kind_of`] | `GetType`, `GetTypeString`, `GetClassString`, `IsKindOf` |
//! | [`CompositeCurve::approx_eq`]                          | `operator==`                                          |
//! | [`CompositeCurve::segment`], [`CompositeCurve::num_segments`] | `GetCurveSegment`, `GetNumSegments`            |
//! | [`CompositeCurve::is_closed`]                          | `IsClosed`                                            |
//! | [`CompositeCurve::canonical`], [`CompositeCanonical`]  | `GetCanonical`                                        |
//! | [`CompositeCurve::natural_interval`]                   | `GetNaturalInterval`                                  |
//! | [`CompositeCurve::knots`]                              | `GetKnots`                                            |
//! | [`CompositeCurve::calculate_bounding_box`]             | `CalculateBoundingBox`                                |
//! | [`CompositeCurve::approximate_curve`], [`CompositeApproximation`] | `ApproximateCurve`                         |
//! | [`CompositeCurve::transform`]                          | `Transform`                                           |
//! | [`CompositeCurve::compute_projected_loop_orientation`] | `ComputeProjectedLoopOrientation` (static)            |
//! | [`CompositeCurve::build_composites_from_curves`], [`BuiltComposites`] | `BuildCompositesFromCurves` (static)   |
//! | `CurveItem` (private)                                  | `SmCurveItem` (constructor)                           |
//! | `flush_crv` (private)                                  | `sm_FlushCrv` (static)                                |
//! | [`convert_to_bspline_curves`]                          | `sm_convert_to_BSplineCurves` (static)                |
//! | [`create_corner`], [`CornerCurves`], [`OffsetCornerType`] | `sm_CreateCorner` (static), `SmOffsetCornerType`   |
//! | [`curve_classify`]                                     | `sm_CurveClassify` (static)                           |
//! | [`trim_first_break`], [`trim_last_break`], [`insert_sorted_breaks`] | `sm_TrimFirstBreak`, `sm_TrimLastBreak`, `sm_InsertSortedBreaks` (static) |
//!
//! Deviations:
//! - **Classifying an offset (#18514).** [`curve_classify`] discards a trimmed offset
//!   whose mid point is proved closer than `distance * (1 - SM_EFF_ZERO)` to an original
//!   curve (the distance to the solve's nearest point widened by its rounding and that
//!   point's error bound), not one whose solved distance alone is below it: an offset's
//!   mid point lies the offset distance from its own curve, and that test flipped on the
//!   distance's rounding.
//! - **Nesting.** `with_curves` and `set_segment` return `InvalidInput` when any segment curve would nest
//!   deeper than [`MAX_GEOMETRY_NESTING`](crate::surface::surface::p2::MAX_GEOMETRY_NESTING)
//!   (32; upstream fixtures nest at most 3), which bounds the recursive dispatch,
//!   cloning and dropping of nested geometry (no limit upstream).
//! - **Object model.** `SmCompositeCurve` derives from `SmCurve`; here it is the
//!   [`CurveKind::Composite`] variant of [`Curve`], whose dispatch calls the
//!   overrides ported here and runs the base-class defaults for the rest (a
//!   composite does not evaluate: `Evaluate` and `EvaluatePoint` are `SM_ERR`). The
//!   segments own their curves (`~SmCompositeCurve` deletes every segment curve);
//!   `m_bOwnsCurve` is kept as a flag. A composite made by
//!   `SmCompositeCurve(ULONG lDim)` has `m_lNumSegments = SM_UNDEF_ULONG` and no
//!   segment array (every method then reads through `NULL`); [`CompositeCurve::new`]
//!   has no segments instead.
//! - **Copies.** The copy constructor ignores the status of each segment's `Copy`
//!   and leaves a `NULL` segment curve when it fails (a Hermite curve has no `Copy`),
//!   which every later use dereferences; [`CompositeCurve::copy`] returns the error.
//!   `Clone` copies the segment curves as Rust values. `SetContext` has no
//!   counterpart (no per-object contexts).
//! - **Arguments.** Out-params become return values; `SmContext` arguments only
//!   choose where upstream allocates and are dropped, as are arguments upstream does
//!   not use (`ApproximateCurve`'s breaks and flags, the five unused tolerances of
//!   `BuildCompositesFromCurves`). `GetKnots` always computes the multiplicities and
//!   `CalculateBoundingBox` always the axis aligned box (upstream writes
//!   `*pBBox` unconditionally: a request without it is [`SolidError::InvalidInput`]).
//!   `ComputeProjectedLoopOrientation` adds to the caller's 2D box, as upstream.
//!   `BuildCompositesFromCurves` takes its curves by value: the composites own the
//!   curves they use, and the curves left out (too short) are handed back
//!   ([`BuiltComposites::unused`]).
//! - **Attributes.** A [`Curve`] carries no attribute list. `sm_CurveClassify`'s
//!   `FindAttribute(SM_AI_OFFSETMAP)` / `GetOrigCurve` becomes the caller-supplied
//!   originator curve, and `sm_convert_to_BSplineCurves`' transfer of the offset map
//!   attribute to the approximation is left to the caller. [`OffsetMapAttribute`]
//!   names its originator by [`ObjectRef`]; its `MakeCopy` and `GetMemoryUsed` belong
//!   to other units (`Clone` is the copy constructor).
//! - **Undefined behaviour upstream.** These return [`SolidError::InvalidInput`]
//!   where upstream reads or writes out of bounds: `GetKnots` of two or more segments
//!   (it reads `rKnots[GetSize()]`, one past the end, for the first transition) and
//!   any `GetKnots` with an interval (its unsigned loop `ii >= 0` never ends and
//!   reads `rKnots[ULONG_MAX]`); senses or gaps shorter than the curves and gaps for a
//!   closed composite without curves; a loop polygon without points in
//!   `ComputeProjectedLoopOrientation`; fewer senses than curves there; a chamfer
//!   corner whose trimming intersections are missing (`sSolutions[0]` of an empty
//!   array). `ApproximateCurve` dereferences the joined curve even when
//!   `CreateByJoining` failed and made none (a crash); the port returns the join's
//!   error. Approximations that are analytic curves derived from
//!   `SmBSplineCurve` (lines, ellipses, ...) join through their B-spline part.
//! - **Statuses ignored upstream.** The segments' `CalculateBoundingBox` (a failed
//!   one leaves the previous segment's boxes in place), `Transform`, `GetEnds`, the
//!   chamfer's `GlobalCurveIntersect` and `ComputeCrvsNormal`, the corner's
//!   `SetCanonical`, `Unitize` and the classifier's evaluations: the port ignores
//!   the error too, except [`SolidError::Unported`], which is always propagated.
//! - **`sm_FlushCrv`** is only reachable from `BuildCompositesFromCurves` and is
//!   ported with it (the call graph lists it as unused because another file has a
//!   static function of the same name). The linked list of `SmCurveItem`s is a
//!   vector with `next` indices.
//! - `Dump`, `Draw`, `DrawParams`, `GetMemoryUsed`, `WriteToDB`, `ReadFromDB`,
//!   `AddCurve`, `MakeCompositeNurb` and the offsetters belong to other units or are
//!   unused.
//! - **Segment bounding-box intervals (WR-34).**
//!   [`CompositeCurve::calculate_bounding_box`] stacks segment spans from the first
//!   segment's `natural_interval().min()` and maps each intersected sub-interval back
//!   onto the segment's natural interval (reversing within `[min, max]` when
//!   `!same_sense`); segment box construction and unioning are otherwise unchanged.

use crate::curve::curve::p1::ApproximateCurveOptions;
use crate::curve::curve::p1::GlobalPointSolveOptions;
use crate::curve::curve::p2::{
    at, Curve, CurveEvaluate, CurveKind, COMPOSITE_CURVE_TYPE, CURV_BASE_TYPE,
};
use crate::curve::curve::p3::compute_crvs_normal_written;
use crate::curve::curve::p8::CurveIntersectOptions;
use crate::curve::curve_cache::CurveCache;
use crate::error::curve::CurveFailure;
use crate::error::{ignored, Result, SolidError};
use crate::geom::a_object;
use crate::geom::assert_array::ObjectKey;
use crate::geom::attribute;
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::certified::{self, Bounded};
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::geom::extent3d::Extent3d;
use crate::geom::geom_utility::p1::{
    line_closest_point, line_line_closest_point, vector_project_to_plane,
};
use crate::geom::geom_utility::p2::ContinuityType;
use crate::geom::global_solver::{SolutionRequested, SolverOperation};
use crate::geom::object::{self, ObjectRef};
use crate::geom::polar_box::PolarBox;
use crate::geom::pseudo_box::PseudoBox;
use crate::geom::solution_array::{ObjectKind, SolutionObject};
use crate::geom::tol::{are_same, is_zero};
use crate::geom::vector2d::{Point2, Vec2};
use crate::geom::vector3d::{Point3, Vec3};
use crate::kernel::Kernel;
use crate::math::{max2, BIG_DOUBLE, EFF_ZERO, EFF_ZERO_SQ, EFF_ZERO_SQRT, PI};
use crate::nurbs::b_spline_curve::{
    BSplineCurve, BoundingBoxRequest, BoundingBoxes, NurbCircleParam,
};
use crate::nurbs::b_spline_curve_n_lib::TrimMode;
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::surface::surface::p2::{check_geometry_nesting, NestedGeometry};

const OP: &str = "curve::composite_curve::p1::CompositeCurve";
const OP_NEW: &str = "curve::composite_curve::p1::CompositeCurve::with_curves";
const OP_KNOTS: &str = "curve::composite_curve::p1::CompositeCurve::knots";
const OP_BOX: &str = "curve::composite_curve::p1::CompositeCurve::calculate_bounding_box";
const OP_APPROX: &str = "curve::composite_curve::p1::CompositeCurve::approximate_curve";
const OP_ORIENT: &str =
    "curve::composite_curve::p1::CompositeCurve::compute_projected_loop_orientation";
const OP_BUILD: &str = "curve::composite_curve::p1::CompositeCurve::build_composites_from_curves";
const OP_CORNER: &str = "curve::composite_curve::p1::create_corner";

// ---- type codes -----------------------------------------------------------------------

/// `SmCompositeCurve_TYPE` (`CURV_BASE_TYPE + 32`).
pub const TYPE: i64 = COMPOSITE_CURVE_TYPE;
/// `SmCompositeCurve::GetTypeString`.
pub const TYPE_STRING: &str = "SmCompositeCurve_TYPE";
/// `SmCompositeCurve::GetClassString`.
pub const CLASS_STRING: &str = "SmCompositeCurve";

/// `SmCompositeCurveRegion_TYPE` (`CURV_BASE_TYPE + 38`).
pub const REGION_TYPE: i64 = CURV_BASE_TYPE + 38;
/// `SmCompositeCurveRegion::GetTypeString`.
pub const REGION_TYPE_STRING: &str = "SmCompositeCurveRegion_TYPE";
/// `SmCompositeCurveRegion::GetClassString`.
pub const REGION_CLASS_STRING: &str = "SmCompositeCurveRegion";

/// `SmCompositeCurveSegment_TYPE` (`CURV_BASE_TYPE + 40`).
pub const SEGMENT_TYPE: i64 = CURV_BASE_TYPE + 40;
/// `SmCompositeCurveSegment::GetTypeString`.
pub const SEGMENT_TYPE_STRING: &str = "SmCompositeCurveSegment_TYPE";
/// `SmCompositeCurveSegment::GetClassString`.
pub const SEGMENT_CLASS_STRING: &str = "SmCompositeCurveSegment";

/// `SmOffsetMapAttribute_TYPE` (`CURV_BASE_TYPE + 200`).
pub const OFFSET_MAP_ATTRIBUTE_TYPE: i64 = CURV_BASE_TYPE + 200;

/// `SmCompositeCurve::IsKindOf`: `SmCompositeCurve_TYPE` or a base type of
/// `SmCurve`.
#[must_use]
pub const fn is_kind_of(t: i64) -> bool {
    t == TYPE || crate::curve::curve::p2::is_kind_of(t)
}

/// `SmCompositeCurveRegion::IsKindOf`: `SmCompositeCurveRegion_TYPE` or a base type
/// of `SmAObject`.
#[must_use]
pub const fn region_is_kind_of(t: i64) -> bool {
    t == REGION_TYPE || a_object::is_kind_of(t)
}

// ---- SmOffsetMapAttribute -------------------------------------------------------------

/// The attribute recording where an offset curve came from (`SmOffsetMapAttribute`,
/// attribute id `SM_AI_OFFSETMAP`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OffsetMapAttribute {
    /// `SmAttribute::m_lAttributeID`.
    pub attribute_id: u64,
    /// `m_bCornerOffset`: the curve is a corner (fills the gap between two offsets).
    pub corner_offset: bool,
    /// `m_bLeftHandOffset`: the curve is a left hand offset.
    pub left_hand_offset: bool,
    /// `m_lCompositeIndex`: index of the originating composite curve.
    pub composite_index: u64,
    /// `m_lCurve`: index of the originating curve in its composite.
    pub curve: u64,
    /// `m_lOtherCurve`: for a corner, the index of the other curve.
    pub other_curve: u64,
    /// `m_pOriginator`: the curve that was offset.
    pub originator: Option<ObjectRef>,
    /// `m_dApproxErr`: largest error of the offset approximation.
    pub approx_err: f64,
}

impl OffsetMapAttribute {
    /// `SmOffsetMapAttribute(lAttributeID, bCornerOffset, bLeftHandOffset,
    /// lCompositeIndex, lCurve, lOtherCurve, pOrigCurve, dApproxErr)`.
    #[must_use]
    pub const fn new(
        attribute_id: u64,
        corner_offset: bool,
        left_hand_offset: bool,
        composite_index: u64,
        curve: u64,
        other_curve: u64,
        originator: Option<ObjectRef>,
        approx_err: f64,
    ) -> Self {
        Self {
            attribute_id,
            corner_offset,
            left_hand_offset,
            composite_index,
            curve,
            other_curve,
            originator,
            approx_err,
        }
    }

    /// `GetCornerOffset`.
    #[must_use]
    pub const fn corner_offset(&self) -> bool {
        self.corner_offset
    }

    /// `GetCurve`.
    #[must_use]
    pub const fn curve(&self) -> u64 {
        self.curve
    }

    /// `GetOtherCurve`.
    #[must_use]
    pub const fn other_curve(&self) -> u64 {
        self.other_curve
    }

    /// `GetOrigCurve`.
    #[must_use]
    pub const fn orig_curve(&self) -> Option<ObjectRef> {
        self.originator
    }

    /// `GetType`.
    #[must_use]
    pub const fn type_code(&self) -> i64 {
        OFFSET_MAP_ATTRIBUTE_TYPE
    }

    /// `GetTypeString`.
    #[must_use]
    pub const fn type_string(&self) -> &'static str {
        "SmOffsetMapAttribute_TYPE"
    }

    /// `IsKindOf`: `SmOffsetMapAttribute_TYPE` or a base type of `SmAttribute`.
    #[must_use]
    pub fn is_kind_of(&self, t: i64) -> bool {
        t == OFFSET_MAP_ATTRIBUTE_TYPE
            || t == attribute::type_code::ATTRIBUTE
            || object::is_kind_of(t)
    }
}

// ---- SmCompositeCurveSegment ----------------------------------------------------------

/// One segment of a composite curve (`SmCompositeCurveSegment`).
#[derive(Debug, Clone)]
pub struct CompositeCurveSegment {
    /// `m_eTransition`: continuity at the end of this segment (`SM_CT_C0` as built).
    pub transition: ContinuityType,
    /// `m_bSameSense`: `true` takes the curve as is, `false` reversed.
    pub same_sense: bool,
    /// `m_pParentCurve`: the curve defining the segment's shape.
    pub curve: Curve,
    /// `m_dGapStart`: gap from this curve's start to the previous curve's end.
    pub gap_start: f64,
    /// `m_dGapEnd`: gap from this curve's end to the next curve's start.
    pub gap_end: f64,
    /// `m_bOwnsCurve` (the composite owns its segment curves whatever the flag says).
    pub owns_curve: bool,
}

impl CompositeCurveSegment {
    /// `GetCurve`.
    #[must_use]
    pub const fn curve(&self) -> &Curve {
        &self.curve
    }

    /// `IsKindOf` (`SM_COMMON_ONLY_BASE`): only `SmCompositeCurveSegment_TYPE`.
    #[must_use]
    pub const fn is_kind_of(t: i64) -> bool {
        t == SEGMENT_TYPE
    }

    /// `operator==`: same transition and sense, equal curves and gaps equal within
    /// `SM_IS_ZERO`.
    ///
    /// # Errors
    ///
    /// Those of [`Curve::approx_eq`] (only reached when transition and sense
    /// agree).
    pub fn approx_eq(&self, k: &Kernel, other: &Self) -> Result<bool> {
        // low work
        if core::ptr::eq(self, other) {
            return Ok(true);
        }
        Ok(self.transition == other.transition
            && self.same_sense == other.same_sense
            && self.curve.approx_eq(k, &other.curve)?
            && is_zero(self.gap_start - other.gap_start)
            && is_zero(self.gap_end - other.gap_end))
    }
}

// ---- SmCompositeCurve -----------------------------------------------------------------

/// A curve made of end-to-end connected curve segments (`SmCompositeCurve`). Its
/// parameter range stacks the segments' natural intervals end to end, starting at
/// the first segment's.
#[derive(Debug, Clone)]
pub struct CompositeCurve {
    pub(super) dim: u64,
    pub(super) segments: Vec<CompositeCurveSegment>,
    pub(super) closed: bool,
}

impl CompositeCurve {
    /// Exact evaluation copy after the caller validates the geometry depth.
    pub(crate) fn clone_exact_bounded(&self) -> Self {
        Self {
            dim: self.dim,
            segments: self
                .segments
                .iter()
                .map(|s| CompositeCurveSegment {
                    transition: s.transition,
                    same_sense: s.same_sense,
                    curve: s.curve.clone_exact_bounded(),
                    gap_start: s.gap_start,
                    gap_end: s.gap_end,
                    owns_curve: s.owns_curve,
                })
                .collect(),
            closed: self.closed,
        }
    }
}

/// [`CompositeCurve::canonical`]: the data the composite was built from
/// (`GetCanonical`).
#[derive(Debug, Clone)]
pub struct CompositeCanonical<'a> {
    /// `rlDimension`.
    pub dim: u64,
    /// `rCurves`: the segment curves (not copies).
    pub curves: Vec<&'a Curve>,
    /// `rbClosed`.
    pub closed: bool,
    /// `pSenses`: the sense of each curve.
    pub senses: Vec<bool>,
}

/// Result of [`CompositeCurve::approximate_curve`].
#[derive(Debug, Clone)]
pub struct CompositeApproximation {
    /// `rpNewBSplineCurve`: the joined approximation, `None` when the join is not a
    /// valid curve (C0 in its interior).
    pub curve: Option<BSplineCurve>,
    /// `rdMaxGap3d`: the largest interior end gap or segment approximation error.
    pub max_gap: f64,
}

/// Result of [`CompositeCurve::build_composites_from_curves`].
#[derive(Debug, Clone)]
pub struct BuiltComposites {
    /// `rComposites`: the composite curves, in the order they were closed off.
    pub composites: Vec<CompositeCurve>,
    /// The input curves no composite uses (shorter than the same point tolerance;
    /// upstream leaves them with the caller), in input order.
    pub unused: Vec<Curve>,
    /// For each composite, where each of its segments came from, in segment order: the
    /// input curve's index, or `None` for a line the builder put across a gap (not upstream:
    /// the skin's trace, tangency-labs/solidcraft#13632).
    pub sources: Vec<Vec<Option<usize>>>,
}

impl CurveEvaluate for CompositeCurve {
    fn dim(&self) -> u64 {
        self.dim
    }

    fn natural_interval(&self) -> Extent1d {
        Self::natural_interval(self)
    }

    fn evaluate(
        &self,
        _k: &Kernel,
        _t: f64,
        _num_derivs: usize,
        _from_left: bool,
        _non_zero_tangents: bool,
    ) -> Result<Vec<Vec3>> {
        // SmCurve::Evaluate (not overridden)
        Err(SolidError::curve(OP, CurveFailure::NoEvaluationOfItsOwn))
    }

    fn evaluate_point(&self, _k: &Kernel, _t: f64) -> Result<Point3> {
        // SmCurve::EvaluatePoint (not overridden)
        Err(SolidError::curve(OP, CurveFailure::NoEvaluationOfItsOwn))
    }

    fn is_closed_virtual(&self, _k: &Kernel, _interval: &Extent1d, _tol: f64) -> Result<bool> {
        Ok(Self::is_closed(self))
    }
}

impl CompositeCurve {
    /// An exact evaluation copy of every segment, including its owner and flags.
    /// `depth` is the segments' depth in the shared `MAX_GEOMETRY_NESTING` (32) geometry traversal.
    pub(crate) fn clone_for_evaluation(&self, depth: usize) -> Result<Self> {
        let segments = self
            .segments
            .iter()
            .map(|s| {
                Ok(CompositeCurveSegment {
                    transition: s.transition,
                    same_sense: s.same_sense,
                    curve: s.curve.clone_for_evaluation_depth(depth)?,
                    gap_start: s.gap_start,
                    gap_end: s.gap_end,
                    owns_curve: s.owns_curve,
                })
            })
            .collect::<Result<_>>()?;
        Ok(Self {
            dim: self.dim,
            segments,
            closed: self.closed,
        })
    }

    /// `SmCompositeCurve(ULONG lDim)`: a composite of dimension `dim` without
    /// segments (see the module docs).
    #[must_use]
    pub const fn new(dim: u64) -> Self {
        Self {
            dim,
            segments: Vec::new(),
            closed: false,
        }
    }

    /// `SmCompositeCurve(lDimension, crCurves, bIsClosed, cpSenses, cpGaps)`: one
    /// segment per curve, in order, with transition `SM_CT_C0`. `senses[i]` is the
    /// sense of curve `i` (all `true` when `None`). With `gaps` (the gap from each
    /// curve's end to the next curve's start), each segment's start gap is the
    /// previous end gap (the last one for a closed composite, `SM_BIG_DOUBLE` for the
    /// first segment of an open one); without, every gap is `0`.
    ///
    /// # Errors
    ///
    /// `InvalidInput` for fewer senses or gaps than curves, or gaps for a closed
    /// composite without curves (upstream reads past the arrays), or when a curve
    /// nests deeper than
    /// [`MAX_GEOMETRY_NESTING`](crate::surface::surface::p2::MAX_GEOMETRY_NESTING) - 1.
    pub fn with_curves(
        dim: u64,
        curves: Vec<Curve>,
        closed: bool,
        senses: Option<&[bool]>,
        gaps: Option<&[f64]>,
    ) -> Result<Self> {
        let n = curves.len();
        if senses.is_some_and(|s| s.len() < n) {
            return Err(SolidError::invalid_input(
                OP_NEW,
                "fewer senses than curves",
            ));
        }
        if gaps.is_some_and(|g| g.len() < n) {
            return Err(SolidError::invalid_input(OP_NEW, "fewer gaps than curves"));
        }
        for curve in &curves {
            check_geometry_nesting(NestedGeometry::Curve(curve), 1, OP_NEW)?;
        }

        // for every curve segment - load the SmCompositeCurveSegment object
        let mut segments: Vec<CompositeCurveSegment> = curves
            .into_iter()
            .enumerate()
            .map(|(i, curve)| {
                let same_sense = senses.and_then(|s| s.get(i).copied()).unwrap_or(true);
                CompositeCurveSegment {
                    transition: ContinuityType::C0,
                    same_sense,
                    curve,
                    gap_start: 0.0,
                    gap_end: 0.0,
                    owns_curve: false,
                }
            })
            .collect();

        // when given gaps - load the gap values
        if let Some(gaps) = gaps {
            let mut prev_gap = if closed {
                *n.checked_sub(1).and_then(|i| gaps.get(i)).ok_or_else(|| {
                    SolidError::invalid_input(OP_NEW, "gaps for a closed composite without curves")
                })?
            } else {
                BIG_DOUBLE
            };
            for (seg, &gap) in segments.iter_mut().zip(gaps) {
                seg.gap_start = prev_gap;
                prev_gap = gap;
                seg.gap_end = gap;
            }
        }

        Ok(Self {
            dim,
            segments,
            closed,
        })
    }

    /// Image-space dimension (`GetDim`).
    #[must_use]
    pub const fn dim(&self) -> u64 {
        self.dim
    }

    /// The segments, in order.
    #[must_use]
    pub fn segments(&self) -> &[CompositeCurveSegment] {
        &self.segments
    }

    /// Replaces segment `index` (the checked replacement for mutable segment access).
    ///
    /// # Errors
    ///
    /// `InvalidInput` for an out-of-range index or when the segment's curve nests
    /// deeper than
    /// [`MAX_GEOMETRY_NESTING`](crate::surface::surface::p2::MAX_GEOMETRY_NESTING) - 1.
    /// The composite is left unchanged on error.
    pub fn set_segment(&mut self, index: usize, segment: CompositeCurveSegment) -> Result<()> {
        const OP_SET: &str = "curve::composite_curve::p1::CompositeCurve::set_segment";
        let slot = self
            .segments
            .get_mut(index)
            .ok_or_else(|| SolidError::invalid_input(OP_SET, "segment index out of range"))?;
        check_geometry_nesting(NestedGeometry::Curve(&segment.curve), 1, OP_SET)?;
        *slot = segment;
        Ok(())
    }

    /// The B-spline curve of segment `index`, mutable in place; `None` out of range
    /// or for another curve kind. A B-spline owns no nested geometry, so editing it
    /// cannot break the nesting bound, and the segment curve keeps its owner.
    pub(crate) fn segment_b_spline_mut(&mut self, index: usize) -> Option<&mut BSplineCurve> {
        match self.segments.get_mut(index)?.curve.kind_mut() {
            CurveKind::BSpline(curve) => Some(curve),
            _ => None,
        }
    }

    /// `GetNumSegments`.
    #[must_use]
    pub fn num_segments(&self) -> usize {
        self.segments.len()
    }

    /// `GetCurveSegment`: segment `index`, `None` out of range.
    #[must_use]
    pub fn segment(&self, index: usize) -> Option<&CompositeCurveSegment> {
        self.segments.get(index)
    }

    /// `IsClosed` (the interval and tolerance are ignored): whether the last curve
    /// connects to the first.
    #[must_use]
    pub const fn is_closed(&self) -> bool {
        self.closed
    }

    /// `GetCanonical`: dimension, segment curves, closedness and senses.
    #[must_use]
    pub fn canonical(&self) -> CompositeCanonical<'_> {
        CompositeCanonical {
            dim: self.dim,
            curves: self.segments.iter().map(|s| &s.curve).collect(),
            closed: self.closed,
            senses: self.segments.iter().map(|s| s.same_sense).collect(),
        }
    }

    /// The copy constructor (and `Copy`): every segment curve copied with
    /// [`Curve::copy`].
    ///
    /// # Errors
    ///
    /// Those of [`Curve::copy`] (upstream ignores them and keeps a `NULL` segment).
    pub fn copy(&self, k: &Kernel) -> Result<Self> {
        let mut segments = Vec::with_capacity(self.segments.len());
        for s in &self.segments {
            segments.push(CompositeCurveSegment {
                transition: s.transition,
                same_sense: s.same_sense,
                curve: s.curve.copy(k)?,
                gap_start: s.gap_start,
                gap_end: s.gap_end,
                owns_curve: false,
            });
        }
        Ok(Self {
            dim: self.dim,
            segments,
            closed: self.closed,
        })
    }

    /// `operator==` (after the base check of type and dimension): same segment
    /// count and closedness, and equal segments.
    ///
    /// # Errors
    ///
    /// Those of [`CompositeCurveSegment::approx_eq`] (every segment is compared).
    pub fn approx_eq(&self, k: &Kernel, other: &Self) -> Result<bool> {
        // low work
        if core::ptr::eq(self, other) {
            return Ok(true);
        }

        // first check the base
        let mut rtn = self.dim == other.dim;

        if rtn {
            // check equivalence of these objects
            rtn = self.segments.len() == other.segments.len() && self.closed == other.closed;

            // check segments (upstream ANDs every comparison, no short cut)
            if rtn {
                for (a, b) in self.segments.iter().zip(&other.segments) {
                    let same = a.approx_eq(k, b)?;
                    rtn &= same;
                }
            }
        }
        Ok(rtn)
    }

    /// `GetNaturalInterval`: the first segment's natural interval lengthened by the
    /// lengths of the others; the uninitialised interval without segments.
    #[must_use]
    pub fn natural_interval(&self) -> Extent1d {
        // no work - no segments
        let Some((first, rest)) = self.segments.split_first() else {
            return Extent1d::new();
        };

        let seg_ivl = first.curve.natural_interval();
        let mut ivl = Extent1d::from_min_max(seg_ivl.min(), seg_ivl.max());

        // for every subsequent interval
        for s in rest {
            let seg_ivl = s.curve.natural_interval();

            // increment the effective interval (status ignored upstream)
            let _ = ivl.set_min_max(ivl.min(), ivl.max() + seg_ivl.length());
        }
        ivl
    }

    /// `GetKnots`: the first segment's unique knots and multiplicities; without
    /// segments, none.
    ///
    /// # Errors
    ///
    /// Those of the segments' [`Curve::knots`]; `InvalidInput` for two or more
    /// segments or with `interval` (upstream reads out of bounds, see the module
    /// docs).
    pub fn knots(&self, k: &Kernel, interval: Option<&Extent1d>) -> Result<(Vec<f64>, Vec<usize>)> {
        // no work - no segments
        let Some((first, rest)) = self.segments.split_first() else {
            return Ok((Vec::new(), Vec::new()));
        };

        let (knots, mults) = first.curve.knots(k, interval)?;

        // for every subsequent interval
        if let Some(this) = rest.first() {
            // next segment knots
            this.curve.knots(k, None)?;

            // knot offset: upstream reads rKnots[GetSize()], one past the end
            return Err(SolidError::invalid_input(
                OP_KNOTS,
                "two or more segments: upstream reads the knot array past its end",
            ));
        }

        // trim output to OptIvl: the unsigned loop `ii >= 0` never ends
        if interval.is_some() {
            return Err(SolidError::invalid_input(
                OP_KNOTS,
                "interval given: upstream's unsigned loop reads past the knot array",
            ));
        }
        Ok((knots, mults))
    }

    /// The union of the segments' [`crate::curve::curve::Curve::certified_bounding_box`]es over the parts of
    /// `interval` they cover, as [`Self::calculate_bounding_box`] maps them (not upstream);
    /// `None` when a covered segment has none.
    ///
    /// # Errors
    ///
    /// Those of the segments' boxes.
    pub(crate) fn certified_bounding_box(
        &self,
        k: &Kernel,
        interval: &Extent1d,
    ) -> Result<Option<Extent3d>> {
        let mut bbox = Extent3d::new();
        bbox.init();
        let mut next_comp_start: Option<f64> = None;
        for s in &self.segments {
            let tgt_ivl = fixed_segment_target_interval(
                s.curve.natural_interval(),
                s.same_sense,
                *interval,
                &mut next_comp_start,
            );
            if tgt_ivl.has_negative_length() {
                continue;
            }
            let Some(segment) = s.curve.certified_bounding_box(k, &tgt_ivl)? else {
                return Ok(None);
            };
            bbox = bbox.union(&segment);
        }
        Ok(Some(bbox))
    }

    /// `CalculateBoundingBox`: the union of the segments' boxes over `interval`.
    ///
    /// Each valid segment's composite span is stacked end to end starting at the first
    /// segment's `natural_interval().min()` (matching [`Self::natural_interval`] and
    /// [`Self::make_composite_nurb`]), intersected with `interval`, and mapped back onto
    /// the segment's own natural interval (reversing within `[min, max]` when
    /// `!same_sense`) before querying the segment's boxes; segment box evaluation and
    /// unioning (including [`PolarBox`] tangent sense on reversed segments) are otherwise
    /// unchanged (`WR-34`, `#2135`; upstream shifts each segment's natural interval by
    /// the summed lengths of the previous segments, starting at `0`, and takes the
    /// segment's boxes over that shifted interval directly).
    ///
    /// The axis aligned box starts uninitialised, the pseudo box initialised and the
    /// polar box reset; the first pseudo union takes the segment box's basis.
    ///
    /// # Errors
    ///
    /// `InvalidInput` when `req.normal` is false (upstream writes `*pBBox`
    /// regardless); those of the polar box union; [`SolidError::Unported`] from the
    /// segments.
    pub fn calculate_bounding_box(
        &self,
        k: &Kernel,
        interval: &Extent1d,
        req: BoundingBoxRequest,
        expand: bool,
    ) -> Result<BoundingBoxes> {
        if !req.normal {
            return Err(SolidError::invalid_input(
                OP_BOX,
                "the axis aligned box is always written upstream",
            ));
        }

        // init output
        let mut bbox = Extent3d::new();
        bbox.init();
        let mut pseudo = PseudoBox::new();
        pseudo.init();
        let mut polar = PolarBox::new();
        polar.reset();

        // locals
        let mut first_union = true;
        let mut this_bbox = Extent3d::new();
        let mut this_pseudo = PseudoBox::new();
        let mut this_polar = PolarBox::new();
        let mut next_comp_start: Option<f64> = None;

        // for every interval
        for s in &self.segments {
            let tgt_ivl = fixed_segment_target_interval(
                s.curve.natural_interval(),
                s.same_sense,
                *interval,
                &mut next_comp_start,
            );

            // when TgtIvl is not negative
            if !tgt_ivl.has_negative_length() {
                // get its bounding boxes (status ignored upstream)
                if let Some(b) = ignored(s.curve.calculate_bounding_box(k, &tgt_ivl, req, expand))?
                {
                    if let Some(n) = b.normal {
                        this_bbox = n;
                    }
                    if let Some(p) = b.pseudo {
                        this_pseudo = p;
                    }
                    if let Some(p) = b.polar {
                        this_polar = p;
                    }
                }

                // union bounding boxes
                bbox = bbox.union(&this_bbox);
                if req.pseudo {
                    let basis = if first_union {
                        *this_pseudo.basis()
                    } else {
                        *pseudo.basis()
                    };
                    let current = pseudo;
                    current.union_into(&this_pseudo, &basis, &mut pseudo);
                }
                if req.polar {
                    polar.union_assign(&this_polar)?;
                }

                // mark state - done with first union
                first_union = false;
            }
        }

        Ok(BoundingBoxes {
            normal: Some(bbox),
            pseudo: req.pseudo.then_some(pseudo),
            polar: req.polar.then_some(polar),
        })
    }

    /// `ApproximateCurve`: every segment approximated by a B-spline
    /// ([`convert_to_bspline_curves`] with `approx_tol_3d`, B-splines copied, not
    /// matching the parameterisation), joined into one curve
    /// ([`BSplineCurve::create_by_joining`]); a joined curve that is not valid
    /// (typically C0 in its interior) is dropped. The maximum gap is the largest of
    /// the interior end gaps and the segment approximation errors.
    ///
    /// # Errors
    ///
    /// Those of the join (upstream then dereferences a `NULL` curve) and of the
    /// joined curve's `AssertValid`; [`SolidError::Unported`] from the segment
    /// approximations.
    pub fn approximate_curve(
        &self,
        k: &Kernel,
        approx_tol_3d: f64,
    ) -> Result<CompositeApproximation> {
        // init output
        let mut max_gap = 0.0;

        // locals
        let n = self.segments.len();
        let mut min_cont_type = ContinuityType::CInfinity;
        let mut orig_segments: Vec<&Curve> = Vec::with_capacity(n);

        // gather the segments
        for (ii, s) in self.segments.iter().enumerate() {
            // build segment array
            orig_segments.push(&s.curve);

            // min continuity
            if ii + 1 < n && (s.transition as i32) < (min_cont_type as i32) {
                min_cont_type = s.transition;
            }

            // max gap
            if ii + 1 < n && s.gap_end > max_gap {
                max_gap = s.gap_end;
            }
        }

        // approximate every segment as a BSpline
        let (mut approx_segments, gaps) =
            convert_to_bspline_curves(k, &orig_segments, approx_tol_3d, false, true)?;

        // max achieved tol (entries past the approximations made read the zeros
        // upstream's array was cleared to)
        for ii in 0..n {
            let g = gaps.get(ii).copied().unwrap_or(0.0);
            if g > max_gap {
                max_gap = g;
            }
        }

        // join the Approximations as a single curve
        let mut bsplines = Vec::with_capacity(approx_segments.len());
        for c in approx_segments.drain(..) {
            bsplines.push(bspline_part(c)?);
        }
        let joined = BSplineCurve::create_by_joining(&mut bsplines, None)?;

        // check for valid curve - many might be C0 in their interiors
        let valid = joined.assert_valid(k, None, false, ObjectKey(0))?;
        Ok(CompositeApproximation {
            curve: valid.then_some(joined),
            max_gap,
        })
    }

    /// `Transform`: every segment curve rotated and moved by `rotate_n_move` after
    /// the optional scale; nothing for the identity.
    ///
    /// # Errors
    ///
    /// [`SolidError::Unported`] from the segments (their other failures are ignored,
    /// as upstream).
    pub fn transform(
        &mut self,
        k: &Kernel,
        rotate_n_move: &Axis2Placement,
        scale: Option<Vec3>,
    ) -> Result<()> {
        self.transform_at_depth(k, rotate_n_move, scale, 0)
    }

    pub(crate) fn transform_at_depth(
        &mut self,
        k: &Kernel,
        rotate_n_move: &Axis2Placement,
        scale: Option<Vec3>,
        depth: usize,
    ) -> Result<()> {
        let identity_scale = Vec3::new(1.0, 1.0, 1.0);

        // no work - identity transform
        if rotate_n_move.is_identity(EFF_ZERO) && scale.is_none_or(|s| s.approx_eq(identity_scale))
        {
            return Ok(());
        }

        for s in &mut self.segments {
            ignored(
                s.curve
                    .transform_at_depth(k, rotate_n_move, scale, depth + 1),
            )?;
        }
        Ok(())
    }

    /// `ComputeProjectedLoopOrientation`: the orientation of the loop of `curves`
    /// (curve `i` taken reversed when `senses[i]` is false) projected along
    /// `normal`. Each of three passes samples the curves (linear curves by their end
    /// points, others by tessellation to 10, 1 and 0.1 degrees; curves that fail to
    /// tessellate are skipped), sums the signed area of the polygon about its first
    /// point and compares it with a rough area of the polygon's box: a ratio above
    /// `0.01` (`1e-6` in the last pass) is counter-clockwise ([`OrientType::Same`]),
    /// below its negative clockwise ([`OrientType::Opposite`]); a ratio changing sign
    /// between passes, or no decision, is [`OrientType::Unknown`] (zero area). With
    /// `bounds`, every sample's `(x, y)` is added to it.
    ///
    /// # Errors
    ///
    /// Those of the end point evaluations; `InvalidInput` for fewer senses than
    /// curves or an empty polygon (upstream reads past the arrays);
    /// [`SolidError::Unported`] from the linearity test and the tessellation.
    pub fn compute_projected_loop_orientation(
        k: &Kernel,
        curves: &[Curve],
        senses: &[bool],
        normal: Vec3,
        mut bounds: Option<&mut Extent2d>,
    ) -> Result<OrientType> {
        // locals
        let mut bsc_poly: Vec<Point3> = Vec::new();
        let mut angle_deg = 100.0;

        // (see below)
        let mut prev_ratio = 0.0;

        // Do 3 iterations, getting a more accurate tessellation each time.
        for iter in 0..3u32 {
            // init locals - reduce angle limit
            let mut polygon: Vec<Point3> = Vec::new();
            bsc_poly.clear();
            angle_deg /= 10.0; // For a more accurate tessellation.

            // Tessellate every curve.
            for (this_curve, bsc) in curves.iter().enumerate() {
                // For lines, we need only the two end points.
                if bsc.is_linear(k, EFF_ZERO, false)?.linear {
                    let ivl = bsc.natural_interval();
                    let p0 = bsc.evaluate_point(k, ivl.min())?;
                    bsc_poly.clear();
                    bsc_poly.push(p0);
                    let p1 = bsc.evaluate_point(k, ivl.max())?;
                    bsc_poly.push(p1);
                } else {
                    // tesselate curve to current dAngleDeg - skip failures
                    match bsc.tessellate(k, &bsc.natural_interval(), 0.0, angle_deg, 3) {
                        Ok(t) => bsc_poly = t.points,
                        Err(e) if e.is_unported_or_cancelled() => return Err(e),
                        Err(_) => continue,
                    }
                }

                // when asked - build UVBoundingBox of all SamplePoints
                if let Some(b) = bounds.as_deref_mut() {
                    for p in &bsc_poly {
                        b.add_point(Point2::new(p.x, p.y));
                    }
                }

                // add every CurveSamplePoints found to growing polygon
                let sense = *senses.get(this_curve).ok_or_else(|| {
                    SolidError::invalid_input(OP_ORIENT, "fewer senses than curves")
                })?;
                if sense {
                    polygon.extend_from_slice(&bsc_poly);
                } else {
                    // Opposite orientation of curve
                    polygon.extend(bsc_poly.iter().rev());
                }
            }

            // Check polygon has more than 3 points (an assertion upstream)
            let num_points = polygon.len();
            let Some((&first, rest)) = polygon.split_first() else {
                return Err(SolidError::invalid_input(OP_ORIENT, "empty loop polygon"));
            };

            // We're going to calculate a 3d bounding box, to compare against our
            // calculated loop area (to make a relative check instead of absolute).
            let mut bbox = Extent3d::new();

            // We'll also need to know which is the smallest component of the
            // direction vector.
            let mut smallest_component = 0;
            let mut smallest_val = normal.x.abs();
            if normal.y.abs() < smallest_val {
                smallest_component = 1;
                smallest_val = normal.y.abs();
            }
            if normal.z.abs() < smallest_val {
                smallest_component = 2;
            }

            // init polygon walk parameters
            let mut total_area = 0.0;
            let point1 = first;

            // Accumulate bounding box.
            bbox.add_point(point1);

            // use a point near the polygon: the start point
            let base_pt = first;

            let vec1 = point1 - base_pt;
            let mut vec1_proj = vector_project_to_plane(vec1, normal);

            // For every pair of polygon points - total the polygon area.
            for &point2 in rest {
                bbox.add_point(point2);
                let vec2 = point2 - base_pt;
                let vec2_proj = vector_project_to_plane(vec2, normal);

                // twice the signed area of the triangle base point, point1, point2
                let cross = vec1_proj.cross(vec2_proj);
                total_area += cross.dot(normal);

                // continue the walk
                vec1_proj = vec2_proj;
            }

            // the box 'area': extent along the direction most nearly perpendicular
            // to the normal times the diagonal of the other two (as upstream, the
            // third case pairs X with Z)
            let (extent, diagonal) = match smallest_component {
                0 => (bbox.x_length(), Vec2::new(bbox.y_length(), bbox.z_length())),
                1 => (bbox.y_length(), Vec2::new(bbox.z_length(), bbox.x_length())),
                _ => (bbox.z_length(), Vec2::new(bbox.x_length(), bbox.z_length())),
            };

            // If either dimension of the bounding box is 'zero', then the area is zero.
            let tol1 = EFF_ZERO;
            let diag_len = diagonal.length();
            let box_area = if extent > tol1 && diag_len > tol1 {
                extent * diag_len
            } else {
                0.0
            };

            let tol2 = EFF_ZERO_SQ * num_points as f64;
            let ratio = if box_area > total_area.abs() * tol2 {
                total_area / box_area
            } else {
                0.0
            };

            // the sampling is noisy: a big tolerance first, a tight one at the end
            let mut tol3 = 0.01;
            if iter >= 2 {
                tol3 = 0.000_001;
            }

            // a sign change between iterations means zero area
            if iter > 0 && ratio * prev_ratio < 0.0 {
                return Ok(OrientType::Unknown);
            }
            prev_ratio = ratio;

            if ratio > tol3 {
                return Ok(OrientType::Same); // Positive means CCW.
            } else if ratio < -tol3 {
                return Ok(OrientType::Opposite);
            }
        }

        // the loop has zero area
        Ok(OrientType::Unknown)
    }

    /// `BuildCompositesFromCurves`: connects unordered `curves` into composite
    /// curves (each 3D) by their closest end points. Starting from the first unused
    /// curve, the curve with the closest end to the chain's end is appended (taken
    /// reversed when its end is the closer), then to the chain's start; a gap above
    /// the largest tolerance (`distance_to_create_line` when positive, else
    /// `same_point_tolerance`) is not bridged. A finished chain becomes one or more
    /// composites (`sm_FlushCrv`): gaps below `same_point_tolerance` are kept as
    /// they are, gaps below `distance_to_create_line` (when not `0`) get a line
    /// segment, a chain ends at a gap of at least the largest tolerance and is
    /// closed when its end is within that tolerance of its start; a single curve
    /// shorter than `same_point_tolerance` (5-sample length) is left out.
    ///
    /// # Errors
    ///
    /// `SM_ERR` for `same_point_tolerance <= 0` or a non-zero
    /// `distance_to_create_line` not above it; those of the lengths and the gap
    /// lines; [`SolidError::Unported`] from the end points.
    pub fn build_composites_from_curves(
        k: &Kernel,
        curves: Vec<Curve>,
        same_point_tolerance: f64,
        distance_to_create_line: f64,
    ) -> Result<BuiltComposites> {
        // check input
        if same_point_tolerance <= 0.0 {
            return Err(SolidError::curve(
                OP_BUILD,
                CurveFailure::SamePointToleranceNotPositive {
                    tolerance: same_point_tolerance,
                },
            ));
        }
        if !(distance_to_create_line == 0.0 || distance_to_create_line > same_point_tolerance) {
            return Err(SolidError::curve(
                OP_BUILD,
                CurveFailure::LineDistanceNotAboveTolerance {
                    distance: distance_to_create_line,
                    tolerance: same_point_tolerance,
                },
            ));
        }

        // Get the max input tolerance.
        let tol = if distance_to_create_line > 0.0 {
            distance_to_create_line
        } else {
            same_point_tolerance
        };

        // init output
        let mut composites: Vec<CompositeCurve> = Vec::new();
        let mut sources: Vec<Vec<Option<usize>>> = Vec::new();

        let total = curves.len();
        if total == 0 {
            return Ok(BuiltComposites {
                composites,
                unused: Vec::new(),
                sources: Vec::new(),
            });
        }

        // create an array of link-list curve objects
        let mut items: Vec<CurveItem> = Vec::new();
        for c in curves {
            // (status ignored upstream: GetEnds returns void)
            let ends = ignored(c.ends(k))?;
            let mut item = CurveItem::new(c);
            if let Some(e) = ends {
                item.start = e.start;
                item.end = e.end;
            }
            items.push(item);
        }

        // while loop locals
        let mut l_end = 0u32; // 0 = append at the end, 1 = at the start
        let mut head: Option<usize> = None; // sListHead.m_pNext
        let mut insert_before = false;
        let mut reverse = false;
        let mut done = false;

        // Point ListHead->Next to pList[0] and set while pointers
        append_after_head(&mut items, &mut head, 0)?;
        item_mut(&mut items, 0)?.used = true;
        let mut start = 0usize;
        let mut end = 0usize;

        // while curves are not yet placed into an ordered link list
        while !done {
            let mut min_dist = BIG_DOUBLE;
            let mut found: Option<usize> = None;

            let start_pt = item(&items, start)?.start;
            let end_pt = item(&items, end)?.end;

            // for every curve - find the best curve (smallest end-gap)
            for (i, ci) in items.iter().enumerate() {
                // skip marked items
                if ci.used {
                    continue;
                }

                if l_end == 0 {
                    // this curve's start closer to the list end
                    let d = ci.start.distance(end_pt);
                    if d < min_dist {
                        insert_before = false;
                        min_dist = d;
                        reverse = false;
                        found = Some(i);
                    }
                    // this curve's end closer to the list end
                    let d = ci.end.distance(end_pt);
                    if d < min_dist {
                        insert_before = false;
                        min_dist = d;
                        reverse = true;
                        found = Some(i);
                    }
                } else {
                    // this curve's start closer to the list start
                    let d = ci.start.distance(start_pt);
                    if d < min_dist {
                        insert_before = true;
                        min_dist = d;
                        reverse = true;
                        found = Some(i);
                    }
                    // this curve's end closer to the list start
                    let d = ci.end.distance(start_pt);
                    if d < min_dist {
                        insert_before = true;
                        min_dist = d;
                        reverse = false;
                        found = Some(i);
                    }
                }
            }

            // skip out of tolerance ends
            if min_dist > tol {
                found = None;
            }

            // no curve at the end boundary - try the start boundary
            if found.is_none() && l_end == 0 {
                l_end = 1;
                continue;
            }

            let Some(f) = found else {
                // Flush the curve and reinitialize the list
                flush_crv(
                    k,
                    &mut items,
                    &mut head,
                    tol,
                    same_point_tolerance,
                    distance_to_create_line,
                    &mut composites,
                    &mut sources,
                )?;

                // Now look for 1st remaining curve segment to start another composite
                if let Some(kk) = items.iter().position(|c| !c.used) {
                    head = Some(kk);
                    item_mut(&mut items, kk)?.used = true;
                    start = kk;
                    end = kk;
                }

                // exit case - no new segments found to start another composite curve
                done = head.is_none();

                l_end = 0;
                continue;
            };

            // remember the segment has been used
            let fi = item_mut(&mut items, f)?;
            fi.used = true;

            // When curve segment needs to be reversed - reverse its data
            if reverse {
                fi.sense = false;
                core::mem::swap(&mut fi.start, &mut fi.end);
            }

            if insert_before {
                // appended to start - insert segment after the list head
                fi.dist_to_next = min_dist;
                append_after_head(&mut items, &mut head, f)?;
                start = f;
            } else {
                // appended to end - insert segment after pEnd
                item_mut(&mut items, end)?.dist_to_next = min_dist;
                append_after(&mut items, end, f)?;
                end = f;
            }
        }

        // the curves no composite took stay with the caller
        let unused = items.into_iter().filter_map(|c| c.curve).collect();
        Ok(BuiltComposites {
            composites,
            unused,
            sources,
        })
    }
}

// ---- BuildCompositesFromCurves helpers ------------------------------------------------

/// A linked-list node of `BuildCompositesFromCurves` (`SmCurveItem`); the curve
/// moves into a composite when one is built from it.
#[derive(Debug)]
struct CurveItem {
    /// `m_pCurve`.
    curve: Option<Curve>,
    /// `m_bSense`.
    sense: bool,
    /// `m_Start`.
    start: Point3,
    /// `m_End`.
    end: Point3,
    /// `m_pNext`.
    next: Option<usize>,
    /// `m_DistToNext`.
    dist_to_next: f64,
    /// `m_bUsed`.
    used: bool,
}

impl CurveItem {
    /// `SmCurveItem()` holding `curve`; the end points are undefined.
    const fn new(curve: Curve) -> Self {
        Self {
            curve: Some(curve),
            sense: true,
            start: Vec3::UNDEF,
            end: Vec3::UNDEF,
            next: None,
            dist_to_next: BIG_DOUBLE,
            used: false,
        }
    }
}

fn item(items: &[CurveItem], i: usize) -> Result<&CurveItem> {
    items
        .get(i)
        .ok_or_else(|| SolidError::invalid_input(OP_BUILD, "curve item index out of range"))
}

fn item_mut(items: &mut [CurveItem], i: usize) -> Result<&mut CurveItem> {
    items
        .get_mut(i)
        .ok_or_else(|| SolidError::invalid_input(OP_BUILD, "curve item index out of range"))
}

/// `AppendSeg(&sListHead, new)`.
fn append_after_head(items: &mut [CurveItem], head: &mut Option<usize>, new: usize) -> Result<()> {
    item_mut(items, new)?.next = *head;
    *head = Some(new);
    Ok(())
}

/// `AppendSeg(seg, new)`.
fn append_after(items: &mut [CurveItem], seg: usize, new: usize) -> Result<()> {
    let after = item(items, seg)?.next;
    item_mut(items, new)?.next = after;
    item_mut(items, seg)?.next = Some(new);
    Ok(())
}

/// A curve moved out of its list item (each item is flushed once).
fn take_curve(items: &mut [CurveItem], i: usize) -> Result<Curve> {
    item_mut(items, i)?
        .curve
        .take()
        .ok_or_else(|| SolidError::invalid_input(OP_BUILD, "curve listed twice"))
}

/// `sm_FlushCrv`: turns the linked list after `head` into composite curves (see
/// [`CompositeCurve::build_composites_from_curves`]) and empties it.
fn flush_crv(
    k: &Kernel,
    items: &mut [CurveItem],
    head: &mut Option<usize>,
    tol: f64,
    same_point_tolerance: f64,
    distance_to_create_line: f64,
    composites: &mut Vec<CompositeCurve>,
    sources: &mut Vec<Vec<Option<usize>>>,
) -> Result<()> {
    // locals: the curves (by item), senses and gaps of the composite being built,
    // and the line segments filling gaps (by position)
    let mut curves: Vec<Pending> = Vec::new();
    let mut senses: Vec<bool> = Vec::new();
    let mut gaps: Vec<f64> = Vec::new();
    let mut first: Option<usize> = None;
    let mut curr: Option<usize> = None; // None is the list head

    loop {
        let next_of_curr = match curr {
            None => *head,
            Some(c) => item(items, c)?.next,
        };
        // while curve remains open
        let Some(c) = next_of_curr else {
            break;
        };

        let mut next: Option<usize> = None;
        let mut create_composite = false;
        let mut is_closed = false;

        // increment curr: curr is the last curve in the linked-list
        curr = Some(c);

        // add next curve segment to arrays
        curves.push(Pending::Item(c));
        senses.push(item(items, c)?.sense);

        // remember the first curve segment
        if curves.len() == 1 {
            first = Some(c);
        }

        let dist_to_next = item(items, c)?.dist_to_next;
        if dist_to_next < tol {
            // let next be the next input curve
            next = item(items, c)?.next;
        } else {
            // this composite curve is done
            create_composite = true;

            // a single curve composite
            if first == Some(c) {
                // Calculate Length of the segment
                let crv = item(items, c)?
                    .curve
                    .as_ref()
                    .ok_or_else(|| SolidError::invalid_input(OP_BUILD, "curve listed twice"))?;
                let ivl = crv.natural_interval();
                let (len, _) = crv.approximate_length(k, &ivl, 5, false)?;

                // skip 1st curves too small
                if len < same_point_tolerance {
                    curves.clear();
                    senses.clear();
                    gaps.clear();
                    continue;
                }
                gaps.push(dist_to_next);
            }

            // Check if it closes the composite curve.
            let f = first.ok_or_else(|| SolidError::invalid_input(OP_BUILD, "no first curve"))?;
            let d = item(items, c)?.end.distance(item(items, f)?.start);
            if d < tol {
                item_mut(items, c)?.dist_to_next = d;
                is_closed = true;
                next = Some(f);
            }
        }

        let dist_to_next = item(items, c)?.dist_to_next;
        if dist_to_next < same_point_tolerance {
            // curves will be connected as is with this gap
            gaps.push(dist_to_next);
        } else if distance_to_create_line != 0.0 && dist_to_next < distance_to_create_line {
            // fill gap with line segment
            let n = next.ok_or_else(|| {
                SolidError::invalid_input(OP_BUILD, "gap line without a next curve")
            })?;
            let line =
                BSplineCurve::create_line_segment(3, item(items, c)?.end, item(items, n)?.start)?;
            gaps.push(0.0);
            curves.push(Pending::Line(line));
            senses.push(true);
            gaps.push(0.0);
        } else {
            // the end of an open composite curve
            gaps.push(dist_to_next);
        }

        // when a composite curve needs to be created
        if create_composite {
            let use_gaps = gaps.len() == curves.len();
            let mut cs = Vec::new();
            let mut from = Vec::new();
            for p in curves.drain(..) {
                cs.push(match p {
                    Pending::Item(i) => {
                        from.push(Some(i));
                        take_curve(items, i)?
                    }
                    Pending::Line(l) => {
                        from.push(None);
                        Curve::from(l)
                    }
                });
            }
            let comp = CompositeCurve::with_curves(
                3,
                cs,
                is_closed,
                Some(&senses),
                use_gaps.then_some(gaps.as_slice()),
            )?;
            composites.push(comp);
            sources.push(from);

            // reset scratch arrays
            senses.clear();
            gaps.clear();
        }
    }

    // all done - empty input list
    *head = None;
    Ok(())
}

/// A curve waiting for its composite: an input item or a new gap line.
#[derive(Debug)]
enum Pending {
    Item(usize),
    Line(BSplineCurve),
}

// ---- approximation ------------------------------------------------------------------

/// The `SmBSplineCurve` an approximation is: a B-spline, or the B-spline part of
/// an analytic curve derived from it.
fn bspline_part(c: Curve) -> Result<BSplineCurve> {
    match c.into_kind() {
        CurveKind::BSpline(b) => Ok(b),
        CurveKind::Line(l) => Ok(l.base_with_nurb()?.into_owned()),
        CurveKind::Ellipse(e) => Ok(e.base().clone()),
        CurveKind::Hyperbola(h) => Ok(h.base().clone()),
        CurveKind::Parabola(p) => Ok(p.base().clone()),
        _ => Err(SolidError::invalid_input(
            OP_APPROX,
            "approximation is not an SmBSplineCurve",
        )),
    }
}

/// `sm_convert_to_BSplineCurves`: each curve approximated by a B-spline over its
/// natural interval (`ApproximateCurve` with the interval ends as breaks,
/// analytics made when possible, `match_pz`, `just_copy_bsplines`), with the
/// largest sampled error of each. Curves whose approximation fails are skipped. A
/// curve that reports no error repeats the previous curve's (`0` for the first).
///
/// # Errors
///
/// [`SolidError::Unported`] from the approximations.
pub fn convert_to_bspline_curves(
    k: &Kernel,
    curves: &[&Curve],
    approx_tol_3d: f64,
    match_pz: bool,
    just_copy_bsplines: bool,
) -> Result<(Vec<Curve>, Vec<f64>)> {
    let (out, gaps, _) =
        convert_to_bspline_curves_indexed(k, curves, approx_tol_3d, match_pz, just_copy_bsplines)?;
    Ok((out, gaps))
}

/// [`convert_to_bspline_curves`], also returning the index in `curves` each
/// approximation was made from (the offsetters move the source curve's offset map
/// attribute to it, as upstream's `RemoveAttribute` / `AddAttribute`).
///
/// # Errors
///
/// [`SolidError::Unported`] from the approximations.
pub(super) fn convert_to_bspline_curves_indexed(
    k: &Kernel,
    curves: &[&Curve],
    approx_tol_3d: f64,
    match_pz: bool,
    just_copy_bsplines: bool,
) -> Result<(Vec<Curve>, Vec<f64>, Vec<usize>)> {
    // init output
    let mut out = Vec::new();
    let mut gaps = Vec::new();
    let mut sources = Vec::with_capacity(curves.len());

    // locals
    let mut max_gap = 0.0;
    let opts = ApproximateCurveOptions {
        create_analytics: true,
        match_parameterization: match_pz,
        just_copy_bsplines,
    };

    // for every curve - approx with BSplineCurve
    for (index, c) in curves.iter().enumerate() {
        let ivl = c.natural_interval();
        let breaks = [ivl.min(), ivl.max()];

        // approximate the curve; delete anything a failure made, but don't quit
        if let Some(a) = ignored(c.approximate_curve(k, &breaks, approx_tol_3d, &opts))? {
            if let Some(g) = a.achieved_tol {
                max_gap = g;
            }
            out.push(a.curve);
            gaps.push(max_gap);
            sources.push(index);
        }
    }
    Ok((out, gaps, sources))
}

// ---- offset corners -------------------------------------------------------------------

/// The corner shapes of the offsetters (`SmOffsetCornerType`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum OffsetCornerType {
    /// `SM_OC_LINEAR_EXTENSION`: two lines from the offset ends to the
    /// intersection of their linear extensions.
    LinearExtension = 0,
    /// `SM_OC_FILLET_CORNER`: an arc centred on the original vertex.
    FilletCorner = 1,
    /// `SM_OC_LINEAR_CHAMFER`: the extension lines trimmed by a chamfer line.
    LinearChamfer = 2,
    /// `SM_OC_CURVE_EXTENSION` (SolidCraft change, tangency-labs/smlib 54148db): each
    /// offset continues as its own curve to where the two meet. Only
    /// `PrimitiveCreation::create_taper_extrude` takes it: there each wall continues as
    /// its own surface (a line's plane, an arc's cone) and neighbouring walls meet along
    /// their intersection. The offsetters refuse it.
    CurveExtension = 3,
}

/// The curves of [`create_corner`] (`rpCornerCurve1..3`).
#[derive(Debug, Clone, Default)]
pub struct CornerCurves {
    /// Extension line from `p1` (extension and chamfer corners) or the fillet arc.
    pub curve1: Option<Curve>,
    /// Extension line to (extension) or from (chamfer) `p2`.
    pub curve2: Option<Curve>,
    /// The chamfer line.
    pub curve3: Option<Curve>,
}

/// The two curves of a chamfer intersection, named by their solutions.
#[derive(Debug, Clone, Copy, PartialEq)]
struct CornerHandle(u8, Extent1d);

impl SolutionObject for CornerHandle {
    fn kind(&self) -> ObjectKind {
        ObjectKind::Curve
    }

    fn natural_interval(&self) -> Option<Extent1d> {
        Some(self.1)
    }
}

/// The parameters (this curve's, the other's) of the first intersection of `a`
/// with `b` (`GlobalCurveIntersect`, status ignored).
fn first_intersection(k: &Kernel, a: &Curve, b: &Curve, tol: f64) -> Result<(f64, f64)> {
    let ra = a.natural_interval();
    let rb = b.natural_interval();
    let opts = CurveIntersectOptions {
        handles: [Some(CornerHandle(0, ra)), Some(CornerHandle(1, rb))],
        analytic_handles: [Some(CornerHandle(2, ra)), Some(CornerHandle(3, rb))],
        ..CurveIntersectOptions::default()
    };
    let sols = ignored(a.global_curve_intersect(k, &ra, b, &rb, tol, &opts))?;
    let s = sols.as_ref().and_then(|s| s.get(0)).ok_or_else(|| {
        SolidError::invalid_input(
            OP_CORNER,
            "no chamfer intersection (upstream reads sSolutions[0])",
        )
    })?;
    Ok((s.start.parameters[0], s.start.parameters[1]))
}

/// The parameters along the linear extensions (`dT1` from `p1` along `v1`, `dT2`
/// from `p2` along `v2`) of the corner's extension lines.
fn extension_params(p1: Point3, v1: Vec3, p2: Point3, v2: Vec3) -> Result<(f64, f64)> {
    let mut t1 = 0.0;
    let mut t2 = 0.0;
    if v1.length_squared() > EFF_ZERO_SQ && v2.length_squared() > EFF_ZERO_SQ {
        (t1, t2) = line_line_closest_point(p1, v1, p2, v2)?;
    } else if v1.length_squared() > EFF_ZERO_SQ {
        t1 = line_closest_point(p1, v1, p2);
    } else {
        t2 = line_closest_point(p2, v2, p1);
    }
    Ok((t1, t2))
}

/// `sm_CreateCorner`: the curves filling the corner between an offset ending at
/// `p1` (tangent `v1`) and the next one beginning at `p2` (tangent `v2`), for
/// `vertex_point` the original curves' common end.
///
/// - [`OffsetCornerType::LinearExtension`]: lines from `p1` to `p1 + t1 v1` and from
///   `p2 + t2 v2` to `p2`, where the extensions come closest (a line is missing when
///   its parameter is zero, e.g. a zero tangent).
/// - [`OffsetCornerType::FilletCorner`]: the quadratic arc about `vertex_point` from
///   `p1` through the angle to `p2` (in the plane of `p1 - vertex_point` and `v1`
///   when the two radius vectors are parallel: at a tip, where the curves turn back by
///   half a turn, on round it the way `v1` goes, #16003).
/// - [`OffsetCornerType::LinearChamfer`]: the extension lines (the second from `p2`
///   outwards), and when both exist a chamfer line perpendicular to the direction
///   from `vertex_point` to the extensions' meeting point at `offset_distance` from
///   the vertex; the three are trimmed at their intersections (within
///   `xsect_tol_3d`).
///
/// # Errors
///
/// Those of the closest points (parallel extensions), the lines, the frame and
/// angle of the fillet, the arc and the trims; `InvalidInput` when a chamfer
/// intersection is missing; [`SolidError::Unported`] from the intersections.
pub fn create_corner(
    k: &Kernel,
    vertex_point: Point3,
    p1: Point3,
    v1: Vec3,
    p2: Point3,
    v2: Vec3,
    corner: OffsetCornerType,
    offset_distance: f64,
    xsect_tol_3d: f64,
) -> Result<CornerCurves> {
    // init output
    let mut out = CornerCurves::default();

    match corner {
        OffsetCornerType::LinearExtension => {
            // find linear extension xsect point - handle zero length tangents
            let (t1, t2) = extension_params(p1, v1, p2, v2)?;

            // when crV1 is zero length - no linear extension
            if !is_zero(t1) {
                let end1 = p1 + t1 * v1;
                out.curve1 = Some(Curve::from(BSplineCurve::create_line_segment(3, p1, end1)?));
            }

            // when crV2 is zero length - no linear extension
            if !is_zero(t2) {
                let end2 = p2 + t2 * v2;
                out.curve2 = Some(Curve::from(BSplineCurve::create_line_segment(3, end2, p2)?));
            }
        }
        OffsetCornerType::FilletCorner => {
            // Create a fillet in the corner.
            let sv1 = p1 - vertex_point;
            let sv2 = p2 - vertex_point;
            let cross = sv1.cross(sv2);

            // Handle the 180 degree case by using crV1 as the direction on the side
            // of the curve to keep. (SolidCraft change, #16003: also where the two are
            // parallel within the angle a corner counts from, however long they are;
            // upstream's bound alone takes the side of a large offset from rounding.)
            let parallel = EFF_ZERO_SQRT * sv1.length() * sv2.length();
            let [sx, sy, sz] = if cross.length_squared() < max2(EFF_ZERO, parallel * parallel) {
                sv1.make_unit_ortho_vectors(Some(v1))?
            } else {
                sv1.make_unit_ortho_vectors(Some(sv2))?
            };
            let turn = sz.ccw_angle_between(sv1, sv2)?;
            // (a hair over half a turn comes back as a hair under it the other way round)
            let angle = if turn < -0.5 * PI {
                turn + 2.0 * PI
            } else {
                turn.abs()
            };
            let mut a2p = Axis2Placement::IDENTITY;
            // (status ignored upstream)
            let _ = a2p.set_canonical(vertex_point, sx, sy);
            let arc = BSplineCurve::create_circle_segment(
                3,
                &a2p,
                sv1.length(),
                0.0,
                angle * 180.0 / PI,
                NurbCircleParam::Quadratic,
            )?;
            out.curve1 = Some(Curve::from(arc));
        }
        OffsetCornerType::LinearChamfer => {
            // find linear extension xsect point - handle zero length tangents
            let (t1, t2) = extension_params(p1, v1, p2, v2)?;

            // Keep track of intersection between offset extensions
            let mut x_pnt = Vec3::UNDEF;

            let mut c1 = None;
            if !is_zero(t1) {
                let end1 = p1 + t1 * v1;
                c1 = Some(Curve::from(BSplineCurve::create_line_segment(3, p1, end1)?));
                x_pnt = end1;
            }

            let mut c2 = None;
            if !is_zero(t2) {
                let end2 = p2 + t2 * v2;
                c2 = Some(Curve::from(BSplineCurve::create_line_segment(3, p2, end2)?));
                x_pnt = end2;
            }

            // Both offset extensions need to exist to calculate chamfer
            let (mut c1, mut c2) = match (c1, c2) {
                (Some(a), Some(b)) => (a, b),
                (a, b) => {
                    out.curve1 = a;
                    out.curve2 = b;
                    return Ok(out);
                }
            };

            // create vector between vertex and extension intersection
            let vertex_to_x = (x_pnt - vertex_point).unitize_or_z();

            // the plane normal of the two extensions (status ignored upstream)
            let pair = [c1, c2];
            let (plane_normal, _) = compute_crvs_normal_written(k, &pair)?;
            [c1, c2] = pair;

            let chamfer_vector = vertex_to_x.cross(plane_normal);
            let chamfer_pt = vertex_point + offset_distance * vertex_to_x;

            // Now add and subtract along chamferVector
            let chamfer_start = chamfer_pt + offset_distance * chamfer_vector;
            let chamfer_end = chamfer_pt - offset_distance * chamfer_vector;
            let mut c3 = Curve::from(BSplineCurve::create_line_segment(
                3,
                chamfer_start,
                chamfer_end,
            )?);

            // trim off unnecessary pieces
            let range1 = c1.natural_interval();
            let range2 = c2.natural_interval();

            // Intersect the first offset with the chamfer; trim it
            let (s1, p31) = first_intersection(k, &c1, &c3, xsect_tol_3d)?;
            let mut trim1 = Extent1d::from_min_max(range1.min(), s1);
            c1.trim(k, &mut trim1, TrimMode::Notify)?;

            // Intersect the second offset with the chamfer; trim it
            let (s2, p32) = first_intersection(k, &c2, &c3, xsect_tol_3d)?;
            let mut trim2 = Extent1d::from_min_max(range2.min(), s2);
            c2.trim(k, &mut trim2, TrimMode::Notify)?;

            // Trim the chamfer
            let mut trim3 = Extent1d::new();
            if p31 < p32 {
                let _ = trim3.set_min_max(p31, p32);
            } else {
                let _ = trim3.set_min_max(p32, p31);
            }
            c3.trim(k, &mut trim3, TrimMode::Notify)?;

            out.curve1 = Some(c1);
            out.curve2 = Some(c2);
            out.curve3 = Some(c3);
        }
        OffsetCornerType::CurveExtension => {
            // No other corner cases implemented yet
            return Err(SolidError::curve(OP, CurveFailure::CornerByCurveExtension));
        }
    }
    Ok(out)
}

/// The curve handle of [`curve_classify`]'s point solves.
#[derive(Debug, Clone, Copy, PartialEq)]
struct OrigHandle(Extent1d);

impl SolutionObject for OrigHandle {
    fn kind(&self) -> ObjectKind {
        ObjectKind::Curve
    }

    fn natural_interval(&self) -> Option<Extent1d> {
        Some(self.0)
    }
}

/// `sm_CurveClassify`: whether to keep the trimmed offset curve `trimmed_offset`.
/// With its `originator` (the offset map attribute's original curve), a curve whose
/// mid-parameter tangent opposes the originator's there is a bow tie (discard).
/// Otherwise the curve is discarded when its mid point is proved closer than
/// `offset_distance * (1 - SM_EFF_ZERO)` to any of `orig_curves` (minimum distance solves
/// within `offset_distance + 2 xsect_tol_3d`; the proof as `proved_closer` makes it with
/// the rounding of the solve's nearest point, a SolidCraft change for #18514; upstream
/// compares the solved distance alone).
///
/// # Errors
///
/// Those of the mid point evaluation and the point solves; [`SolidError::Unported`]
/// from the tangent evaluations (their other failures are ignored, as upstream).
pub fn curve_classify(
    k: &Kernel,
    trimmed_offset: &Curve,
    offset_distance: f64,
    xsect_tol_3d: f64,
    orig_curves: &[&Curve],
    originator: Option<&Curve>,
) -> Result<bool> {
    curve_classify_cached(
        k,
        trimmed_offset,
        offset_distance,
        xsect_tol_3d,
        orig_curves,
        originator,
        &mut OrigCurveCaches::default(),
    )
}

/// The curve caches of the original curves of [`curve_classify`]'s point solves,
/// kept across calls for the same original curves (performance only: upstream keeps
/// each cache on its curve; see [`Curve::global_point_solve_cached`]). Slot `i`
/// belongs to `orig_curves[i]`, which must not change while the slots are used.
#[derive(Debug, Default)]
pub(crate) struct OrigCurveCaches(Vec<Option<CurveCache<OrigHandle>>>);

/// [`curve_classify`] with the original curves' caches kept in `caches` (see
/// [`OrigCurveCaches`]): a cache is built where a solve first needs it and reused by
/// later calls with the same original curves (a cache's handle is the curve's
/// natural interval, constant while the curve is).
pub(crate) fn curve_classify_cached(
    k: &Kernel,
    trimmed_offset: &Curve,
    offset_distance: f64,
    xsect_tol_3d: f64,
    orig_curves: &[&Curve],
    originator: Option<&Curve>,
    caches: &mut OrigCurveCaches,
) -> Result<bool> {
    if caches.0.len() < orig_curves.len() {
        caches.0.resize_with(orig_curves.len(), || None);
    }

    // locals
    let ivl = trimmed_offset.natural_interval();

    // Quick check of the mid point for being in a bow-tie.
    if let Some(orig) = originator {
        let mid = ivl.evaluate(0.5);
        let pv_this = ignored(trimmed_offset.evaluate(k, mid, 1, false, true))?.unwrap_or_default();
        let pv_orig = ignored(orig.evaluate(k, mid, 1, false, true))?.unwrap_or_default();
        let d_this = at(&pv_this, 1);
        let d_orig = at(&pv_orig, 1);
        if d_this.dot(d_orig) < 0.0 {
            return Ok(false);
        }
    }

    // Use something that is plenty big enough to cover numerical noise.
    let cutoff = offset_distance * (1.0 - EFF_ZERO);

    // For GlobalPointSolve:
    let min_dist = offset_distance + 2.0 * xsect_tol_3d;

    // drop the mid point onto every original curve
    let pnt = trimmed_offset.evaluate_point(k, ivl.evaluate(0.5))?;
    let samples = [pnt];

    for (orig, cache) in orig_curves.iter().zip(caches.0.iter_mut()) {
        for &p in &samples {
            let oi = orig.natural_interval();
            let opts = GlobalPointSolveOptions {
                target_distance: Some(min_dist),
                handle: Some(OrigHandle(oi)),
                ..GlobalPointSolveOptions::default()
            };
            let sols = orig.global_point_solve_cached(
                k,
                &oi,
                SolverOperation::Minimize,
                p,
                xsect_tol_3d,
                SolutionRequested::Single,
                &opts,
                cache,
            )?;
            if let Some(s) = sols.get(0) {
                let t = s.start.parameters.first().copied();
                if proved_closer(k, orig, t, p, s.start.solution_value, cutoff)? {
                    // Within offset distance of this curve.
                    return Ok(false);
                }
            }
        }
    }
    Ok(true)
}

/// Whether the point `p`, as given, is proved closer than upstream's `cutoff` (`offset
/// distance * (1 - SM_EFF_ZERO)`) to `orig`, given the point solve's nearest point on it at
/// parameter `t` and the solve's distance `solved` (SolidCraft change, #18514). The point of
/// `orig` at `t` (clamped to its natural interval) is evaluated again, and `p` is closer when
/// the distance between them, widened by its own rounding ([`certified::distance`]) and
/// twice the point's coordinate error ([`Curve::point_error_bound`]; a norm is within
/// `sqrt 3 < 2` times a coordinate's), stays below `cutoff`: that point lies on `orig`.
/// Where it is not proved, `p` is not taken as closer.
///
/// Upstream compares `solved` with `cutoff` alone. The mid point of a trimmed offset lies the
/// offset distance from its own curve, at its foot, up to the rounding of evaluating it, and
/// the rounding of that distance grows with the coordinates, not with the offset: about 1e-12
/// of an offset of 0.017 at 111 from the origin, past upstream's margin, so it dropped such
/// an offset at single offset distances. The bound is added to upstream's margin, so the
/// margin is never narrower than upstream's, and a piece inside by less than the bound,
/// which grows with the coordinates as the rounding does, is kept. `p`'s own rounding is
/// not in the bound (an offset curve has no point error bound): `p` is the point the piece
/// is built through. A curve kind with no point error bound
/// ([`Curve::point_error_bound`] is `None`: an offset or a composite, for one) keeps
/// upstream's test of `solved`, as does a solution with no parameter.
///
/// # Errors
///
/// Those of the point's evaluation.
fn proved_closer(
    k: &Kernel,
    orig: &Curve,
    t: Option<f64>,
    p: Point3,
    solved: f64,
    cutoff: f64,
) -> Result<bool> {
    let upstream = solved < cutoff;
    let Some(t) = t.map(|t| orig.natural_interval().clamp_value(t)) else {
        return Ok(upstream);
    };
    let Some(error) = orig.point_error_bound(t) else {
        return Ok(upstream);
    };
    let q = orig.evaluate_point(k, t)?;
    let d = certified::distance(p, q);
    let near = Bounded {
        value: d.value,
        bound: d.bound + 2.0 * error,
    };
    Ok(near.at_most(cutoff).is_yes())
}

// ---- sorted break lists ---------------------------------------------------------------

/// `sm_TrimFirstBreak`: puts `value` into the increasing `breaks` as the first
/// entry, removing the entries before it (an entry `SM_ARE_SAME` as `value` is
/// replaced); a `value` above every entry leaves only itself.
pub fn trim_first_break(breaks: &mut Vec<f64>, value: f64) {
    for ii in 0..breaks.len() {
        let Some(&b) = breaks.get(ii) else {
            break;
        };
        // replace repeated values
        if are_same(value, b) {
            if let Some(slot) = breaks.get_mut(ii) {
                *slot = value;
            }
            breaks.drain(..ii);
            return;
        }

        // insert prior to first value larger than NewDouble
        if value < b {
            breaks.insert(ii, value);
            breaks.drain(..ii);
            return;
        }
    }

    // larger than all entries - replace array
    breaks.clear();
    breaks.push(value);
}

/// `sm_TrimLastBreak`: puts `value` into the increasing `breaks` as the last entry,
/// removing the entries after it (an entry `SM_ARE_SAME` as `value` is replaced); a
/// `value` above every entry is appended.
pub fn trim_last_break(breaks: &mut Vec<f64>, value: f64) {
    for ii in 0..breaks.len() {
        let Some(&b) = breaks.get(ii) else {
            break;
        };
        // replace repeated values
        if are_same(value, b) {
            if let Some(slot) = breaks.get_mut(ii) {
                *slot = value;
            }
            breaks.truncate(ii + 1);
            return;
        }

        // insert prior to first value larger than NewDouble
        if value < b {
            breaks.insert(ii, value);
            breaks.truncate(ii + 1);
            return;
        }
    }

    // larger than all entries - add to end of array
    breaks.push(value);
}

/// `sm_InsertSortedBreaks`: inserts `value` into the increasing `breaks` before the
/// first larger entry, unless an entry is `SM_ARE_SAME` as it.
pub fn insert_sorted_breaks(breaks: &mut Vec<f64>, value: f64) {
    for ii in 0..breaks.len() {
        let Some(&b) = breaks.get(ii) else {
            break;
        };
        // skip repeated values
        if are_same(value, b) {
            return;
        }

        if value < b {
            breaks.insert(ii, value);
            return;
        }
    }

    // larger than all entries - add to end of array
    breaks.push(value);
}

/// Maps a non-empty sub-interval `comp_tgt` of a segment's composite span
/// `[comp_start, comp_end]` back onto the segment's natural interval `seg_ivl`,
/// reversing within `seg_ivl` when `!same_sense` (`WR-34`).
fn map_composite_sub_interval(
    comp_start: f64,
    comp_end: f64,
    comp_tgt: Extent1d,
    seg_ivl: Extent1d,
    same_sense: bool,
) -> Extent1d {
    let seg_min = seg_ivl.min();
    let seg_max = seg_ivl.max();
    if same_sense {
        let map_forward = |t: f64| {
            if t <= comp_start {
                seg_min
            } else if t >= comp_end {
                seg_max
            } else if comp_start == seg_min {
                seg_ivl.clamp_value(t)
            } else {
                seg_ivl.clamp_value(seg_min + (t - comp_start))
            }
        };
        Extent1d::from_min_max(map_forward(comp_tgt.min()), map_forward(comp_tgt.max()))
    } else {
        let map_reversed = |t: f64| {
            if t <= comp_start {
                seg_max
            } else if t >= comp_end {
                seg_min
            } else {
                seg_ivl.clamp_value(seg_max - (t - comp_start))
            }
        };
        Extent1d::from_min_max(map_reversed(comp_tgt.max()), map_reversed(comp_tgt.min()))
    }
}

/// Intersects `interval` with a segment's composite span starting at
/// `next_comp_start` (or `seg_ivl.min()` for the first valid segment), advances
/// `next_comp_start`, and maps the overlap onto `seg_ivl` (`WR-34`).
fn fixed_segment_target_interval(
    seg_ivl: Extent1d,
    same_sense: bool,
    interval: Extent1d,
    next_comp_start: &mut Option<f64>,
) -> Extent1d {
    if seg_ivl.has_negative_length() {
        return Extent1d::new();
    }
    let (comp_start, comp_end) = if let Some(start) = *next_comp_start {
        (start, start + seg_ivl.length())
    } else {
        (seg_ivl.min(), seg_ivl.max())
    };
    *next_comp_start = Some(comp_end);
    let Ok(comp_tgt) = Extent1d::from_min_max(comp_start, comp_end).intersect(&interval) else {
        return Extent1d::new();
    };
    map_composite_sub_interval(comp_start, comp_end, comp_tgt, seg_ivl, same_sense)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::curve::arc::ArcDefinition;
    use crate::curve::hermite_curve::HermiteCurve;
    use crate::curve::line::Line;
    use crate::curve::path::PathPiece;
    use crate::math::det;
    use crate::nurbs::b_spline_curve::{BSplineCurveForm, CanonicalData, KnotType};

    fn line(a: [f64; 3], b: [f64; 3]) -> Curve {
        Curve::from(
            BSplineCurve::create_line_segment(3, Vec3::from_array(a), Vec3::from_array(b)).unwrap(),
        )
    }

    fn normal_req() -> BoundingBoxRequest {
        BoundingBoxRequest {
            normal: true,
            pseudo: false,
            polar: false,
        }
    }

    fn normal_and_pseudo_req() -> BoundingBoxRequest {
        BoundingBoxRequest {
            normal: true,
            pseudo: true,
            polar: false,
        }
    }

    fn line_on_interval(start: [f64; 3], end: [f64; 3], min: f64, max: f64) -> Curve {
        let ivl = Extent1d::from_min_max(min, max);
        Curve::from(
            Line::create_line_segment(
                3,
                Vec3::from_array(start),
                Vec3::from_array(end),
                Some(&ivl),
            )
            .unwrap(),
        )
    }

    fn polyline_on_knots(points: &[[f64; 3]], knots: &[f64]) -> Curve {
        let pts: Vec<Point3> = points.iter().copied().map(Vec3::from_array).collect();
        let mut mults = vec![1; knots.len()];
        *mults.first_mut().unwrap() = 2;
        *mults.last_mut().unwrap() = 2;
        Curve::from(
            BSplineCurve::create_canonical(&CanonicalData {
                dim: 3,
                degree: 1,
                control_points: &pts,
                form: BSplineCurveForm::PolylineForm,
                knot_multiplicities: &mults,
                knots,
                knot_type: KnotType::Unspecified,
                weights: None,
                trim: None,
            })
            .unwrap(),
        )
    }

    fn assert_encloses_joined_samples(
        bbox: &Extent3d,
        pseudo: Option<&PseudoBox>,
        joined: &BSplineCurve,
        min: f64,
        max: f64,
    ) {
        let steps = 16_u32;
        for step in 0..=steps {
            let alpha = f64::from(step) / f64::from(steps);
            let t = min + alpha * (max - min);
            let pt = joined.evaluate_point(t).unwrap();
            assert!(
                bbox.contains_point(pt, 1e-9),
                "normal bbox {bbox:?} missed point {pt:?} at t = {t}"
            );
            if let Some(pb) = pseudo {
                assert!(
                    pb.contains_point(pt, 1e-9),
                    "pseudo bbox {pb:?} missed point {pt:?} at t = {t}"
                );
            }
        }
    }

    #[test]
    fn set_segment_rejects_excessive_nesting_without_changing_composite() {
        use crate::surface::surface::p2::MAX_GEOMETRY_NESTING;

        let base = line([0.0; 3], [1.0, 0.0, 0.0]);
        let mut composite =
            CompositeCurve::with_curves(3, vec![base.clone()], false, None, None).unwrap();
        let mut curve = base;
        for _ in 0..MAX_GEOMETRY_NESTING {
            curve = Curve::from(
                CompositeCurve::with_curves(3, vec![curve], false, None, None).unwrap(),
            );
        }
        let mut segment = composite.segment(0).unwrap().clone();
        segment.curve = curve;
        let before = format!("{composite:?}");
        assert!(matches!(
            composite.set_segment(0, segment),
            Err(SolidError::InvalidInput { .. })
        ));
        assert_eq!(format!("{composite:?}"), before);
        let mut segment = composite.segment(0).unwrap().clone();
        segment.same_sense = false;
        assert!(composite.set_segment(1, segment.clone()).is_err());
        composite.set_segment(0, segment).unwrap();
        assert!(!composite.segment(0).unwrap().same_sense);
    }

    #[test]
    fn segment_b_spline_edits_in_place_and_keeps_the_owner() {
        let owner = ObjectRef {
            type_code: 7,
            key: attribute::ObjectKey(3),
        };
        let mut owned = line([0.0; 3], [1.0, 0.0, 0.0]);
        let _ = owned.set_owner(Some(owner), None);
        let mut composite = CompositeCurve::with_curves(3, vec![owned], false, None, None).unwrap();
        *composite.segment_b_spline_mut(0).unwrap() =
            BSplineCurve::create_line_segment(3, Vec3::ZERO, Vec3::Y).unwrap();
        let curve = &composite.segment(0).unwrap().curve;
        assert_eq!(curve.owner(), Some(owner));
        let CurveKind::BSpline(b) = curve.kind() else {
            panic!("segment kind changed");
        };
        assert_eq!(b.evaluate_point(1.0).unwrap(), Vec3::Y);
        assert!(composite.segment_b_spline_mut(1).is_none());
    }

    #[test]
    fn natural_interval_stacks_segments() {
        let c = CompositeCurve::with_curves(
            3,
            vec![
                line([0.0; 3], [1.0, 0.0, 0.0]),
                line([1.0, 0.0, 0.0], [1.0, 2.0, 0.0]),
            ],
            false,
            None,
            None,
        )
        .unwrap();
        let a = c.segments()[0].curve.natural_interval();
        let b = c.segments()[1].curve.natural_interval();
        let ivl = c.natural_interval();
        assert_eq!(ivl.min(), a.min());
        assert_eq!(ivl.max(), a.max() + b.length());
        assert!(CompositeCurve::new(3).natural_interval().is_init());
    }

    #[test]
    fn gaps_follow_upstream() {
        let curves = vec![
            line([0.0; 3], [1.0, 0.0, 0.0]),
            line([1.0, 0.0, 0.0], [2.0, 0.0, 0.0]),
        ];
        let c = CompositeCurve::with_curves(
            3,
            curves.clone(),
            true,
            Some(&[true, false]),
            Some(&[0.1, 0.2]),
        )
        .unwrap();
        assert_eq!(c.segments()[0].gap_start, 0.2);
        assert_eq!(c.segments()[1].gap_start, 0.1);
        assert!(!c.segments()[1].same_sense);
        let o = CompositeCurve::with_curves(3, curves, false, None, Some(&[0.1, 0.2])).unwrap();
        assert_eq!(o.segments()[0].gap_start, BIG_DOUBLE);
        assert!(CompositeCurve::with_curves(3, vec![], true, None, Some(&[])).is_err());
    }

    #[test]
    fn breaks() {
        let mut v = vec![0.0, 1.0, 2.0, 3.0];
        trim_first_break(&mut v, 1.5);
        assert_eq!(v, vec![1.5, 2.0, 3.0]);
        let mut v = vec![0.0, 1.0, 2.0, 3.0];
        trim_last_break(&mut v, 2.0);
        assert_eq!(v, vec![0.0, 1.0, 2.0]);
        let mut v = vec![0.0, 1.0];
        insert_sorted_breaks(&mut v, 0.5);
        insert_sorted_breaks(&mut v, 1.0);
        assert_eq!(v, vec![0.0, 0.5, 1.0]);
        let mut v = vec![0.0, 1.0];
        trim_first_break(&mut v, 5.0);
        assert_eq!(v, vec![5.0]);
    }

    #[test]
    fn build_square() {
        let k = &Kernel::default();
        let pts = [
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [1.0, 1.0, 0.0],
            [0.0, 1.0, 0.0],
        ];
        let curves = vec![
            line(pts[0], pts[1]),
            line(pts[2], pts[3]),
            line(pts[2], pts[1]),
            line(pts[3], pts[0]),
        ];
        let r = CompositeCurve::build_composites_from_curves(k, curves.clone(), 1e-6, 0.0).unwrap();
        assert_eq!(r.composites.len(), 1);
        assert!(r.composites[0].is_closed());
        assert_eq!(r.composites[0].num_segments(), 4);
        assert!(r.unused.is_empty());
        // the caller's tolerances: not positive, and a line distance not above it
        let err =
            CompositeCurve::build_composites_from_curves(k, curves.clone(), 0.0, 0.0).unwrap_err();
        assert_eq!(
            err.curve_failure(),
            Some(&CurveFailure::SamePointToleranceNotPositive { tolerance: 0.0 })
        );
        assert_eq!(
            crate::error::upstream_status(&err),
            Some(crate::error::SM_ERR)
        );
        let err = CompositeCurve::build_composites_from_curves(k, curves, 1e-6, 1e-7).unwrap_err();
        assert_eq!(
            err.curve_failure(),
            Some(&CurveFailure::LineDistanceNotAboveTolerance {
                distance: 1e-7,
                tolerance: 1e-6
            })
        );
        assert_eq!(
            crate::error::upstream_status(&err),
            Some(crate::error::SM_ERR)
        );
        // a composite has no evaluation of its own
        let square = &r.composites[0];
        let err = CurveEvaluate::evaluate(square, k, 0.5, 0, false, false).unwrap_err();
        assert_eq!(
            err.curve_failure(),
            Some(&CurveFailure::NoEvaluationOfItsOwn)
        );
        assert_eq!(
            crate::error::upstream_status(&err),
            Some(crate::error::SM_ERR)
        );
        assert_eq!(
            CurveEvaluate::evaluate_point(square, k, 0.5)
                .unwrap_err()
                .curve_failure(),
            Some(&CurveFailure::NoEvaluationOfItsOwn)
        );
        // the corner builder does not build a curve-extension corner
        let err = create_corner(
            k,
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(1.0, 0.1, 0.0),
            Vec3::X,
            Vec3::new(1.1, 0.0, 0.0),
            Vec3::Y,
            OffsetCornerType::CurveExtension,
            0.1,
            1e-6,
        )
        .unwrap_err();
        assert_eq!(
            err.curve_failure(),
            Some(&CurveFailure::CornerByCurveExtension)
        );
        assert_eq!(
            crate::error::upstream_status(&err),
            Some(crate::error::SM_ERR)
        );
    }

    /// #16003: the round corner at a tip, whose two radius vectors run apart by half a turn, a hair
    /// under it or a hair over it. It leaves `p1` along `v1`, passes over the tip and ends at `p2`
    /// for every length. Upstream took its side from the cross product's rounding once the offset
    /// was large, and ended a hair short of a corner over half a turn.
    #[test]
    fn a_round_corner_at_a_tip_passes_over_it() {
        let k = &Kernel::default();
        for length in [1e-3, 1.0, 1e3] {
            for past in [-5e-7, 0.0, 5e-7] {
                let (p1, ahead) = (length * Vec3::X, PI + past);
                let p2 = length * Vec3::new(det::cos(ahead), det::sin(ahead), 0.0);
                let corner = create_corner(
                    k,
                    Vec3::ZERO,
                    p1,
                    Vec3::Y,
                    p2,
                    -Vec3::Y,
                    OffsetCornerType::FilletCorner,
                    length,
                    1e-6,
                )
                .unwrap();
                let arc = corner.curve1.unwrap();
                let ends = arc.ends(k).unwrap();
                let mid = arc
                    .evaluate_point(k, arc.natural_interval().evaluate(0.5))
                    .unwrap();
                assert!(ends.start.distance(p1) <= 1e-12 * length);
                assert!(ends.end.distance(p2) <= 1e-12 * length, "{length} {past}");
                assert!(
                    mid.distance(length * Vec3::Y) <= 1e-6 * length,
                    "{length} {past}: {mid:?}"
                );
            }
        }
    }

    #[test]
    fn orientation_of_square() {
        let k = &Kernel::default();
        let pts = [
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [1.0, 1.0, 0.0],
            [0.0, 1.0, 0.0],
        ];
        let curves = vec![
            line(pts[0], pts[1]),
            line(pts[1], pts[2]),
            line(pts[2], pts[3]),
            line(pts[3], pts[0]),
        ];
        let o = CompositeCurve::compute_projected_loop_orientation(
            k,
            &curves,
            &[true; 4],
            Vec3::new(0.0, 0.0, 1.0),
            None,
        )
        .unwrap();
        assert_eq!(o, OrientType::Same);
        let o = CompositeCurve::compute_projected_loop_orientation(
            k,
            &curves,
            &[true; 4],
            Vec3::new(0.0, 0.0, -1.0),
            None,
        )
        .unwrap();
        assert_eq!(o, OrientType::Opposite);
    }

    #[test]
    fn hermite_copy_fails() {
        let h = Curve::from(HermiteCurve::new(
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(1.0, 1.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            3,
        ));
        let c = CompositeCurve::with_curves(3, vec![h], false, None, None).unwrap();
        assert!(c.copy(&Kernel::default()).is_err());
        assert!(is_kind_of(TYPE));
        assert!(region_is_kind_of(REGION_TYPE));
    }

    #[test]
    fn wr34_first_segment_non_zero_start_and_sub_interval() {
        let k_fixed = Kernel::default();

        let seg0 = line_on_interval([0.0, 0.0, 0.0], [2.0, 0.0, 0.0], 5.0, 7.0);
        let seg1 = line_on_interval([2.0, 0.0, 0.0], [2.0, 3.0, 0.0], 0.0, 3.0);
        let c = CompositeCurve::with_curves(3, vec![seg0, seg1], false, None, None).unwrap();
        let full_ivl = c.natural_interval();
        assert_eq!(full_ivl, Extent1d::from_min_max(5.0, 10.0));

        let joined = c.clone().make_composite_nurb().unwrap();
        assert_eq!(joined.natural_interval(), full_ivl);

        // Fixed WR-34 stacks [5, 7] then [7, 10] and maps each overlap back onto its segment.
        let fixed_full = c
            .calculate_bounding_box(&k_fixed, &full_ivl, normal_and_pseudo_req(), false)
            .unwrap();
        let full_box = fixed_full.normal.unwrap();
        assert!((full_box.min() - Vec3::new(0.0, 0.0, 0.0)).length() < 1e-12);
        assert!((full_box.max() - Vec3::new(2.0, 3.0, 0.0)).length() < 1e-12);
        assert_encloses_joined_samples(&full_box, fixed_full.pseudo.as_ref(), &joined, 5.0, 10.0);

        let via_curve = Curve::from(c.clone())
            .calculate_bounding_box(&k_fixed, &full_ivl, normal_req(), false)
            .unwrap()
            .normal
            .unwrap();
        assert_eq!(via_curve, full_box);

        for (lo, hi, exp_min, exp_max) in [
            (5.5, 6.5, Vec3::new(0.5, 0.0, 0.0), Vec3::new(1.5, 0.0, 0.0)),
            (6.5, 8.5, Vec3::new(1.5, 0.0, 0.0), Vec3::new(2.0, 1.5, 0.0)),
            (7.5, 9.5, Vec3::new(2.0, 0.5, 0.0), Vec3::new(2.0, 2.5, 0.0)),
        ] {
            let sub = Extent1d::from_min_max(lo, hi);
            let res = c
                .calculate_bounding_box(&k_fixed, &sub, normal_and_pseudo_req(), false)
                .unwrap();
            let b = res.normal.unwrap();
            assert!((b.min() - exp_min).length() < 1e-12);
            assert!((b.max() - exp_max).length() < 1e-12);
            assert_encloses_joined_samples(&b, res.pseudo.as_ref(), &joined, lo, hi);
        }
    }

    #[test]
    fn wr34_multi_segment_non_zero_starts_5_7_and_10_13() {
        let k_fixed = Kernel::default();

        let seg0 = polyline_on_knots(
            &[[0.0, 0.0, 0.0], [1.0, 2.0, 0.0], [2.0, 0.0, 0.0]],
            &[5.0, 6.0, 7.0],
        );
        let seg1 = polyline_on_knots(
            &[
                [2.0, 0.0, 0.0],
                [3.0, -4.0, 0.0],
                [4.0, 5.0, 0.0],
                [5.0, 1.0, 0.0],
            ],
            &[10.0, 11.0, 12.0, 13.0],
        );
        let c = CompositeCurve::with_curves(3, vec![seg0.clone(), seg1.clone()], false, None, None)
            .unwrap();
        let full_ivl = c.natural_interval();
        assert_eq!(full_ivl, Extent1d::from_min_max(5.0, 10.0));
        let joined = c.clone().make_composite_nurb().unwrap();

        // Fixed WR-34 covers both segments on [5, 10] and maps sub-intervals to exact knot spans.
        let fixed_full = c
            .calculate_bounding_box(&k_fixed, &full_ivl, normal_and_pseudo_req(), false)
            .unwrap();
        let full_box = fixed_full.normal.unwrap();
        assert!((full_box.min() - Vec3::new(0.0, -4.0, 0.0)).length() < 1e-12);
        assert!((full_box.max() - Vec3::new(5.0, 5.0, 0.0)).length() < 1e-12);
        assert_encloses_joined_samples(&full_box, fixed_full.pseudo.as_ref(), &joined, 5.0, 10.0);

        // [7.2, 7.8] maps to seg1 [10.2, 10.8], strictly inside knot span [10, 11].
        let span1 = c
            .calculate_bounding_box(
                &k_fixed,
                &Extent1d::from_min_max(7.2, 7.8),
                normal_and_pseudo_req(),
                false,
            )
            .unwrap();
        let span1_box = span1.normal.unwrap();
        assert!(span1_box.max().y <= 1e-12);
        assert_encloses_joined_samples(&span1_box, span1.pseudo.as_ref(), &joined, 7.2, 7.8);

        // [8.2, 8.8] maps to seg1 [11.2, 11.8], strictly inside knot span [11, 12].
        let span2 = c
            .calculate_bounding_box(
                &k_fixed,
                &Extent1d::from_min_max(8.2, 8.8),
                normal_and_pseudo_req(),
                false,
            )
            .unwrap();
        let span2_box = span2.normal.unwrap();
        assert_encloses_joined_samples(&span2_box, span2.pseudo.as_ref(), &joined, 8.2, 8.8);

        // Three segments: add seg2 on [-4, -2] occupying composite span [10, 12].
        let seg2 = line_on_interval([5.0, 1.0, 0.0], [5.0, 1.0, 6.0], -4.0, -2.0);
        let c3 = CompositeCurve::with_curves(3, vec![seg0, seg1, seg2], false, None, None).unwrap();
        assert_eq!(c3.natural_interval(), Extent1d::from_min_max(5.0, 12.0));
        let joined3 = c3.clone().make_composite_nurb().unwrap();
        let seg2_sub = c3
            .calculate_bounding_box(
                &k_fixed,
                &Extent1d::from_min_max(10.5, 11.5),
                normal_and_pseudo_req(),
                false,
            )
            .unwrap();
        let seg2_box = seg2_sub.normal.unwrap();
        assert!((seg2_box.min() - Vec3::new(5.0, 1.0, 1.5)).length() < 1e-12);
        assert!((seg2_box.max() - Vec3::new(5.0, 1.0, 4.5)).length() < 1e-12);
        assert_encloses_joined_samples(&seg2_box, seg2_sub.pseudo.as_ref(), &joined3, 10.5, 11.5);
    }

    #[test]
    fn wr34_reversed_same_sense_false_segment_sub_interval() {
        let k_fixed = Kernel::default();

        // Single reversed Line segment on [5, 8]: composite t = 5 starts at u = 8 -> (3, 6, 0).
        let single_rev = CompositeCurve::with_curves(
            3,
            vec![line_on_interval([0.0, 0.0, 0.0], [3.0, 6.0, 0.0], 5.0, 8.0)],
            false,
            Some(&[false]),
            None,
        )
        .unwrap();
        let joined_single = single_rev.clone().make_composite_nurb().unwrap();
        assert!(
            (joined_single.evaluate_point(5.0).unwrap() - Vec3::new(3.0, 6.0, 0.0)).length()
                < 1e-12
        );

        let sub_single = Extent1d::from_min_max(5.0, 5.5);

        let fixed_single = single_rev
            .calculate_bounding_box(&k_fixed, &sub_single, normal_and_pseudo_req(), false)
            .unwrap();
        let fixed_single_box = fixed_single.normal.unwrap();
        assert!((fixed_single_box.min() - Vec3::new(2.5, 5.0, 0.0)).length() < 1e-12);
        assert!((fixed_single_box.max() - Vec3::new(3.0, 6.0, 0.0)).length() < 1e-12);
        assert_encloses_joined_samples(
            &fixed_single_box,
            fixed_single.pseudo.as_ref(),
            &joined_single,
            5.0,
            5.5,
        );

        // Two segments: forward seg0 on [5, 7] and reversed multi-span seg1 on [10, 13].
        // Seg1 has u = 13 at (2, 0, 0) meeting seg0's end, u = 11 at (2, 4, 0), u = 10 at (2, -6, 2).
        let seg0 = polyline_on_knots(&[[0.0, 0.0, 0.0], [2.0, 0.0, 0.0]], &[5.0, 7.0]);
        let seg1 = polyline_on_knots(
            &[[2.0, -6.0, 2.0], [2.0, 4.0, 0.0], [2.0, 0.0, 0.0]],
            &[10.0, 11.0, 13.0],
        );
        let comp_rev =
            CompositeCurve::with_curves(3, vec![seg0, seg1], false, Some(&[true, false]), None)
                .unwrap();
        let joined_rev = comp_rev.clone().make_composite_nurb().unwrap();
        assert_eq!(
            comp_rev.natural_interval(),
            Extent1d::from_min_max(5.0, 10.0)
        );

        // [7.2, 8.8] maps in reverse to u in [11.2, 12.8], strictly inside knot span [11, 13].
        let rev_span_hi = comp_rev
            .calculate_bounding_box(
                &k_fixed,
                &Extent1d::from_min_max(7.2, 8.8),
                normal_and_pseudo_req(),
                false,
            )
            .unwrap();
        let rev_hi_box = rev_span_hi.normal.unwrap();
        assert!(rev_hi_box.min().y >= -1e-12);
        assert!(rev_hi_box.max().z <= 1e-12);
        assert_encloses_joined_samples(
            &rev_hi_box,
            rev_span_hi.pseudo.as_ref(),
            &joined_rev,
            7.2,
            8.8,
        );

        // [9.2, 9.8] maps in reverse to u in [10.2, 10.8], strictly inside knot span [10, 11].
        let sub_lo = Extent1d::from_min_max(9.2, 9.8);

        let rev_span_lo = comp_rev
            .calculate_bounding_box(&k_fixed, &sub_lo, normal_and_pseudo_req(), false)
            .unwrap();
        let rev_lo_box = rev_span_lo.normal.unwrap();
        assert_encloses_joined_samples(
            &rev_lo_box,
            rev_span_lo.pseudo.as_ref(),
            &joined_rev,
            9.2,
            9.8,
        );
    }

    #[test]
    fn wr34_disjoint_degenerate_and_empty_queries() {
        let k_fixed = Kernel::default();

        let empty = CompositeCurve::new(3);
        let any_ivl = Extent1d::from_min_max(0.0, 10.0);
        assert!(empty
            .calculate_bounding_box(&k_fixed, &any_ivl, normal_req(), false)
            .unwrap()
            .normal
            .unwrap()
            .is_init());

        let seg0 = line_on_interval([0.0, 0.0, 0.0], [2.0, 0.0, 0.0], 5.0, 7.0);
        let seg1 = line_on_interval([2.0, 3.0, 0.0], [2.0, 0.0, 0.0], 0.0, 3.0);
        let c = CompositeCurve::with_curves(3, vec![seg0, seg1], false, Some(&[true, false]), None)
            .unwrap();
        assert_eq!(c.natural_interval(), Extent1d::from_min_max(5.0, 10.0));

        // [0.0, 2.5] lies strictly below [5.0, 10.0]: default spuriously hits shifted
        // seg1 [2.0, 5.0], whereas fixed WR-34 leaves the box uninitialised.
        let below = Extent1d::from_min_max(0.0, 2.5);
        assert!(c
            .calculate_bounding_box(&k_fixed, &below, normal_req(), false)
            .unwrap()
            .normal
            .unwrap()
            .is_init());
        assert!(c
            .calculate_bounding_box(
                &k_fixed,
                &Extent1d::from_min_max(10.5, 12.0),
                normal_req(),
                false,
            )
            .unwrap()
            .normal
            .unwrap()
            .is_init());

        // Degenerate seam query [7.0, 7.0] hits seg0's end (u = 7) and reversed seg1's
        // end (u = 3), both at (2, 0, 0).
        let seam = c
            .calculate_bounding_box(&k_fixed, &Extent1d::from_value(7.0), normal_req(), false)
            .unwrap()
            .normal
            .unwrap();
        assert!((seam.min() - Vec3::new(2.0, 0.0, 0.0)).length() < 1e-12);
        assert!((seam.max() - Vec3::new(2.0, 0.0, 0.0)).length() < 1e-12);

        // An empty nested CompositeCurve segment has negative interval length and is skipped
        // without corrupting the composite offsets of later segments.
        let with_empty_seg = CompositeCurve::with_curves(
            3,
            vec![
                Curve::from(CompositeCurve::new(3)),
                line_on_interval([1.0, 2.0, 3.0], [4.0, 5.0, 6.0], 5.0, 7.0),
            ],
            false,
            None,
            None,
        )
        .unwrap();
        let nested_box = with_empty_seg
            .calculate_bounding_box(
                &k_fixed,
                &Extent1d::from_min_max(5.0, 7.0),
                normal_req(),
                false,
            )
            .unwrap()
            .normal
            .unwrap();
        assert!((nested_box.min() - Vec3::new(1.0, 2.0, 3.0)).length() < 1e-12);
        assert!((nested_box.max() - Vec3::new(4.0, 5.0, 6.0)).length() < 1e-12);
    }

    /// [`proved_closer`] for the point `above` the middle of `orig` (a line along x at
    /// y = z = 0), offset `d`: the solved distance, upstream's answer and the proof's.
    fn closer_above(k: &Kernel, orig: &Curve, d: f64, above: f64) -> (bool, bool) {
        let t = orig.natural_interval().evaluate(0.5);
        let foot = orig.evaluate_point(k, t).unwrap();
        let p = foot + Vec3::new(0.0, above, 0.0);
        let solved = p.distance(foot);
        let cutoff = d * (1.0 - EFF_ZERO);
        let proved = proved_closer(k, orig, Some(t), p, solved, cutoff).unwrap();
        (solved < cutoff, proved)
    }

    #[test]
    fn a_point_is_closer_to_a_curve_only_where_its_rounding_proves_it() {
        // #18514: a line 1000 from the origin, an offset of 0.0175 above its middle.
        // `crv_point_error` bounds the line's points (degree 1: 2p + 2 = 4 levels) by
        // e = 16 * 4 * eps * 1010 = 1.4e-11. A point 3e-12 of the offset (5e-14) inside it
        // is below upstream's cutoff `d (1 - 1e-12)` (d - 1.75e-14), but not proved
        // closer: the bound is 2e. 1.5e inside is not proved either (d + 0.5e with the
        // bound); 2.5e inside is (d - 0.5e), so a bound of e or 3e fails a row. Four e
        // inside are proved, and so is half the offset.
        let k = Kernel::default();
        let orig = line([1000.0, 0.0, 0.0], [1010.0, 0.0, 0.0]);
        let e = orig
            .point_error_bound(orig.natural_interval().evaluate(0.5))
            .unwrap();
        let expected = 16.0 * 4.0 * f64::EPSILON * 1010.0;
        assert!((e - expected).abs() <= 1e-3 * expected, "{e}");
        let d = 0.0175;
        for (above, upstream, proved) in [
            (d, false, false),
            (d * (1.0 - 3e-12), true, false),
            (d - e, true, false),
            (d - 1.5 * e, true, false),
            (d - 2.5 * e, true, true),
            (d - 4.0 * e, true, true),
            (0.5 * d, true, true),
        ] {
            assert_eq!(
                closer_above(&k, &orig, d, above),
                (upstream, proved),
                "{above}"
            );
        }
        // The issue's curves are arcs: rational quadratics, whose bound carries their
        // weights. A quarter arc of radius 9 about (1000, 0, 0), from 45 to 135 degrees, has
        // control points up to x = 1000 + 9 / sqrt 2 and weights 1 and 1 / sqrt 2:
        // e = 16 * 6 * eps * (1000 + 9 / sqrt 2) * sqrt 2 = 3.0e-11, the same two rows.
        let arc = ArcDefinition {
            centre: Point3::new(1000.0, 0.0, 0.0),
            axis: Vec3::Z,
            reference: Vec3::X,
            radius: 9.0,
            start: std::f64::consts::FRAC_PI_4,
            end: 3.0 * std::f64::consts::FRAC_PI_4,
        };
        let orig = PathPiece::of_arc(&k, &arc).unwrap().curve().clone();
        assert!(matches!(orig.kind(), CurveKind::Ellipse(_)));
        let e = orig
            .point_error_bound(orig.natural_interval().evaluate(0.5))
            .unwrap();
        let sqrt2 = std::f64::consts::SQRT_2;
        let expected = 16.0 * 6.0 * f64::EPSILON * (1000.0 + 9.0 / sqrt2) * sqrt2;
        assert!((e - expected).abs() <= 1e-3 * expected, "{e}");
        for (above, upstream, proved) in [
            (d, false, false),
            (d - 1.5 * e, true, false),
            (d - 2.5 * e, true, true),
        ] {
            assert_eq!(
                closer_above(&k, &orig, d, above),
                (upstream, proved),
                "arc {above}"
            );
        }
        // An offset of 10 from a line 100 from the origin: upstream's margin, 1e-11, is wider
        // than the bound, 2 * 16 * 4 * eps * 110 = 3.1e-12. A point 1e-12 inside, kept
        // upstream, is kept; one 4e-12 past upstream's cutoff is dropped, as upstream drops it.
        let orig = line([100.0, 0.0, 0.0], [110.0, 0.0, 0.0]);
        let d = 10.0;
        assert_eq!(closer_above(&k, &orig, d, d - 1e-12), (false, false));
        let past = d * (1.0 - EFF_ZERO) - 4e-12;
        assert_eq!(closer_above(&k, &orig, d, past), (true, true));
        // A curve kind with no point error bound (a composite) keeps upstream's test.
        let composite = Curve::from(
            CompositeCurve::with_curves(
                3,
                vec![line([0.0; 3], [10.0, 0.0, 0.0])],
                false,
                None,
                None,
            )
            .unwrap(),
        );
        assert!(composite.point_error_bound(5.0).is_none());
        let p = Vec3::new(5.0, 0.0175 * (1.0 - 3e-12), 0.0);
        let solved = p.y;
        let cutoff = 0.0175 * (1.0 - EFF_ZERO);
        assert!(proved_closer(&k, &composite, Some(5.0), p, solved, cutoff).unwrap());
        let p = Vec3::new(5.0, 0.0175, 0.0);
        assert!(!proved_closer(&k, &composite, Some(5.0), p, p.y, cutoff).unwrap());
    }
}
