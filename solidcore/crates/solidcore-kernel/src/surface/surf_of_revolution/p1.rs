//! `SmSurfOfRevolution`, part 1: the surface object ([`SurfOfRevolution`]) with its
//! construction (co-ported `CreateCanonical` and `MakeNurb`), equality, the polar
//! converter rebuild, the iso-parametric curves (circles in the sweep direction),
//! directrices and generators, the NURB to STEP parameter conversion, STEP
//! evaluation, the plane intersection's special cases, the start-plane transform,
//! the small queries, and the iso-circle test of B-spline surfaces
//! ([`test_for_iso_circles`]).
//!
//! Upstream: `source/SMLib/src/SmSurfOfRevolution.cpp`,
//! `source/SMLib/inc/SmSurfOfRevolution.h`.
//!
//! | Rust                                              | Upstream                                         |
//! |---------------------------------------------------|--------------------------------------------------|
//! | [`SurfOfRevolution`], [`SurfOfRevolution::new`]   | `SmSurfOfRevolution`, `SmSurfOfRevolution(pGenCurve, crOrigin, crXAxis, crYAxis, crAnalUVDomain, bSwapUV)` |
//! | [`SurfOfRevolution::empty`]                       | `SmSurfOfRevolution()`                           |
//! | `Clone`                                           | `SmSurfOfRevolution(const SmSurfOfRevolution&)`  |
//! | `Drop` (implicit)                                 | `~SmSurfOfRevolution`                            |
//! | [`SurfOfRevolution::approx_eq`]                   | `operator==`                                     |
//! | [`SurfOfRevolution::create_canonical`]            | `CreateCanonical` (co-ported from `surface.surf_of_revolution_p2`) |
//! | [`SurfOfRevolution::make_nurb`], [`SurfOfRevolution::make_nurb_with_sweep_params`] | `MakeNurb`, `MakeNurbWithSweepParams` (co-ported from `_p2`, `_p3`) |
//! | `rebuild_polar_converter` (crate)                 | `RebuildPolarConverter`                          |
//! | [`SurfOfRevolution::max_analytic_domain`]         | `GetMaxAnalyticDomain`                           |
//! | [`SurfOfRevolution::gen_dir_param_extent`]        | `GetGenDirParamExtent`                           |
//! | [`SurfOfRevolution::create_iso_parametric_curve`], [`RevolutionIsoCurve`] | `CreateIsoParametricCurve`     |
//! | [`SurfOfRevolution::create_directrix_at_generator_param`], [`DirectrixAtGeneratorParam`] | `CreateDirectrixAtGeneratorParam` |
//! | [`SurfOfRevolution::create_generator_from_angle`] | `CreateGeneratorFromAngle`                       |
//! | [`SurfOfRevolution::convert_uv_from_nurbs_to_step`] | `ConvertUVFromNURBSToSTEP`                     |
//! | [`SurfOfRevolution::evaluate_step`], [`SurfOfRevolution::evaluate_step_point`] | `EvaluateSTEP`, `EvaluateSTEPPoint` |
//! | [`SurfOfRevolution::intersect_with_plane`]        | `IntersectWithPlane`                             |
//! | [`SurfOfRevolution::is_bounded`]                  | `IsBounded`                                      |
//! | [`SurfOfRevolution::transform_point_to_start_plane`] | `TransformPointToStartPlane`                  |
//! | [`SurfOfRevolution::is_kind_of`], [`SurfOfRevolution::TYPE`], [`SurfOfRevolution::type_code`], [`SurfOfRevolution::type_string`], [`SurfOfRevolution::class_string`] | `IsKindOf`, `GetType`, `GetTypeString`, `GetClassString` (`SM_COMMON`) |
//! | [`SurfOfRevolution::swap_uv`], [`SurfOfRevolution::step_uv_domain`], [`SurfOfRevolution::start_angle_deg`], [`SurfOfRevolution::end_angle_deg`], [`SurfOfRevolution::gen_curve`], [`SurfOfRevolution::position`], [`SurfOfRevolution::have_polar_conversion`] | `GetSwapUV`, `GetSTEPUVDomain`, `GetStartAngleDeg`, `GetEndAngleDeg`, `GetGenCurve`, `GetPosition`, `HavePolarConversion` (inline) |
//! | [`SurfOfRevolution::set_context`], [`SurfOfRevolution::toggle_swap_uv_bit`], [`SurfOfRevolution::set_out_of_bounds_enabled`] | `SetContext`, `ToggleSwapUVBit`, `SetOutOfBoundsEnabled` (inline) |
//! | [`test_for_iso_circles`], [`IsoCircles`]          | `sm_TestForIsoCircles`                           |
//!
//! Deviations:
//! - **The polar circle spans the sweep interval (#18461, not upstream).**
//!   `RebuildPolarConverter` gives its sweep circle the surface's sweep interval before the
//!   table is set up on it, where the angles `CreateIsoParametricCurve` measured from the
//!   NURB's end points are that interval's to rounding: one point each to the scaled zero
//!   of the circle's coordinates ([`crate::curve::ellipse::p2::same_point_angles`]).
//!   Upstream keeps the measured angles. Such an angle is off by the rounding of the points'
//!   coordinates over the circle's radius: for a small circle far from the origin (radius
//!   0.01 at 130 mm) that is past `SmSurfOfRevolution` Test #7's tolerance, which compares
//!   the two intervals. Measured angles in another turn than the sweep interval, or off it
//!   by more than rounding, are kept as upstream keeps them.
//! - **The sweep's angles are the profile's (not upstream).** The polar converter's circle of
//!   this class measures its angles from the generator's point on it
//!   (`SurfOfRevolution::measured_from_the_profile`), as the evaluation turns the generator by `u`.
//!   Upstream measures them from the placement's X axis, which need not face that point (a
//!   profile that crosses the axis or whose plane misses it), so its conversions between
//!   the NURB's parameters and the STEP ones were off by the angle between the two. A cone,
//!   sphere or torus evaluates from its placement and keeps its own circle.
//! - **A whole turn within rounding (#2928, not upstream).** `MakeNurbWithSweepParams` sweeps
//!   a window past 360° by no more than `SM_EFF_ZERO` of a turn as the whole turn, where
//!   upstream asks `CreateCircleSegment` for the span as is and is refused past 360°.
//! - **Meridians keep their kind (not upstream).** `IntersectWithPlane` through the axis
//!   rotates a circle generator (a torus's) as the circle it is, where upstream rotates its
//!   `SmBSplineCurve` part (WR-721, #2405).
//! - **Meridians tangent to a side stay whole (not upstream, #15049).** Where both surfaces
//!   are faces' (`revolved_contact_tol`), `IntersectWithPlane` trims a meridian to the plane's
//!   domain without breaking it where it stays inside on both sides
//!   (`Plane::trim_curve_to_plane_domain_joined`).
//! - **Derived class.** `SmSurfOfRevolution` derives from `SmBSplineSurface`; the base
//!   object is the [`SurfOfRevolution::base`] field. The surface joins
//!   [`crate::surface::surface::SurfaceKind`] with the units porting its remaining
//!   virtual overrides (`_p2`, `_p3`). The NURB and polar-converter rebuilds reach
//!   `CreateIsoParametricCurve` through a `SweepIsoFn` so that a derived class
//!   (`SmTorus`, [`crate::surface::torus`]; `SmCone`, [`crate::surface::cone`])
//!   supplies its override, as upstream's virtual call does.
//! - **Generator.** `m_pGenCurve` is a [`Curve`] of a kind derived from
//!   `SmBSplineCurve` (B-spline, ellipse, line, hyperbola, parabola); the other kinds
//!   are rejected (`InvalidInput`) where upstream casts. It is only `None` for the
//!   empty I/O surface. Its owner is not set: a free surface has no
//!   [`crate::geom::object::ObjectRef`] to give it. Upstream's owner-driven step in the
//!   generator's `MakeNurb` (reparameterising an analytic generator to
//!   `GetGenDirParamExtent`) is therefore not applied when `MakeNurbWithSweepParams`
//!   adjusts the generator's STEP interval (only when the surface's V domain differs
//!   from it; never through [`SurfOfRevolution::create_canonical`]).
//! - **Polar converter.** Upstream's converter owns the sweep circle it was set up
//!   with (`bIsBorrowed = FALSE`); here that circle is the `polar_curve` field and the
//!   table is set up on it with the converter of the circle's own table left alone,
//!   as upstream. `operator==` compares the tables and, both being present, the
//!   circles.
//! - **Out-of-bounds evaluation.** `SmTemporaryChangeValue` gives the generator the
//!   surface's out-of-bounds flag for the evaluation; only a B-spline generator reads
//!   it (the analytic STEP evaluators ignore it), so only that kind is copied with the
//!   flag changed.
//! - **Arguments.** Out-params become return values; `SmContext` arguments and the
//!   arguments upstream marks `NotUsed` (`CreateIsoParametricCurve`'s approximation
//!   tolerance, `EvaluateSTEP`'s side flags, `IntersectWithPlane`'s UV domain and
//!   angle tolerance) are dropped. `EvaluateSTEP` entries it does not write are `0`
//!   (upstream leaves the caller's values). Unequal STEP derivative orders retain
//!   release C++ behavior despite its equal-order assertion: unevaluated generator
//!   derivatives keep `SmVector3d`'s default `UNDEF` values. Boundary iso curves
//!   require the sweep-only (`hv = 0`) case, whose outputs are fully evaluated.
//! - **Statuses.** Calls whose status upstream ignores keep upstream's values, except
//!   that [`SolidError::Unported`] always propagates and a failure whose output
//!   upstream would read uninitialised (a failed generator or surface evaluation, a
//!   failed iso curve in `RebuildPolarConverter`) is returned.
//! - **`RebuildPolarConverter`** makes a missing NURB first, as its upstream
//!   `GetNaturalUVDomain` does (a lazy surface that is transformed or edited gets its
//!   NURB there); called from `MakeNurbWithSweepParams` it does not, which bounds the
//!   recursion upstream would enter if that NURB were missing.
//! - **Unported callees.** `ConvertUVFromNURBSToSTEP` without exact polar conversion
//!   needs `SmSTEPSurface` (unit `surface.surface_p1`), which returns
//!   [`SolidError::Unported`].
//! - **`IntersectWithPlane`** (its body below the plane box ported by
//!   `surface.plane_p2`) takes a bare [`Plane`], which has no owner: its pseudo box is
//!   expanded by `SM_ZONE_TOL_3D` (upstream: the zone tolerance of the plane's face or
//!   B-rep, `SmSurface::GetFace`, `NULL` for a plane without one). Through
//!   `Surface::global_surface_intersect` the plane's owner is passed
//!   (`intersect_with_plane_owned`): a face-owned plane expands by the face tolerance
//!   its B-rep cached on the surface, and returns [`SolidError::Unported`]
//!   (`SmFace::GetTolerance`) without it. It takes a [`Kernel`] for the curve
//!   operations.
//! - **`sm_TestForIsoCircles`** returns its outputs in [`IsoCircles`]; the ones
//!   upstream leaves unwritten (no non-degenerate iso curve, no second plane) are
//!   `None`. With parallel iso planes `smgu_IntersectTwoPlanes` writes no line, so the
//!   common-axis test keeps comparing the last line found, as upstream.

use crate::curve::curve::p7::PropertyAnalysisOptions;
use crate::curve::curve::{Curve, CurveKind, CurvePropertyType};
use crate::curve::ellipse::p2::{same_point_angles, set_up_polar_conversion_to_scale};
use crate::curve::ellipse::{Ellipse, EllipseOptions, PolarConversion};
use crate::error::surface::{AnalyticCheck, SurfaceFailure};
use crate::error::{ignore_status, ignored, Failure, Result, SolidError};
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::geom::geom_utility::p1::{
    line_closest_point, line_point_distance, transform_point_to_start_plane, StartPlanePoint,
};
use crate::geom::geom_utility::p2::{intersect_two_planes, PlanesIntersection};
use crate::geom::pseudo_box::PseudoBox;
use crate::geom::solution_array::{ObjectKind, SolutionObject, SolutionType};
use crate::geom::tol::{are_same, is_zero, ZONE_TOL_3D};
use crate::geom::vector2d::Point2;
use crate::geom::vector3d::{sqrt, Point3, Vec3};
use crate::kernel::Kernel;
use crate::math::det;
use crate::math::{rad_to_deg, EFF_ZERO, EFF_ZERO_DEG, EFF_ZERO_SQRT, PI};
use crate::nurbs::b_spline_curve::{BSplineCurve, BoundingBoxRequest as CurveBoxRequest};
use crate::nurbs::b_spline_surface::{
    BSplineSurface, BSplineSurfaceForm, IsoCurveOptions, SurfParamType,
};
use crate::surface::plane::p2::PlaneOwner;
use crate::surface::plane::Plane;
use crate::surface::surface::p2::{
    scale_step_angular_derivatives, SurfaceIntersection, TsectCurveType, SURF_OF_REVOLUTION_TYPE,
};

pub(crate) const OP_GEN: &str = "surface::surf_of_revolution::p1::SurfOfRevolution::gen_curve";
const OP_CANONICAL: &str = "surface::surf_of_revolution::p1::SurfOfRevolution::create_canonical";
const OP_REBUILD: &str =
    "surface::surf_of_revolution::p1::SurfOfRevolution::rebuild_polar_converter";
const OP_DIRECTRIX: &str =
    "surface::surf_of_revolution::p1::SurfOfRevolution::create_directrix_at_generator_param";
const OP_EVAL_STEP: &str = "surface::surf_of_revolution::p1::SurfOfRevolution::evaluate_step";
const OP_ISO_CIRCLES: &str = "surface::surf_of_revolution::p1::test_for_iso_circles";
const OP_XPLANE: &str = "surface::surf_of_revolution::p1::SurfOfRevolution::intersect_with_plane";

/// The generator's handle in `IntersectWithPlane`'s property analysis: its natural
/// interval (what upstream reads through the curve pointer).
#[derive(Debug, Clone, Copy, PartialEq)]
struct GenHandle(Extent1d);

impl SolutionObject for GenHandle {
    fn kind(&self) -> ObjectKind {
        ObjectKind::Curve
    }

    fn natural_interval(&self) -> Option<Extent1d> {
        Some(self.0)
    }
}

/// `ANALYTIC_TOL_SCALE` (`SmConfig.h`).
const ANALYTIC_TOL_SCALE: f64 = 100.0;

// ---- the generator (a curve derived from SmBSplineCurve) -------------------------------

/// The `SmBSplineCurve` base object of a generator.
pub(crate) fn gen_base(c: &Curve) -> Result<&BSplineCurve> {
    match c.kind() {
        CurveKind::BSpline(b) => Ok(b),
        CurveKind::Ellipse(e) => Ok(e.base()),
        CurveKind::Line(l) => Ok(l.base()),
        CurveKind::Hyperbola(h) => Ok(h.base()),
        CurveKind::Parabola(p) => Ok(p.base()),
        _ => Err(not_b_spline()),
    }
}

/// The `SmBSplineCurve` base object of a generator, mutably (`None` for a kind not
/// derived from `SmBSplineCurve`).
pub(crate) fn gen_base_mut(c: &mut Curve) -> Option<&mut BSplineCurve> {
    match c.kind_mut() {
        CurveKind::BSpline(b) => Some(b),
        CurveKind::Ellipse(e) => Some(&mut e.base),
        CurveKind::Line(l) => Some(&mut l.base),
        CurveKind::Hyperbola(h) => Some(&mut h.base),
        CurveKind::Parabola(p) => Some(p.base_mut()),
        _ => None,
    }
}

pub(crate) const fn not_b_spline() -> SolidError {
    SolidError::invalid_input(OP_GEN, "generator is not derived from SmBSplineCurve")
}

/// `GetSTEPInterval` of a generator.
pub(crate) fn gen_step_interval(c: &Curve) -> Result<Extent1d> {
    match c.kind() {
        CurveKind::BSpline(b) => Ok(b.step_interval()),
        CurveKind::Ellipse(e) => Ok(e.step_interval()),
        CurveKind::Line(l) => Ok(l.step_interval()),
        CurveKind::Hyperbola(h) => Ok(h.step_interval()),
        CurveKind::Parabola(p) => Ok(p.step_interval()),
        _ => Err(not_b_spline()),
    }
}

/// `EvaluateSTEP(dT, lNumDerivs, TRUE, aDerivs)` of a generator (virtual: the
/// analytic STEP evaluators, else the NURB evaluation).
fn gen_evaluate_step(k: &Kernel, c: &Curve, t: f64, num_derivs: usize) -> Result<Vec<Vec3>> {
    match c.kind() {
        CurveKind::Ellipse(e) => e.evaluate_step(t, num_derivs),
        CurveKind::Line(l) => Ok(l.evaluate_step(t, num_derivs)),
        CurveKind::Hyperbola(h) => h.evaluate_step(t, num_derivs),
        CurveKind::Parabola(p) => p.evaluate_step(t, num_derivs),
        CurveKind::BSpline(_) => crate::curve::curve::p2::evaluate_step(k, c, t, num_derivs, true),
        _ => Err(not_b_spline()),
    }
}

/// `GetMaxAnalyticDomain` of a generator.
pub(crate) fn gen_max_analytic_domain(k: &Kernel, c: &Curve) -> Result<Extent1d> {
    match c.kind() {
        CurveKind::BSpline(b) => b.max_analytic_domain(k),
        CurveKind::Ellipse(e) => Ok(e.max_analytic_domain()),
        CurveKind::Line(l) => Ok(l.max_analytic_domain()),
        CurveKind::Hyperbola(h) => Ok(h.max_analytic_domain()),
        CurveKind::Parabola(p) => Ok(p.max_analytic_domain()),
        _ => Err(not_b_spline()),
    }
}

/// `AdjustSTEPInterval` of a generator (without owner, see the module notes).
pub(crate) fn gen_adjust_step_interval(k: &Kernel, c: &mut Curve, ivl: &Extent1d) -> Result<()> {
    match c.kind_mut() {
        CurveKind::BSpline(b) => b.adjust_step_interval(k, ivl),
        CurveKind::Ellipse(e) => e.adjust_step_interval(k, ivl, None),
        CurveKind::Line(l) => l.adjust_step_interval(ivl),
        CurveKind::Hyperbola(h) => h.adjust_step_interval(ivl, None),
        CurveKind::Parabola(p) => p.adjust_step_interval(ivl, None),
        _ => Err(not_b_spline()),
    }
}

/// `GetOrCreateGwNurbPointer` of a generator: makes the NURB of an analytic kind when
/// missing (status ignored).
pub(crate) fn gen_ensure_nurb(k: &Kernel, c: &mut Curve) -> Result<()> {
    match c.kind_mut() {
        CurveKind::BSpline(_) => Ok(()),
        CurveKind::Ellipse(e) => {
            if e.base().gw_nurb().is_none() {
                ignore_status(e.make_nurb(k))?;
            }
            Ok(())
        }
        CurveKind::Line(l) => {
            if l.base().gw_nurb().is_none() {
                ignore_status(l.make_nurb())?;
            }
            Ok(())
        }
        CurveKind::Hyperbola(h) => {
            if h.base().gw_nurb().is_none() {
                ignore_status(h.make_nurb(None))?;
            }
            Ok(())
        }
        CurveKind::Parabola(p) => {
            if p.base().gw_nurb().is_none() {
                ignore_status(p.make_nurb(None))?;
            }
            Ok(())
        }
        _ => Err(not_b_spline()),
    }
}

/// The generator `c` with the out-of-bounds flag `enabled`
/// (`SmTemporaryChangeValue<SmBoolean>(m_pGenCurve->GetOutOfBoundsEnabled(), ..)`):
/// only the B-spline evaluation reads the flag, so only that kind is copied.
pub(crate) fn gen_with_out_of_bounds(c: &Curve, enabled: bool) -> Option<Curve> {
    match c.kind() {
        CurveKind::BSpline(b) if b.is_out_of_bounds_enabled() != enabled => {
            let mut b = b.clone();
            b.set_out_of_bounds_enabled(enabled);
            Some(Curve::from(b))
        }
        _ => None,
    }
}

/// The sweep iso-curve maker of the NURB and polar-converter rebuilds: upstream's
/// virtual `CreateIsoParametricCurve(.., eSurfParam, dIsoParameter, ..)` without trim
/// domain, of [`SurfOfRevolution`] or of a derived class (`SmTorus`).
pub(crate) type SweepIsoFn<'a> =
    &'a dyn Fn(&SurfOfRevolution, &Kernel, SurfParamType, f64) -> Result<Curve>;

// ---- results ---------------------------------------------------------------------------

/// The result of [`SurfOfRevolution::create_iso_parametric_curve`].
#[derive(Debug, Clone)]
pub struct RevolutionIsoCurve {
    /// The 3D iso-parametric curve (`rpNewIsoCurve`): a circle (an [`Ellipse`] of
    /// class `SmCircle`) in the sweep direction, else the B-spline extraction.
    pub curve: Curve,
    /// The achieved maximum gap (`pOptMaxGap3d`), always `0`.
    pub max_gap_3d: f64,
    /// The 2D UV line when asked for and built (`pOptUVIsoCurve`).
    pub uv_iso_curve: Option<Curve>,
}

/// The result of [`SurfOfRevolution::create_directrix_at_generator_param`].
#[derive(Debug, Clone)]
pub struct DirectrixAtGeneratorParam {
    /// The circular arc through the generator point (`rpDirectrix`).
    pub directrix: Curve,
    /// Its radius (`dRadius`).
    pub radius: f64,
    /// Its centre on the axis (`rAxisLocation`).
    pub axis_point: Point3,
}

/// The outputs of [`test_for_iso_circles`] (`sm_TestForIsoCircles`).
#[allow(clippy::struct_excessive_bools)] // upstream's six independent out-flags
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct IsoCircles {
    /// Every tested non-degenerate iso curve is a circular arc (`rbFoundCircles`).
    pub found_circles: bool,
    /// They lie on parallel planes (`rbParallelPlanes`).
    pub parallel_planes: bool,
    /// They lie on one plane (`rbSamePlane`).
    pub same_plane: bool,
    /// Their centres are on one axis (`rbCoaxialCenters`).
    pub coaxial_centers: bool,
    /// Their planes share one line (`rbCommonAxis`, torus minor circles).
    pub common_axis: bool,
    /// They all start and end on the same planes (`rbPlanarGenCurve`).
    pub planar_gen_curve: bool,
    /// Radius of the first non-degenerate iso curve (`rdRadius`).
    pub radius: Option<f64>,
    /// Its start and end angles in degrees (`rAngles`).
    pub angles: Option<Extent1d>,
    /// Its reference frame (`rReferenceFrame`).
    pub reference_frame: Option<Axis2Placement>,
    /// A point of the common line of the iso planes (`rCommonLinePoint`).
    pub common_line_point: Option<Point3>,
    /// Its unit direction (`rCommonLineVec`).
    pub common_line_vec: Option<Vec3>,
    /// Not upstream (#15039): the conditioning of the first iso curve's end angle, as
    /// [`end_angle_conditioning`] gives it; `None` where it could not be read.
    pub end_conditioning: Option<f64>,
}

/// Not upstream: whether a circle of radius `near`, its centre's coordinates up to
/// `coordinate`, gives a direction (its x-axis, the angles measured on it) too rounded to use
/// at the radius `far` of another circle of the same revolution. A direction taken from a
/// circle's points carries their rounding over the circle's radius, so it moves a point at
/// `far` by `f64::EPSILON * coordinate * far / near`; lost is where that passes the
/// analytic checks' tolerance there, `10 * EFF_ZERO * (1 + size)` (test 8 of a surface of
/// revolution, [`crate::surface::surface::assert_valid`]), the size taken as `coordinate + far`.
pub(crate) fn circle_direction_is_lost(near: f64, far: f64, coordinate: f64) -> bool {
    far > near
        && f64::EPSILON * coordinate * (far / near) > 10.0 * EFF_ZERO * (1.0 + coordinate + far)
}

// ---- the surface -----------------------------------------------------------------------

/// Not upstream (#32353): [`circle_direction_is_lost`] for the start circle of any generator but
/// a line, whose angles are read through several steps, each rounding: up to 1.4 times one
/// rounding measured on 1,800 rounds beside slightly wider ones. The far circle is taken from half
/// the tolerance on, so those steps stay within it.
pub(crate) fn start_direction_may_be_lost(near: f64, far: f64, coordinate: f64) -> bool {
    circle_direction_is_lost(near / 2.0, far, coordinate)
}

/// A surface of revolution (`SmSurfOfRevolution`): `S(u, v) = C(v) + cos(u) A(v) +
/// sin(u) B(v)` for the generator point `P(v)`, its projection `C(v)` onto the axis,
/// `A = P - C` and `B = Z x A`, with `u` the angle in degrees from the X axis about
/// the Z axis of [`SurfOfRevolution::position`] and `v` the generator's STEP
/// parameter, plus its B-spline surface (the sweep direction is NURB `u`, or `v` with
/// `swap_uv`) and the polar conversion table of the sweep direction.
#[derive(Debug, Clone)]
pub struct SurfOfRevolution {
    /// The `SmBSplineSurface` base object.
    pub(crate) base: BSplineSurface,
    /// `m_pGenCurve`: the generating curve (`None` only for [`Self::empty`]).
    pub(crate) gen_curve: Option<Curve>,
    /// `m_bMakeNurbGenCurve`.
    pub(crate) make_nurb_gen_curve: bool,
    /// `m_bPlanarGenerator`: the generator is planar and on the X/Z plane.
    pub(crate) planar_generator: bool,
    /// `m_vPosition`: a point on the axis, the 0 degree direction and the axis (Z).
    pub position: Axis2Placement,
    /// `m_vAnalUVDomain`: angles in degrees (x) by generator parameters (y).
    pub anal_uv_domain: Extent2d,
    /// `m_bSwapUV`: the NURB's v is the sweep direction.
    pub(crate) swap_uv: bool,
    /// `m_vPolarConverter`: the sweep direction's conversion table.
    pub(crate) polar: PolarConversion,
    /// The original sweep curve `m_vPolarConverter` owns (`m_cpCurve`), retaining
    /// its object identity while numerical users borrow the ellipse kind.
    pub(crate) polar_curve: Option<Curve>,
}

impl SurfOfRevolution {
    /// An evaluation copy with an exact, owner-preserving generator. `depth` is
    /// the generator's depth in the shared `MAX_GEOMETRY_NESTING` (32) geometry traversal.
    pub(crate) fn clone_for_evaluation(&self, depth: usize) -> Result<Self> {
        let gen_curve = self
            .gen_curve
            .as_ref()
            .map(|c| c.clone_for_evaluation_depth(depth))
            .transpose()?;
        let polar_curve = self.polar_curve.as_ref().map(|curve| {
            let mut copy = curve.clone();
            if let (CurveKind::Ellipse(copy), CurveKind::Ellipse(original)) =
                (copy.kind_mut(), curve.kind())
            {
                *copy.base_mut() = original.base().clone_exact();
            }
            copy
        });
        Ok(Self {
            base: self.base.clone_exact(),
            gen_curve,
            make_nurb_gen_curve: self.make_nurb_gen_curve,
            planar_generator: self.planar_generator,
            position: self.position,
            anal_uv_domain: self.anal_uv_domain,
            swap_uv: self.swap_uv,
            polar: self.polar.clone(),
            polar_curve,
        })
    }

    /// `SmSurfOfRevolution_TYPE` (`SURF_BASE_TYPE + 20`).
    pub const TYPE: i64 = SURF_OF_REVOLUTION_TYPE;

    /// A copy whose B-spline objects (the base surface, the generator and the sweep
    /// circle) are kept exactly ([`BSplineSurface::clone_exact`],
    /// [`BSplineCurve::clone_exact`]): `Clone` goes through the `copy`s, which fix the
    /// knots up, while upstream works on the original objects.
    #[must_use]
    pub fn clone_exact(&self) -> Self {
        Self {
            base: self.base.clone_exact(),
            gen_curve: self.gen_curve.as_ref().map(Curve::clone_exact_bounded),
            make_nurb_gen_curve: self.make_nurb_gen_curve,
            planar_generator: self.planar_generator,
            position: self.position,
            anal_uv_domain: self.anal_uv_domain,
            swap_uv: self.swap_uv,
            polar: self.polar.clone(),
            polar_curve: self.polar_curve.as_ref().map(Curve::clone_exact_bounded),
        }
    }

    // ---- construction ---------------------------------------------------------------

    /// The empty surface `ReadFromDB` fills (`SmSurfOfRevolution()`): no generator, no
    /// NURB, the identity placement and an "inside out" domain.
    #[must_use]
    pub fn empty() -> Self {
        Self {
            base: BSplineSurface::new(),
            gen_curve: None,
            make_nurb_gen_curve: false,
            planar_generator: false,
            position: Axis2Placement::IDENTITY,
            anal_uv_domain: Extent2d::new(),
            swap_uv: false,
            polar: PolarConversion::new(),
            polar_curve: None,
        }
    }

    /// The surface sweeping `gen_curve` about the axis through `origin` normal to
    /// `x_axis` and `y_axis` over `anal_uv_domain` (angles in degrees by generator
    /// parameters), without NURB (constructor). The generator's STEP interval should
    /// equal the domain's V interval (upstream only logs otherwise). The generator
    /// is marked planar when it is planar within `ANALYTIC_TOL_SCALE * SM_EFF_ZERO *
    /// (1 + |mid point|)` and on the X/Z plane.
    ///
    /// # Errors
    ///
    /// `InvalidInput` for a generator not derived from `SmBSplineCurve`; those of the
    /// generator's mid-point evaluation and plane test (statuses upstream ignores but
    /// whose outputs it then reads).
    pub fn new(
        k: &Kernel,
        mut gen_curve: Curve,
        origin: Point3,
        x_axis: Vec3,
        y_axis: Vec3,
        anal_uv_domain: Extent2d,
        swap_uv: bool,
    ) -> Result<Self> {
        // (the generator must be derived from SmBSplineCurve)
        gen_base(&gen_curve)?;
        let mut surf = Self {
            base: BSplineSurface::new(),
            gen_curve: None,
            make_nurb_gen_curve: false,
            planar_generator: true,
            position: Axis2Placement::new(origin, x_axis, y_axis),
            anal_uv_domain,
            swap_uv,
            polar: PolarConversion::new(),
            polar_curve: None,
        };

        // (the STEP interval / VInterval mismatch only logs upstream)

        // set form factor
        surf.base
            .set_b_spline_surface_form(BSplineSurfaceForm::SurfOfRevolution);

        // When given a generator curve - see if its on the X/Z plane
        let pnt = gen_curve.evaluate_point(k, gen_curve.natural_interval().evaluate(0.5))?;
        let tol_3d = ANALYTIC_TOL_SCALE * EFF_ZERO * (1.0 + pnt.max_dimension());

        // when curve is not planar
        // (when curve is not planar, mark that; else see if it is on the X/Z plane)
        if gen_curve.is_planar(k, tol_3d)?.is_planar {
            // `pGenCurve->IsOnPlane(..)` is called on the generator itself, whose
            // `GetOrCreateGwNurbPointer` runs its own `MakeNurb` (a two-point `SmLine` has no
            // NURB yet): the NURB is made on the generator here, as upstream
            gen_ensure_nurb(k, &mut gen_curve)?;
            let on = gen_base(&gen_curve)?.is_on_plane(origin, y_axis, tol_3d, None)?;
            if !on.on_plane {
                surf.planar_generator = false;
            }
        } else {
            surf.planar_generator = false;
        }

        surf.gen_curve = Some(gen_curve);
        Ok(surf)
    }

    /// The surface of one full revolution of `swept_curve` about the axis through
    /// `axis_point` along `axis_direction` (`CreateCanonical`, co-ported from unit
    /// `surface.surf_of_revolution_p2`): the X axis points from the axis point to the
    /// curve's point at parameter 0 when the STEP interval holds it (WR-738; upstream
    /// takes the STEP start point), else to its start; when that point is on the axis,
    /// to its start, and when that is on the axis too, to its point at 45%. A point is
    /// on the axis by its distance from it (upstream: within 1 degree of its
    /// direction): [`Self::create_canonical_off_axis`] with no distance of its own,
    /// only `SM_EFF_ZERO`. The domain is `[0, 360]` by the curve's STEP interval; the
    /// NURB is made by
    /// [`Self::make_nurb`]. A zero axis (squared length below `SM_EFF_ZERO_SQ`) is
    /// taken as `(0, 0, 1)`, as upstream's unchecked `Unitize`.
    ///
    /// # Errors
    ///
    /// `SM_ERR` when the curve lies on the axis (no Y axis); those of the curve's STEP
    /// evaluation, [`Self::new`] and [`Self::make_nurb`].
    pub fn create_canonical(
        k: &Kernel,
        swept_curve: Curve,
        axis_point: Point3,
        axis_direction: Vec3,
        swap_uv: bool,
    ) -> Result<Self> {
        Self::create_canonical_off_axis(k, swept_curve, axis_point, axis_direction, swap_uv, 0.0)
    }

    /// [`Self::create_canonical`] with a point on the axis when it lies within
    /// `on_axis_tol` of it (never less than `SM_EFF_ZERO`; not upstream, #17204): a
    /// revolve passes its B-rep's tolerance, within which the profile's vertex is on
    /// the axis for the body (its circle a pole). The frame's X axis is the direction
    /// from the axis to a point of the curve, so it must come from a point off the
    /// axis by more than that: a profile end left a hair past the axis (a sketch
    /// solver's 3e-11 mm) points the other way, the frame then faces away from the
    /// profile, half a turn from the polar converter's sweep circle (which already
    /// takes the pole for degenerate and starts at the 45% point), and the face's
    /// edges lie half a turn off its surface.
    ///
    /// # Errors
    ///
    /// As [`Self::create_canonical`], and `on_axis_tol` not finite or negative.
    pub fn create_canonical_off_axis(
        k: &Kernel,
        swept_curve: Curve,
        axis_point: Point3,
        axis_direction: Vec3,
        swap_uv: bool,
        on_axis_tol: f64,
    ) -> Result<Self> {
        // a tolerance is a finite distance, never negative (a NaN would fall through to
        // the default and an infinite one would put every point on the axis)
        if !on_axis_tol.is_finite() || on_axis_tol < 0.0 {
            return Err(SolidError::surface(
                OP_CANONICAL,
                SurfaceFailure::ToleranceNotADistance,
            ));
        }

        // unitize the rotation axis (status ignored upstream)
        let z_vec = axis_direction.unitize_or_z();

        // locals
        let crv_ivl = gen_step_interval(&swept_curve)?;

        // the point at the profile's parameter origin when the interval holds it (WR-738;
        // upstream: the SweptCurve start point): the point the profile is defined from,
        // where an unbounded profile's start is SM_INFINITE_PARAMETER away (past the axis
        // for a line crossing it, so the frame would face the other nappe)
        let from_origin = crv_ivl.contains_value(0.0, 0.0);
        let ref_param = if from_origin { 0.0 } else { crv_ivl.min() };
        let mut pnt = first(&gen_evaluate_step(k, &swept_curve, ref_param, 0)?)?;

        // Vector from SweptCurve Start to RotAxis point
        let mut x_vec = pnt - axis_point;
        // on the axis by the point's distance from the axis, `|Z x x_vec|`, under the
        // bound the Y axis below is checked against (upstream: within 1 degree of its
        // direction, which takes a point far along the axis for one on it)
        // (or within `on_axis_tol` of it, #17204)
        let on_axis_sq = if on_axis_tol > EFF_ZERO {
            on_axis_tol * on_axis_tol
        } else {
            crate::math::EFF_ZERO_SQ
        };
        let on_axis = |x_vec: Vec3| z_vec.cross(x_vec).length_squared() < on_axis_sq;

        // a profile origin on the axis gives way to the start first, the point upstream
        // takes (a segment through the axis whose origin and 45% point are both on it,
        // e.g. `s (1, 0, 1)` on [-9, 11])
        if from_origin && on_axis(x_vec) {
            pnt = first(&gen_evaluate_step(k, &swept_curve, crv_ivl.min(), 0)?)?;
            x_vec = pnt - axis_point;
        }

        // when start point is on rot axis
        if on_axis(x_vec) {
            // try SweptCurve nearMidPoint
            pnt = first(&gen_evaluate_step(
                k,
                &swept_curve,
                crv_ivl.evaluate(0.45),
                0,
            )?)?;
            x_vec = pnt - axis_point;
        }

        // Y vec of rotCoordSystem
        let y_vec = z_vec.cross(x_vec);

        // sYVec can be 0,0,0 if revolving a line coincident with the axis
        if y_vec.length_squared() < crate::math::EFF_ZERO_SQ {
            return Err(SolidError::surface(
                OP_CANONICAL,
                SurfaceFailure::GeneratorOnAxis,
            ));
        }
        let mut y_vec = y_vec.unitize()?;
        // Not upstream (#32353): a product's rounding is a part of its factors' size, so with the
        // point `h` along the axis and `r` off it, Y is up to `eps h / r` from square to the axis
        // (2e-8 for 4000 and 2e-5), and the frame's Z, made from X and Y, is tilted from the axis
        // given by as much. Where that is more than rounding, the part along the axis is taken
        // out before the product. A cone's tip rounded to `r` near nothing leaves a part of any
        // length, which still has a direction; with none left, the 45% point gives it
        if y_vec.dot(z_vec).abs() > EFF_ZERO {
            let square = |v: Vec3| z_vec.cross(v - z_vec * z_vec.dot(v)).length_and_unit();
            let mut unit = square(x_vec);
            if unit.is_none() {
                let mid = crv_ivl.evaluate(0.45);
                let mid = first(&gen_evaluate_step(k, &swept_curve, mid, 0)?)?;
                unit = square(mid - axis_point);
            }
            if let Some((_, unit)) = unit {
                y_vec = unit;
            }
        }

        // Z vec of rotCoordSystem
        let x_vec = y_vec.cross(z_vec);

        // allocate full rotation SurfOfRevolution object
        let anal_uv_domain = Extent2d::from_bounds(0.0, crv_ivl.min(), 360.0, crv_ivl.max());
        let mut surf = Self::new(
            k,
            swept_curve,
            axis_point,
            x_vec,
            y_vec,
            anal_uv_domain,
            swap_uv,
        )?;

        // Make Nurb
        surf.make_nurb(k)?;
        Ok(surf)
    }

    /// Makes the NURB (`MakeNurb`, co-ported from unit `surface.surf_of_revolution_p2`):
    /// [`Self::make_nurb_with_sweep_params`] without sweep curve.
    ///
    /// # Errors
    ///
    /// Those of [`Self::make_nurb_with_sweep_params`].
    pub fn make_nurb(&mut self, k: &Kernel) -> Result<()> {
        self.make_nurb_with_sweep_params(k, None)
    }

    /// Makes the NURB (`MakeNurbWithSweepParams`, co-ported from unit
    /// `surface.surf_of_revolution_p3`): the generator rotated to the start angle
    /// (trimmed with the stored generator to the V domain when their intervals
    /// differ) swept by the domain's angle span
    /// ([`BSplineSurface::create_surf_of_revolution_with_line_vector`], whose sweep
    /// parameterisation follows `opt_sweep_curve` when given, else is by arc length for
    /// a line generator parallel to the axis); then the polar converter is rebuilt
    /// (status ignored).
    ///
    /// # Errors
    ///
    /// `SM_ERR_NULL_POINTER` without generator; those of the generator rotation, the
    /// interval adjustments and the sweep.
    pub fn make_nurb_with_sweep_params(
        &mut self,
        k: &Kernel,
        opt_sweep_curve: Option<&Curve>,
    ) -> Result<()> {
        self.make_nurb_with_sweep_params_using(k, opt_sweep_curve, &Self::own_sweep_iso)
    }

    /// [`Self::make_nurb_with_sweep_params`] with the polar converter rebuilt from the
    /// sweep iso curves of `iso` (upstream's virtual `CreateIsoParametricCurve`: a
    /// derived class such as `SmTorus` passes its override).
    pub(crate) fn make_nurb_with_sweep_params_using(
        &mut self,
        k: &Kernel,
        opt_sweep_curve: Option<&Curve>,
        iso: SweepIsoFn<'_>,
    ) -> Result<()> {
        // locals
        let surf_sweep_step_ivl = self.anal_uv_domain.u_interval();
        let surf_gen_step_ivl = self.anal_uv_domain.v_interval();
        // (the generator is borrowed once, beside the position, for the whole routine)
        let own = self
            .gen_curve
            .as_mut()
            .ok_or_else(|| SolidError::surface(OP_GEN, SurfaceFailure::SurfaceWithoutGenerator))?;
        let gen_curve_step_ivl = gen_step_interval(own)?;

        // get a GenCurve
        let mut gen_curve =
            generator_rotated_by(k, own, &self.position, surf_sweep_step_ivl.min())?;

        // When SurfaceCurve and generator intervals are not the same
        if !surf_gen_step_ivl.is_contained_by(&gen_curve_step_ivl, 0.0)
            || !gen_curve_step_ivl.is_contained_by(&surf_gen_step_ivl, 0.0)
        {
            // Trimming is needed.
            gen_adjust_step_interval(k, own, &surf_gen_step_ivl)?;
            gen_adjust_step_interval(k, &mut gen_curve, &surf_gen_step_ivl)?;
        }

        // Check if we need to create GenCurve's Nurb form
        gen_ensure_nurb(k, &mut gen_curve)?;

        // build the Nurb Surface (an SmLine generator parallel to the axis gets an
        // arc length sweep parameterisation)
        let line_vector = match gen_curve.kind() {
            CurveKind::Line(l) => Some(l.line_vector()),
            _ => None,
        };
        let tmp = BSplineSurface::create_surf_of_revolution_with_line_vector(
            k,
            gen_base(&gen_curve)?,
            line_vector,
            self.position.origin(),
            self.position.z_axis(),
            sweep_span_deg(surf_sweep_step_ivl.length()),
            self.swap_uv,
            opt_sweep_curve,
        )?;

        // Swap nurbs so that the old m_pNurb is deallocated
        self.base.nurb = tmp.nurb;

        // Set up the Polar conversion - create a sweep isoParametric curve
        ignore_status(self.rebuild_polar_converter_from(k, iso, false))?;
        Ok(())
    }

    /// Not upstream: whether `start`, the sweep circle at the generator's start, is too narrow
    /// for its angles to hold at the generator's far end ([`circle_direction_is_lost`], or
    /// [`start_direction_may_be_lost`] where the generator is no line): a cone
    /// from near its tip, or the arc of a round that runs round one a hair wider than itself
    /// (#32353). The far radius is read off the generator's ends (their distance from the
    /// axis), so no other sweep circle is made to decide. An unbounded generator (which has no
    /// far end) keeps the start circle.
    fn start_circle_is_too_narrow(&self, k: &Kernel, start: &Curve) -> Result<bool> {
        let (Some(gen), CurveKind::Ellipse(circle)) = (self.gen_curve.as_ref(), start.kind())
        else {
            return Ok(false);
        };
        if !gen.is_bounded() {
            return Ok(false);
        }
        let ivl = gen_step_interval(gen)?;
        if !ivl.is_bounded() {
            return Ok(false);
        }
        // the ends are at STEP parameters, so evaluated there: the line's own parameterisation
        // does not enter
        let end = |t: f64| -> Result<Option<Point3>> {
            Ok(ignored(gen_evaluate_step(k, gen, t, 0))?.and_then(|d| d.first().copied()))
        };
        let (Some(p), Some(q)) = (end(ivl.min())?, end(ivl.max())?) else {
            return Ok(false);
        };
        let (origin, axis) = (self.position.origin(), self.position.z_axis());
        let radius = |p: Point3| line_point_distance(origin, axis, p).0;
        let far = radius(p).max(radius(q));
        let coordinate = circle
            .position()
            .origin()
            .max_dimension()
            .max(p.max_dimension())
            .max(q.max_dimension());
        let lost = if matches!(gen.kind(), CurveKind::Line(_)) {
            circle_direction_is_lost
        } else {
            start_direction_may_be_lost
        };
        Ok(lost(circle.radius().abs(), far, coordinate))
    }

    /// Whether the angles of `sweep_iso`, a sweep circle of this surface, are its sweep
    /// interval, each end one point on the circle ([`same_point_angles`]).
    fn measures_the_sweep(&self, sweep_iso: &Curve) -> bool {
        let CurveKind::Ellipse(circle) = sweep_iso.kind() else {
            return false;
        };
        let (measured, sweep) = (circle.step_interval(), self.anal_uv_domain.u_interval());
        let scale = circle.position().origin().max_dimension() + circle.radius().abs();
        same_point_angles(circle, measured.min(), sweep.min(), scale)
            && same_point_angles(circle, measured.max(), sweep.max(), scale)
    }

    /// This class's `CreateIsoParametricCurve` without trim domain, as a [`SweepIsoFn`],
    /// its angles measured from the profile ([`Self::measured_from_the_profile`]).
    pub(crate) fn own_sweep_iso(
        &self,
        k: &Kernel,
        surf_param: SurfParamType,
        iso_parameter: f64,
    ) -> Result<Curve> {
        let iso = self
            .create_iso_parametric_curve(k, surf_param, iso_parameter, None)?
            .curve;
        match iso.kind() {
            CurveKind::Ellipse(circle) => Ok(self
                .measured_from_the_profile(k, circle, iso_parameter)?
                .map_or(iso, Curve::from)),
            _ => Ok(iso),
        }
    }

    /// Not upstream: the largest distance from the axis of the generator's control points,
    /// which bounds the profile's distance from it (a NURB lies in the hull of its control
    /// points where its weights are positive; a zero weight puts its point at infinity).
    ///
    /// # Errors
    ///
    /// Those of the generator's control polygon (`SM_ERR` without a NURB).
    fn widest_control_point_radius(&self) -> Result<f64> {
        let (o, z) = (self.position.origin(), self.position.z_axis());
        let (points, _) = gen_base(self.gen()?)?.control_polygon()?;
        Ok(points.iter().fold(0.0_f64, |widest, &p| {
            let d = p - o;
            let r = (d - z * d.dot(z)).length();
            // a point at infinity (a zero weight) bounds nothing: `max` would drop its NaN
            if r.is_finite() {
                widest.max(r)
            } else {
                f64::INFINITY
            }
        }))
    }

    /// Not upstream: the sweep circle `circle` at the generator's NURB parameter `t` with its
    /// angles measured from the generator's own point there, where that point is not in the
    /// direction of the placement's X axis; `None` where it is, to the rounding of the
    /// coordinates of the surface's widest circle: the chord the angle makes there,
    /// `SM_EFF_ZERO * (1 + scale)`, the distance [`same_point_angles`] takes for one point.
    /// A kept circle leaves every circle of the NURB off its formula by that circle's chord,
    /// so the widest radius counts, bounded by
    /// [`Self::widest_control_point_radius`], and not the angle alone (a line 1e-6 off the X
    /// axis's half plane at radius 1 was 1e-6 off with an angle of 1e-4 degrees allowed) nor
    /// this circle's radius (a profile from 1e-4 off the axis out to 3, its X axis 1e-8 off
    /// its plane, was 3e-8 off at its far end). Turning by an angle below that is exact too,
    /// since the circle then starts at the profile's own point.
    ///
    /// The surface turns its generator by `u` ([`Self::evaluate_step`]; ISO 10303-42
    /// `surface_of_revolution`), so `u = 0` is the generator wherever it lies about the
    /// axis. `CreateIsoParametricCurve` measures from the X axis, which need not face the
    /// circle the polar converter is set up on: [`Self::create_canonical`] takes X from the
    /// profile's point at parameter 0 and the circle is at the profile's start, which is
    /// across the axis for a profile that crosses it and in any direction for one whose
    /// plane misses the axis.
    fn measured_from_the_profile(
        &self,
        k: &Kernel,
        circle: &Ellipse,
        t: f64,
    ) -> Result<Option<Ellipse>> {
        let (x, y) = (self.position.x_axis(), self.position.y_axis());
        let out = self.gen()?.evaluate_point(k, t)? - self.position.origin();
        let turned = det::atan2(out.dot(y), out.dot(x));
        // kept where turning moves no circle of the surface by more than the rounding of its
        // coordinates: a kept circle leaves every circle off by its radius times the angle, so
        // the widest the profile reaches counts, bounded by its control points' distance from the
        // axis. Not finite (a zero weight) or unknown (no NURB on the generator): the circle is
        // turned, which is exact. Not reached as measured: the constructor makes the generator's
        // NURB, and `make_nurb` refused the zero-weight profile tried
        let widest = self.widest_control_point_radius().unwrap_or(f64::INFINITY);
        let widest = widest.max(circle.radius().abs());
        let scale = circle.position().origin().max_dimension() + widest;
        if turned == 0.0
            || (widest.is_finite() && widest * turned.abs() <= EFF_ZERO * (1.0 + scale))
        {
            return Ok(None);
        }

        // the same arc, in the turn of the sweep interval
        let (sweep, measured) = (self.anal_uv_domain.u_interval(), circle.step_interval());
        let mut from = measured.min() - rad_to_deg(turned);
        from -= 360.0 * ((from - sweep.min()) / 360.0).round();

        let (c, s) = (det::cos(turned), det::sin(turned));
        Ellipse::new_circle(
            k,
            circle.position().origin(),
            x * c + y * s,
            y * c - x * s,
            Extent1d::from_min_max(from, from + measured.length()),
            circle.radius(),
            &EllipseOptions {
                dim: 3,
                nurb: Some(circle.base()),
                inside_out: false,
            },
        )
        .map(Some)
    }

    /// Rebuilds the polar converter from the sweep iso curve at the NURB domain's
    /// generator-direction start (or, when that circle is degenerate, at 45% of the
    /// domain) (`RebuildPolarConverter`); not upstream, from
    /// the end's circle instead where the start's is too narrow for its angles to hold at
    /// the end ([`circle_direction_is_lost`]). The iso curves are made by `iso` (upstream's
    /// virtual `CreateIsoParametricCurve`: this class's
    /// [`Self::create_iso_parametric_curve`] or a derived class's override).
    ///
    /// # Errors
    ///
    /// `SM_ERR` when both iso curves are degenerate; those of the iso curves (upstream
    /// then dereferences a null curve) and of the table set-up; `InvalidInput` when the
    /// iso curve is not a circle (upstream casts it).
    pub(crate) fn rebuild_polar_converter(
        &mut self,
        k: &Kernel,
        iso: SweepIsoFn<'_>,
    ) -> Result<()> {
        self.rebuild_polar_converter_from(k, iso, true)
    }

    /// [`Self::rebuild_polar_converter`]; `make_nurb` says whether a missing NURB is
    /// made first, as upstream's `GetNaturalUVDomain` does
    /// (`GetOrCreateGwNurbPointer` calls the virtual `MakeNurb`, the
    /// `MakeNurbWithSweepParams` of `iso`'s class, which rebuilds the converter itself;
    /// its status is ignored). [`Self::make_nurb_with_sweep_params_using`] passes
    /// `false`: it has just stored its NURB, and upstream would recurse without bound
    /// if that NURB were missing.
    fn rebuild_polar_converter_from(
        &mut self,
        k: &Kernel,
        iso: SweepIsoFn<'_>,
        make_nurb: bool,
    ) -> Result<()> {
        // Try the beginning of the curve if possible (GetNaturalUVDomain makes a missing
        // NURB)
        if make_nurb && self.base.gw_nurb().is_none() {
            ignore_status(self.make_nurb_with_sweep_params_using(k, None, iso))?;
        }
        let nurb_domain = self.base.natural_uv_domain();
        let nurb_min_uv = nurb_domain.min();
        self.polar.set_polar_conversion_possible(false);

        let (param, sweep_param) = if self.swap_uv {
            (SurfParamType::U, nurb_min_uv.x)
        } else {
            (SurfParamType::V, nurb_min_uv.y)
        };
        let mut sweep_iso = iso(self, k, param, sweep_param)?;
        let mut iso_degenerate = sweep_iso.is_degenerate(k, EFF_ZERO, None)?;
        // Not upstream: where the generator starts near the axis, the end's sweep circle if the
        // start's is so narrow that its rounding would carry the far end past the
        // analytic check's tolerance ([`circle_direction_is_lost`]). Both ends of one nappe
        // measure the same angles, but a circle's angle carries the rounding of its points
        // over its radius: a cone's end 3.8e-6 from its apex, 100 mm from the origin, turned
        // the conversion 4e-9 and put the cone's NURB 7e-9 off its formula at the converted
        // parameters. Upstream takes the start circle unless it is degenerate.
        if !iso_degenerate && self.start_circle_is_too_narrow(k, &sweep_iso)? {
            let end_param = if self.swap_uv {
                nurb_domain.max().x
            } else {
                nurb_domain.max().y
            };
            let end_iso = iso(self, k, param, end_param)?;
            // The far circle's angles are read for the surface's, so it is taken only where
            // they are its sweep interval. Measured from the line's own point they are, in
            // whatever half planes through the axis its ends lie; but where the x-axis faces
            // the far end, its circle keeps the turn the iso curve counts in, and for a sweep
            // of negative angles that can be a whole turn above the sweep's.
            if !end_iso.is_degenerate(k, EFF_ZERO, None)? && self.measures_the_sweep(&end_iso) {
                sweep_iso = end_iso;
            }
        }

        if iso_degenerate {
            // Start point was on the axis. Evaluate at the same fraction as
            // CreateCanonical
            let nurb_mid_uv = nurb_domain.evaluate(0.45, 0.45);
            self.polar.set_polar_conversion_possible(false);
            let sweep_param = if self.swap_uv {
                nurb_mid_uv.x
            } else {
                nurb_mid_uv.y
            };
            sweep_iso = iso(self, k, param, sweep_param)?;
            iso_degenerate = sweep_iso.is_degenerate(k, EFF_ZERO, None)?;
        }

        // update PolarConverter
        if iso_degenerate {
            return Err(Failure::new(OP_REBUILD, SurfaceFailure::DegenerateIsoCurve)
                .with_status(crate::error::SM_ERR)
                .into_error());
        }
        let CurveKind::Ellipse(circle) = sweep_iso.kind_mut() else {
            return Err(SolidError::invalid_input(
                OP_REBUILD,
                "the sweep iso curve is not a circle",
            ));
        };
        // The circle is the whole sweep iso: where the angles the iso curve measured from
        // the NURB are the sweep interval's to rounding, they are the sweep interval
        // (#18461; upstream keeps the measured angles). When the NURB is a whole turn and
        // the sweep interval differs from 360 degrees only by coordinate rounding, keep
        // the closed whole turn on both the polar curve and `anal_uv_domain` so the seam
        // stays closed (solidcraft#29879) and the surface's STEP domain still agrees with
        // its polar curve (solidcraft#32292).
        let sweep = self.anal_uv_domain.u_interval();
        let measured = circle.step_interval();
        let scale = circle.position().origin().max_dimension() + circle.radius().abs();
        let whole_turn = measured.length() >= 360.0 - EFF_ZERO;
        if same_point_angles(circle, measured.min(), sweep.min(), scale)
            && same_point_angles(circle, measured.max(), sweep.max(), scale)
        {
            if whole_turn && (sweep.length() - 360.0).abs() > EFF_ZERO {
                let closed = if sweep.min() <= 0.0 {
                    Extent1d::from_min_max(sweep.min(), sweep.min() + 360.0)
                } else if sweep.max() <= 360.0 {
                    Extent1d::from_min_max(sweep.max() - 360.0, sweep.max())
                } else {
                    Extent1d::from_min_max(0.0, 360.0)
                };
                if closed.min() >= -360.0 - EFF_ZERO_DEG
                    && closed.max() <= 360.0 + EFF_ZERO_DEG
                    && same_point_angles(circle, measured.min(), closed.min(), scale)
                    && same_point_angles(circle, measured.max(), closed.max(), scale)
                {
                    circle.set_step_interval(closed);
                    let d = self.anal_uv_domain;
                    self.anal_uv_domain =
                        Extent2d::from_bounds(closed.min(), d.min().y, closed.max(), d.max().y);
                } else {
                    circle.set_step_interval(sweep);
                }
            } else {
                circle.set_step_interval(sweep);
            }
        }
        // (at the scale used above, so that an end just taken from the sweep is kept: #32353)
        let r = set_up_polar_conversion_to_scale(&mut self.polar, circle, k, scale);
        self.polar_curve = Some(sweep_iso);
        r
    }

    // ---- access ---------------------------------------------------------------------

    /// The `SmBSplineSurface` base object.
    #[must_use]
    pub const fn base(&self) -> &BSplineSurface {
        &self.base
    }

    pub(crate) fn gen(&self) -> Result<&Curve> {
        self.gen_curve
            .as_ref()
            .ok_or_else(|| SolidError::surface(OP_GEN, SurfaceFailure::SurfaceWithoutGenerator))
    }

    /// The generating curve (`GetGenCurve`).
    #[must_use]
    pub const fn gen_curve(&self) -> Option<&Curve> {
        self.gen_curve.as_ref()
    }

    /// Whether the NURB's v is the sweep direction (`GetSwapUV`).
    #[must_use]
    pub const fn swap_uv(&self) -> bool {
        self.swap_uv
    }

    /// Flips [`Self::swap_uv`] (`ToggleSwapUVBit`).
    pub fn toggle_swap_uv_bit(&mut self) {
        self.swap_uv = !self.swap_uv;
    }

    /// The STEP domain: angles in degrees by generator parameters (`GetSTEPUVDomain`).
    #[must_use]
    pub const fn step_uv_domain(&self) -> Extent2d {
        self.anal_uv_domain
    }

    /// The start angle in degrees (`GetStartAngleDeg`).
    #[must_use]
    pub const fn start_angle_deg(&self) -> f64 {
        self.anal_uv_domain.min().x
    }

    /// The end angle in degrees (`GetEndAngleDeg`).
    #[must_use]
    pub const fn end_angle_deg(&self) -> f64 {
        self.anal_uv_domain.max().x
    }

    /// The axis placement (`GetPosition`).
    #[must_use]
    pub const fn position(&self) -> &Axis2Placement {
        &self.position
    }

    /// Whether out-of-bounds evaluation is enabled (`IsOutOfBoundsEnabled`).
    #[must_use]
    pub fn is_out_of_bounds_enabled(&self) -> bool {
        self.base.is_out_of_bounds_enabled()
    }

    /// Enables or disables out-of-bounds evaluation of the surface and of its
    /// generator (`SetOutOfBoundsEnabled`, which sets the generator's
    /// `SmBSplineCurve` flag too; the empty I/O surface has no generator to set).
    pub fn set_out_of_bounds_enabled(&mut self, enabled: bool) {
        *self.base.out_of_bounds_enabled_mut() = enabled;
        if let Some(gen) = self.gen_curve.as_mut() {
            if let Some(b) = gen_base_mut(gen) {
                b.set_out_of_bounds_enabled(enabled);
            }
        }
    }

    /// `m_bMakeNurbGenCurve`: whether an equivalent NURB is made for an unbounded
    /// analytic generator.
    #[must_use]
    pub const fn make_nurb_gen_curve(&self) -> bool {
        self.make_nurb_gen_curve
    }

    /// The sweep circle the polar converter was set up with (`m_cpCurve`).
    #[must_use]
    pub const fn polar_curve(&self) -> Option<&Ellipse> {
        match self.polar_curve.as_ref() {
            Some(curve) => match curve.kind() {
                CurveKind::Ellipse(ellipse) => Some(ellipse),
                _ => None,
            },
            None => None,
        }
    }

    /// Whether the generator is planar and on the X/Z plane (`m_bPlanarGenerator`).
    #[must_use]
    pub const fn planar_generator(&self) -> bool {
        self.planar_generator
    }

    /// The polar conversion table of the sweep direction (`m_vPolarConverter`).
    #[must_use]
    pub const fn polar_converter(&self) -> &PolarConversion {
        &self.polar
    }

    /// Whether the sweep direction converts exactly (`HavePolarConversion`).
    #[must_use]
    pub const fn have_polar_conversion(&self) -> bool {
        self.polar.is_polar_conversion_possible()
    }

    /// `SetContext`: contexts are not modelled (no effect).
    pub const fn set_context(&self) {}

    /// `SmSurfOfRevolution_TYPE` (`GetType`).
    #[must_use]
    pub const fn type_code(&self) -> i64 {
        Self::TYPE
    }

    /// `"SmSurfOfRevolution"` (`GetTypeString`).
    #[must_use]
    pub const fn type_string(&self) -> &'static str {
        "SmSurfOfRevolution"
    }

    /// `"SmSurfOfRevolution"` (`GetClassString`).
    #[must_use]
    pub const fn class_string(&self) -> &'static str {
        "SmSurfOfRevolution"
    }

    /// `SmSurfOfRevolution_TYPE` or a type the B-spline surface is (`IsKindOf`).
    ///
    /// # Errors
    ///
    /// Those of [`BSplineSurface::is_kind_of`].
    pub fn is_kind_of(&self, t: i64) -> Result<bool> {
        if t == Self::TYPE {
            return Ok(true);
        }
        self.base.is_kind_of(t)
    }

    /// Whether the generator is bounded (`IsBounded`).
    ///
    /// # Errors
    ///
    /// `SM_ERR_NULL_POINTER` without generator.
    pub fn is_bounded(&self) -> Result<bool> {
        Ok(self.gen()?.is_bounded())
    }

    /// `[0, 360]` by the generator's maximum analytic domain (`GetMaxAnalyticDomain`).
    ///
    /// # Errors
    ///
    /// `SM_ERR_NULL_POINTER` without generator; those of the generator's domain.
    pub fn max_analytic_domain(&self, k: &Kernel) -> Result<Extent2d> {
        let v_dom = gen_max_analytic_domain(k, self.gen()?)?;

        // u-domain is 0 to 360.
        Ok(Extent2d::from_bounds(0.0, v_dom.min(), 360.0, v_dom.max()))
    }

    /// The NURB interval of the generator direction and its NURB parameter: v, or u
    /// with [`Self::swap_uv`] (`GetGenDirParamExtent`).
    #[must_use]
    pub fn gen_dir_param_extent(&self) -> (Extent1d, SurfParamType) {
        // get m_pNurb UVDomain
        let nurb_uv_domain = self.base.natural_uv_domain();
        if self.swap_uv {
            (nurb_uv_domain.u_interval(), SurfParamType::U)
        } else {
            (nurb_uv_domain.v_interval(), SurfParamType::V)
        }
    }

    // ---- equality -------------------------------------------------------------------

    /// `operator==`: equal B-spline surfaces, generators, planarity flags, placements,
    /// STEP domains, swap flags and polar converters (tables, and the converters'
    /// circles).
    ///
    /// # Errors
    ///
    /// Those of the generator comparison.
    pub fn approx_eq(&self, k: &Kernel, other: &Self) -> Result<bool> {
        // low work
        if core::ptr::eq(self, other) {
            return Ok(true);
        }

        // first check the base
        if !self.base.approx_eq(&other.base) {
            return Ok(false);
        }

        // check equivalence of these objects
        let gen_eq = match (&self.gen_curve, &other.gen_curve) {
            (None, None) => true,
            (Some(a), Some(b)) => a.approx_eq(k, b)?,
            _ => false,
        };
        Ok(gen_eq
            && self.planar_generator == other.planar_generator
            && self.position.approx_eq(&other.position)
            && self.anal_uv_domain.are_same(&other.anal_uv_domain)
            && self.swap_uv == other.swap_uv
            && self.polar_eq(k, other))
    }

    /// `SmPolarConversion::operator==` of the converters, which own their circles.
    fn polar_eq(&self, k: &Kernel, other: &Self) -> bool {
        let _ = k;
        let (a, b) = (&self.polar, &other.polar);
        let has_curve = self.polar_curve.is_some();
        let curves_eq = !has_curve
            || match (self.polar_curve(), other.polar_curve()) {
                (None, None) => true,
                (Some(c), Some(d)) => c.approx_eq(d),
                _ => false,
            };
        a.approx_eq(b) && curves_eq
    }

    // ---- iso curves, directrices and generators -------------------------------------

    /// The iso-parametric curve at the NURB parameter `iso_parameter` in `surf_param`'s
    /// direction (`CreateIsoParametricCurve`): the B-spline extraction of the base
    /// surface ([`BSplineSurface::create_iso_parametric_curve`], trimmed to `domain`),
    /// replaced in the sweep direction by the circle (`SmCircle`) about the axis with
    /// that NURB, its angular domain measured from the curve's end points (moved up a
    /// period when reversed, equal with a non-zero span, or centred below the STEP
    /// domain). A degenerate sweep curve is returned as the B-spline.
    ///
    /// # Errors
    ///
    /// Those of the extraction, the end-point evaluations and the circle.
    pub fn create_iso_parametric_curve(
        &self,
        k: &Kernel,
        surf_param: SurfParamType,
        iso_parameter: f64,
        domain: Option<&Extent2d>,
    ) -> Result<RevolutionIsoCurve> {
        // get the BSplineCurve
        let iso = self.base.create_iso_parametric_curve(
            k,
            surf_param,
            iso_parameter,
            IsoCurveOptions {
                domain: domain.copied(),
                uv_iso_curve: false,
            },
        )?;

        // If eSurfParam corresponds to the direction of revolution, make a circle.
        let step_param = if self.swap_uv {
            if surf_param == SurfParamType::U {
                SurfParamType::V
            } else {
                SurfParamType::U
            }
        } else {
            surf_param
        };

        // done when building a gencurve directed isoParameter or a degerenate circle
        if step_param == SurfParamType::U || iso.curve.is_degenerate(k, EFF_ZERO, None)? {
            return Ok(RevolutionIsoCurve {
                curve: Curve::from(iso.curve),
                max_gap_3d: iso.max_gap_3d,
                uv_iso_curve: iso.uv_iso_curve,
            });
        }

        // Surface locals and vectors to IsoCurve NurbEndPoints
        let nurb_domain = self.base.natural_uv_domain();
        let center = self.position.origin();
        let revolution_z_axis = self.position.z_axis();

        // Nurb Surface size - trimmed to optional domain
        let (min_uv, max_uv) = if surf_param == SurfParamType::U {
            (
                Point2::new(
                    iso_parameter,
                    domain.map_or_else(|| nurb_domain.min().y, |d| d.min().y),
                ),
                Point2::new(
                    iso_parameter,
                    domain.map_or_else(|| nurb_domain.max().y, |d| d.max().y),
                ),
            )
        } else {
            (
                Point2::new(
                    domain.map_or_else(|| nurb_domain.min().x, |d| d.min().x),
                    iso_parameter,
                ),
                Point2::new(
                    domain.map_or_else(|| nurb_domain.max().x, |d| d.max().x),
                    iso_parameter,
                ),
            )
        };

        let nurb_span_size = (max_uv - min_uv).length();
        let min_point = self.base.evaluate_point(min_uv)?;
        let max_point = self.base.evaluate_point(max_uv)?;
        let vec_min = min_point - center;
        let vec_max = max_point - center;

        // let Ivl = angles (deg) to min/max points measured in circle coordinate system
        // (statuses ignored upstream; a failed angle is 0)
        let angle_min_rad =
            ignored(revolution_z_axis.ccw_angle_between(self.position.x_axis(), vec_min))?
                .unwrap_or(0.0);
        let angle_max_rad =
            ignored(revolution_z_axis.ccw_angle_between(self.position.x_axis(), vec_max))?
                .unwrap_or(0.0);
        let mut angle_min_deg = angle_min_rad * 180.0 / PI;
        let mut angle_max_deg = angle_max_rad * 180.0 / PI;
        if angle_max_deg < angle_min_deg
            || (is_zero(angle_max_deg - angle_min_deg) && !is_zero(nurb_span_size))
        {
            angle_max_deg += 360.0;
        }

        // If they are centered below our AnalyticDomain, move them up. [B171]
        if (angle_min_deg + angle_max_deg) / 2.0 < self.anal_uv_domain.min().x {
            angle_min_deg += 360.0;
            angle_max_deg += 360.0;
        }

        // (SetMinMax's status is ignored: a reversed pair leaves the "inside out" init)
        let mut anal_domain = Extent1d::new();
        let _ = anal_domain.set_min_max(angle_min_deg, angle_max_deg);

        // use distance between circle and refFrame centers to get radius and circle center
        let disp = revolution_z_axis.dot(vec_min);
        let circle_center = center + disp * revolution_z_axis;
        let mut radius = sqrt((vec_min.length_squared() - disp * disp).abs());
        // Not upstream (#32353): that difference rounds in units of `disp^2`, so a circle far
        // smaller than its distance along the axis from the frame's origin comes out too wide or
        // with no radius at all (7e-5 at 4000 along the axis reads 7.475e-5, 2e-5 reads 0). Where
        // it is off by more than a point's rounding, the radius is the length of the part of
        // `vec_min` square to the axis
        let square = (vec_min - disp * revolution_z_axis).length();
        if (radius - square).abs() > EFF_ZERO * (1.0 + vec_min.length()) {
            radius = square;
        }

        // create the circle using the isoCurve parameterization
        let circle = Ellipse::new_circle(
            k,
            circle_center,
            self.position.x_axis(),
            self.position.y_axis(),
            anal_domain,
            radius,
            &EllipseOptions {
                dim: 3,
                nurb: Some(&iso.curve),
                inside_out: false,
            },
        )?;
        Ok(RevolutionIsoCurve {
            curve: Curve::from(circle),
            max_gap_3d: iso.max_gap_3d,
            uv_iso_curve: iso.uv_iso_curve,
        })
    }

    /// The directrix (sweep circle) through the generator point at the generator NURB
    /// parameter `gen_param` (`CreateDirectrixAtGeneratorParam`): the sweep iso curve
    /// at that parameter, plus the radius and axis point of that generator point.
    ///
    /// # Errors
    ///
    /// `SM_ERR` for a parameter outside the generator's natural interval; those of the
    /// generator evaluation and [`Self::create_iso_parametric_curve`].
    pub fn create_directrix_at_generator_param(
        &self,
        k: &Kernel,
        gen_param: f64,
    ) -> Result<DirectrixAtGeneratorParam> {
        let gen = self.gen()?;

        // Get GeneratorPoint for given Param
        let generator_domain = gen.natural_interval();
        if !generator_domain.contains_value(gen_param, 0.0) {
            return Err(SolidError::surface(
                OP_DIRECTRIX,
                SurfaceFailure::ParameterOutsideGenerator,
            ));
        }
        let generator_point = gen.evaluate_point(k, gen_param)?;

        // SurfOfRevolution locals
        let origin = self.position.origin();
        let z_axis = self.position.z_axis();

        // Find the centerpoint of the circle to be created
        let arc_center_parameter = line_closest_point(origin, z_axis, generator_point);
        let axis_point = origin + arc_center_parameter * z_axis;

        // set radius
        let radius = (generator_point - axis_point).length();

        // pass call along
        let param = if self.swap_uv {
            SurfParamType::U
        } else {
            SurfParamType::V
        };
        let directrix = self
            .create_iso_parametric_curve(k, param, gen_param, None)?
            .curve;
        Ok(DirectrixAtGeneratorParam {
            directrix,
            radius,
            axis_point,
        })
    }

    /// A copy of the generator rotated by `angle_deg` degrees about the axis
    /// (`CreateGeneratorFromAngle`; no rotation within `SM_EFF_ZERO` of 0).
    ///
    /// # Errors
    ///
    /// `SM_ERR_NULL_POINTER` without generator; those of the copy and the transform.
    pub fn create_generator_from_angle(&self, k: &Kernel, angle_deg: f64) -> Result<Curve> {
        generator_rotated_by(k, self.gen()?, &self.position, angle_deg)
    }

    // ---- parameter conversion and STEP evaluation -----------------------------------

    /// The STEP parameters (degrees, generator parameter) of the NURB parameters
    /// `nurbs_uv` (`ConvertUVFromNURBSToSTEP`): the sweep angle from the polar
    /// converter and the generator parameter from the generator's conversion.
    ///
    /// # Errors
    ///
    /// `SM_ERR` when the clamped point does not map to the STEP domain; those of the
    /// conversions; [`SolidError::Unported`] from the local solve on the
    /// `SmSTEPSurface` of this surface (without exact polar conversion).
    pub fn convert_uv_from_nurbs_to_step(&self, k: &Kernel, nurbs_uv: Point2) -> Result<Point2> {
        let mut written = Point2::new(0.0, 0.0);
        self.convert_uv_from_nurbs_to_step_into(k, nurbs_uv, &mut written)
    }

    /// [`Self::convert_uv_from_nurbs_to_step`] for a caller that ignores its status:
    /// the STEP parameters, or after a failure the value upstream had written to
    /// `rSTEPUV` by then (it starts as the swapped input).
    ///
    /// # Errors
    ///
    /// [`SolidError::Unported`] only.
    pub(crate) fn convert_uv_from_nurbs_to_step_or_written(
        &self,
        k: &Kernel,
        nurbs_uv: Point2,
    ) -> Result<Point2> {
        let mut written = Point2::new(0.0, 0.0);
        match self.convert_uv_from_nurbs_to_step_into(k, nurbs_uv, &mut written) {
            Ok(p) => Ok(p),
            Err(e) if e.is_unported_or_cancelled() => Err(e),
            Err(_) => Ok(written),
        }
    }

    /// The body of [`Self::convert_uv_from_nurbs_to_step`]; `written` follows
    /// upstream's writes to the out-parameter `rSTEPUV`.
    fn convert_uv_from_nurbs_to_step_into(
        &self,
        k: &Kernel,
        nurbs_uv: Point2,
        written: &mut Point2,
    ) -> Result<Point2> {
        // init output to something in case of failure
        *written = if self.swap_uv {
            Point2::new(nurbs_uv.y, nurbs_uv.x)
        } else {
            nurbs_uv
        };

        // get approximate NURB to Step MAP using a linear approximation
        let nat_domain = self.base.natural_uv_domain();

        // Clamp NURBSUV value, then convert to get the guess.
        let clamped_nurbs_uv = nat_domain.clamp_point(nurbs_uv);
        let mut step_uv =
            nat_domain.point_map_to_domain(clamped_nurbs_uv, &self.anal_uv_domain, self.swap_uv)?;
        *written = step_uv;

        // swap the NURB point coordinates when needed
        let swapped = if self.swap_uv {
            Point2::new(nurbs_uv.y, nurbs_uv.x)
        } else {
            nurbs_uv
        };

        // when polar conversion is possible
        let mut exact_conversion = false;
        if self.have_polar_conversion() {
            let circle = self
                .polar_curve()
                .ok_or_else(|| SolidError::surface(OP_GEN, SurfaceFailure::NoPolarConverter))?;
            let (x, exact) = self
                .polar
                .convert_to_polar_parameter(k, circle, swapped.x)?;
            step_uv.x = x;
            written.x = x;
            exact_conversion = exact;
            step_uv.y = self.gen()?.convert_t_from_nurbs_to_step(k, swapped.y)?;
            written.y = step_uv.y;
        }

        // when conversion was not exact - use solution as input to a local solve
        if !exact_conversion {
            // Use numerical techniques to convert to polar coordinates: a local point
            // solve on an SmSTEPSurface of this surface.
            let anal_guess = step_uv;
            let step_surface = crate::surface::surface::Surface::from(
                crate::surface::surface::p1::StepSurface::new(
                    crate::surface::surface::Surface::from(self.clone_exact()),
                    false,
                )?,
            );
            let point_3d = self.base.evaluate_point(nurbs_uv)?;
            let domain = step_surface.natural_uv_domain_with_nurb(k)?;
            // Always set output (the status is ignored): LocalPointSolve leaves a default
            // solution when it fails.
            let (u, v) = match ignored(step_surface.local_point_solve::<()>(
                k,
                &domain,
                crate::geom::global_solver::SolverOperation::Intersect,
                point_3d,
                anal_guess,
            ))? {
                Some(r) => (r.solution.start.param(0)?, r.solution.start.param(1)?),
                None => (0.0, 0.0),
            };
            step_uv = Point2::new(u, v);
            *written = step_uv;
        }
        Ok(step_uv)
    }

    /// The point and triangular derivatives at the STEP parameters `uv` (angle in
    /// degrees, generator parameter) (`EvaluateSTEP`): `uv` is clamped to the STEP
    /// domain unless out-of-bounds evaluation is enabled; the derivatives are per
    /// degree in u. The result is laid out `[D, Dv, .., Du, Duv, .., Duu, ..]`
    /// (`(hu + 1) * (hv + 1)` entries, index `i * (hv + 1) + j`).
    ///
    /// # Errors
    ///
    /// `SM_ERR` for orders above 3; those of the generator evaluation. Unequal
    /// orders retain release C++ behavior (including default `UNDEF` generator
    /// derivatives beyond the smaller requested order).
    pub fn evaluate_step(&self, k: &Kernel, uv: Point2, hu: usize, hv: usize) -> Result<Vec<Vec3>> {
        let _ = k;
        self.evaluate_step_at(k, uv, hu, hv)
    }

    /// [`Self::evaluate_step`] without the (unused) kernel, for the [`Surface`]
    /// dispatch (`SmSurface::EvaluateSTEP`, which has no kernel).
    pub(crate) fn evaluate_step_at(
        &self,
        k: &Kernel,
        uv: Point2,
        hu: usize,
        hv: usize,
    ) -> Result<Vec<Vec3>> {
        // (an order above the limit is refused before the array is read)
        let n = if hu <= 5 && hv <= 5 {
            (hu + 1) * (hv + 1)
        } else {
            0
        };
        let mut d = vec![Vec3::ZERO; n];
        self.evaluate_step_at_into(k, uv, hu, hv, &mut d)?;
        Ok(d)
    }

    /// [`Self::evaluate_step_at`] into the caller's array `d` (`(hu + 1) * (hv + 1)` entries):
    /// the entries upstream does not write keep the caller's values, as upstream's
    /// `aDerivatives` does (a fresh `SmVector3d` array holds `SM_UNDEF_DOUBLE`).
    ///
    /// # Errors
    ///
    /// As [`Self::evaluate_step_at`]; `InvalidInput` when `d` is too short.
    pub(crate) fn evaluate_step_at_into(
        &self,
        k: &Kernel,
        uv: Point2,
        hu: usize,
        hv: usize,
        d: &mut [Vec3],
    ) -> Result<()> {
        // check input
        if hu > 3 || hv > 3 {
            return Err(SolidError::surface(
                OP_EVAL_STEP,
                SurfaceFailure::DerivativeOrderTooHigh { max: 3 },
            ));
        }

        // locals
        let mut uv = uv;
        let r_o = self.position.origin();
        let r_x = self.position.x_axis();
        let r_y = self.position.y_axis();
        let s_z = self.position.z_axis();
        let min_highest = hu.min(hv);

        // per SMLib practice, clamp out of bounds UV points
        if !self.base.is_out_of_bounds_enabled() && !self.anal_uv_domain.contains_point(uv, 0.0) {
            uv = self.anal_uv_domain.clamp_point(uv);
        }

        // the generator with the surface's out-of-bounds flag
        let gen_own = self.gen()?;
        let tmp = gen_with_out_of_bounds(gen_own, self.base.is_out_of_bounds_enabled());
        let gen = tmp.as_ref().unwrap_or(gen_own);

        // evaluate expensive trigonometric functions
        let cos_u = det::cos(uv.x * PI / 180.0);
        let sin_u = det::sin(uv.x * PI / 180.0);

        let pv_eval = gen_evaluate_step(k, gen, uv.y, min_highest)?;
        let pv = |i: usize| pv_eval.get(i).copied().unwrap_or(Vec3::UNDEF);

        let p = pv(0) - r_o;
        let px = p.dot(r_x);
        let py = p.dot(r_y);
        let pz = p.dot(s_z);

        let n = (hu + 1) * (hv + 1);
        let d = d
            .get_mut(..n)
            .ok_or_else(|| SolidError::invalid_input(OP_EVAL_STEP, "derivative array too short"))?;
        let mut set = |i: usize, v: Vec3| {
            if let Some(slot) = d.get_mut(i) {
                *slot = v;
            }
        };

        // evaluate position
        set(
            0,
            r_o + (cos_u * px + -sin_u * py) * r_x + (sin_u * px + cos_u * py) * r_y + pz * s_z,
        );

        // 1st U and V derivatives
        if hu >= 1 {
            set(
                hv + 1,
                (-sin_u * px + -cos_u * py) * r_x + (cos_u * px + -sin_u * py) * r_y,
            );
        }
        if hv >= 1 {
            let (a, b) = (pv(1).dot(r_x), pv(1).dot(r_y));
            set(
                1,
                (cos_u * a + -sin_u * b) * r_x
                    + (sin_u * a + cos_u * b) * r_y
                    + pv(1).dot(s_z) * s_z,
            );
        }
        // cross derivative dUV
        if hu >= 1 && hv >= 1 && min_highest >= 2 {
            let (a, b) = (pv(1).dot(r_x), pv(1).dot(r_y));
            set(
                hv + 2,
                (-sin_u * a + -cos_u * b) * r_x + (cos_u * a + -sin_u * b) * r_y,
            );
        }

        //  cross derivative dUVV
        if hu >= 1 && hv >= 2 && min_highest >= 3 {
            let (a, b) = (pv(2).dot(r_x), pv(2).dot(r_y));
            set(
                hv + 3,
                (-sin_u * a + -cos_u * b) * r_x + (cos_u * a + -sin_u * b) * r_y,
            );
        }

        // 2nd U and V derivatives
        if hu >= 2 {
            set(
                2 * hv + 2,
                (-cos_u * px + sin_u * py) * r_x + (-sin_u * px + -cos_u * py) * r_y,
            );
        }
        if hv >= 2 {
            let (a, b) = (pv(2).dot(r_x), pv(2).dot(r_y));
            set(
                2,
                (cos_u * a + -sin_u * b) * r_x
                    + (sin_u * a + cos_u * b) * r_y
                    + pv(2).dot(s_z) * s_z,
            );
        }

        // cross derivative dUUV
        if hu >= 2 && hv >= 1 && min_highest >= 3 {
            let (a, b) = (pv(1).dot(r_x), pv(1).dot(r_y));
            set(
                2 * hv + 3,
                (-cos_u * a + sin_u * b) * r_x + (-sin_u * a + -cos_u * b) * r_y,
            );
        }
        // 3rd U and V derivatives
        if hu >= 3 {
            set(
                3 * hv + 3,
                (sin_u * px + cos_u * py) * r_x + (-cos_u * px + sin_u * py) * r_y,
            );
        }
        if hv >= 3 {
            let (a, b) = (pv(3).dot(r_x), pv(3).dot(r_y));
            set(
                3,
                (cos_u * a + -sin_u * b) * r_x
                    + (sin_u * a + cos_u * b) * r_y
                    + pv(3).dot(s_z) * s_z,
            );
        }

        // The formulas above are per radian; STEP U is in degrees.
        scale_step_angular_derivatives(d, hu, hv, true, false)?;
        Ok(())
    }

    /// The point at the STEP parameters `uv` (`EvaluateSTEPPoint`: [`Self::evaluate_step`]
    /// without derivatives).
    ///
    /// # Errors
    ///
    /// Those of [`Self::evaluate_step`].
    pub fn evaluate_step_point(&self, k: &Kernel, uv: Point2) -> Result<Point3> {
        first(&self.evaluate_step(k, uv, 0, 0)?)
    }

    /// [`Self::evaluate_step_point`] without the (unused) kernel, for the [`Surface`]
    /// dispatch.
    pub(crate) fn evaluate_step_point_at(&self, k: &Kernel, uv: Point2) -> Result<Point3> {
        first(&self.evaluate_step_at(k, uv, 0, 0)?)
    }

    // ---- intersections and points -----------------------------------------------------

    /// The special cases of the intersection with `plane` (`IntersectWithPlane`):
    /// whether the general intersector is needed, and the curves found (no UV curves,
    /// deviations `0`, degenerate curves typed [`TsectCurveType::Touching`]). A
    /// non-planar generator, a plane cutting the axis at an angle or one parallel to the
    /// axis but not through it, and a tangent plane at a flat generator point need the
    /// general intersector. A plane containing the axis gets the generator rotated into
    /// it on either side (inside the sweep); a plane normal to the axis gets the sweep
    /// iso circles at its intersections with the generator (tangent ones typed
    /// [`TsectCurveType::Tangent`]); both are trimmed to `other_uv_domain`
    /// ([`Plane::trim_curve_to_plane_domain`]). The plane is taken as without owner (its
    /// box is expanded by `SM_ZONE_TOL_3D`, see `surface::plane::p2`).
    ///
    /// # Errors
    ///
    /// Those of the angle measures, the generator transform, property analysis and
    /// evaluation and of the iso curves (upstream `SER`); `SM_ERR_NULL_POINTER` without
    /// generator.
    pub fn intersect_with_plane(
        &self,
        k: &Kernel,
        plane: &Plane,
        other_uv_domain: &Extent2d,
        approx_tol_3d: Option<f64>,
    ) -> Result<(bool, SurfaceIntersection)> {
        self.intersect_with_plane_owned(
            k,
            plane,
            PlaneOwner::NoFace,
            other_uv_domain,
            approx_tol_3d,
        )
    }

    /// [`SurfOfRevolution::intersect_with_plane`] with the plane's owner: its box is
    /// expanded by the tolerance of the plane's face (`GetFace()->GetTolerance()`).
    ///
    /// # Errors
    ///
    /// Those of [`SurfOfRevolution::intersect_with_plane`]; [`SolidError::Unported`]
    /// (`SmFace::GetTolerance`) for a plane with a face whose tolerance is not cached.
    pub(crate) fn intersect_with_plane_owned(
        &self,
        k: &Kernel,
        plane: &Plane,
        plane_owner: PlaneOwner,
        other_uv_domain: &Extent2d,
        approx_tol_3d: Option<f64>,
    ) -> Result<(bool, SurfaceIntersection)> {
        self.intersect_with_plane_owned_using(
            k,
            plane,
            plane_owner,
            other_uv_domain,
            approx_tol_3d,
            &Self::own_sweep_iso,
        )
    }

    /// [`SurfOfRevolution::intersect_with_plane_owned`] with the sweep iso circles of
    /// a plane normal to the axis made by `iso` (upstream's virtual
    /// `CreateIsoParametricCurve`: a derived class such as `SmTorus`, which inherits
    /// `IntersectWithPlane`, passes its override).
    ///
    /// # Errors
    ///
    /// Those of [`SurfOfRevolution::intersect_with_plane_owned`] and of `iso`.
    #[allow(clippy::too_many_lines)] // one upstream function
    pub(crate) fn intersect_with_plane_owned_using(
        &self,
        k: &Kernel,
        plane: &Plane,
        plane_owner: PlaneOwner,
        other_uv_domain: &Extent2d,
        approx_tol_3d: Option<f64>,
        iso: SweepIsoFn<'_>,
    ) -> Result<(bool, SurfaceIntersection)> {
        let mut out = SurfaceIntersection::default();
        let more = self.intersect_with_plane_owned_using_into(
            k,
            plane,
            plane_owner,
            other_uv_domain,
            approx_tol_3d,
            iso,
            0.0,
            &mut out,
        )?;
        Ok((more, out))
    }

    /// [`Self::intersect_with_plane_owned_using`] into `out` (reset first). On an error
    /// `out` keeps what was appended before it, as upstream leaves its output arrays.
    ///
    /// Not upstream (#15049): `contact_tol` (`revolved_contact_tol`, nonzero where both
    /// surfaces are faces') trims a meridian to the plane's domain without breaking it
    /// where it stays inside on both sides (`Plane::trim_curve_to_plane_domain_joined`).
    #[allow(clippy::too_many_lines)] // one upstream function
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn intersect_with_plane_owned_using_into(
        &self,
        k: &Kernel,
        plane: &Plane,
        plane_owner: PlaneOwner,
        other_uv_domain: &Extent2d,
        approx_tol_3d: Option<f64>,
        iso: SweepIsoFn<'_>,
        contact_tol: f64,
        out: &mut SurfaceIntersection,
    ) -> Result<bool> {
        *out = SurfaceIntersection::default();

        // use general intersection for nonPlanar generators
        if !self.planar_generator {
            return Ok(true);
        }

        // plane and RevolutionSurface locals
        let plane_normal = plane.position().z_axis();
        let plane_origin = plane.position().origin();
        let axis = self.position.z_axis();
        let ang_tol_rad = EFF_ZERO_SQRT;
        let tol = approx_tol_3d.unwrap_or(EFF_ZERO_SQRT);

        // the generator's out-of-bounds flag is the surface's during the call
        // (SmTemporaryChangeValue)
        let mut gen = self.gen()?.clone();
        if let Some(b) = gen_base_mut(&mut gen) {
            b.set_out_of_bounds_enabled(self.base.is_out_of_bounds_enabled());
        }

        // get plane bounding box increased by tolerance (status ignored)
        let mut plane_pbox =
            ignored(plane.bounding_boxes(k, &plane.natural_uv_domain(), plane_owner))?
                .map(|(_, p)| p)
                .unwrap_or_default();
        plane_pbox.expand_absolute(tol);

        // The curve pieces of `crv` inside the plane domain when its pseudo box meets
        // the plane's (statuses ignored).
        let trim = |crv: &Curve, plane_pbox: &PseudoBox| -> Result<Vec<Curve>> {
            let req = CurveBoxRequest {
                pseudo: true,
                ..CurveBoxRequest::default()
            };
            let curve_pbox =
                ignored(crv.calculate_bounding_box(k, &crv.natural_interval(), req, true))?
                    .and_then(|b| b.pseudo)
                    .unwrap_or_default();
            if plane_pbox.are_disjoint(&curve_pbox, None) {
                return Ok(Vec::new());
            }
            // (not upstream, #15049) where both surfaces are faces', a meridian a hair
            // outside a side of the plane's domain that it is tangent to stays one curve
            let pieces = if contact_tol > 0.0 {
                plane.trim_curve_to_plane_domain_joined(k, other_uv_domain, crv, tol)
            } else {
                plane.trim_curve_to_plane_domain(k, other_uv_domain, crv, tol)
            };
            Ok(ignored(pieces)?.unwrap_or_default())
        };

        // when RevolutionAxis is perpendicular to the plane normal
        if axis.is_perpendicular_to(plane_normal, rad_to_deg(ang_tol_rad)) {
            // when the plane does not contain the axis
            let vec_between = self.position.origin() - plane_origin;
            let dist_plane_to_center = vec_between.dot(plane_normal);
            if dist_plane_to_center.abs() > tol {
                return Ok(true);
            }

            let start_ang_rad = self.start_angle_deg() * PI / 180.0;
            let end_ang_rad = self.end_angle_deg() * PI / 180.0;

            // the generator rotated into the plane on its positive, then negative side
            let mut target_vec = axis.cross(plane_normal);
            for side in 0..2 {
                if side == 1 {
                    target_vec *= -1.0;
                }
                let mut angle_rad = axis
                    .ccw_angle_between(self.position.x_axis(), target_vec)
                    .map_err(|e| {
                        Failure::new(OP_XPLANE, SurfaceFailure::AngleNotMeasured)
                            .caused_by(e)
                            .into_error()
                    })?;
                if angle_rad < 0.0 {
                    angle_rad += 2.0 * PI;
                }

                if angle_rad > start_ang_rad - ang_tol_rad && angle_rad < end_ang_rad + ang_tol_rad
                {
                    // the generator's SmBSplineCurve part, rotated about the axis
                    let rot_ang_rad = angle_rad; // was dAngleRad-dStartAngRad [B143]
                    let mut trans = Axis2Placement::IDENTITY;
                    trans.translate(-self.position.origin());
                    trans.rotate_about_axis(rot_ang_rad, axis);
                    trans.translate(self.position.origin());
                    // Not upstream (WR-721, #2405): a circle generator (a torus's) rotated
                    // as the circle it is, so the meridian keeps its kind
                    let crv = if let CurveKind::Ellipse(_) = gen.kind() {
                        let mut c = gen.clone();
                        c.transform(k, &trans, None)?;
                        c
                    } else {
                        let mut c = gen_base(&gen)?.copy();
                        c.transform(&trans, None)?;
                        Curve::from(c)
                    };

                    if side == 1 {
                        // (upstream expands the plane box a second time here)
                        plane_pbox.expand_absolute(tol);
                    }
                    for c in trim(&crv, &plane_pbox)? {
                        out.curves_3d.push(c);
                        out.curve_types.push(TsectCurveType::Crossing);
                    }
                }
            }
        }
        // when RevolutionAxis is parallel to the plane normal
        else if axis.is_parallel_to(plane_normal, rad_to_deg(ang_tol_rad)) {
            let surf_param = if self.swap_uv {
                SurfParamType::U
            } else {
                SurfParamType::V
            };

            // the generator's intersections with the plane
            let d = -plane_origin.dot(plane_normal);
            let gen_ivl = gen.natural_interval();
            let normals = [plane_normal];
            let sols = gen
                .global_property_analysis(
                    k,
                    &gen_ivl,
                    CurvePropertyType::PlaneIntersection,
                    ZONE_TOL_3D,
                    &PropertyAnalysisOptions {
                        property_value: Some(d),
                        opt_vectors: &normals,
                        want_comb: false,
                        handle: Some(GenHandle(gen_ivl)),
                    },
                )?
                .solutions;

            let is_closed = gen.is_closed(k, &gen_ivl, 0.0)?;

            for sol in sols.as_slice() {
                let iso_param = sol.start.param(0)?;
                let mut is_tangent = false;
                let pv = gen.evaluate(k, iso_param, 2, true, true)?;
                let d1 = pv.get(1).copied().unwrap_or(Vec3::UNDEF);
                let d2 = pv.get(2).copied().unwrap_or(Vec3::UNDEF);

                if sol.solution_type == SolutionType::RangeOfValues
                    || d1.is_perpendicular_to(plane_normal, rad_to_deg(ang_tol_rad))
                {
                    is_tangent = true;
                    // a flat tangency: the general surf/surf solver is needed (upstream
                    // empties only the 3D curves: the curve types found so far stay)
                    if d2.length() < EFF_ZERO_SQRT {
                        out.curves_3d.clear();
                        return Ok(true);
                    }
                }

                if is_closed && are_same(iso_param, gen_ivl.max()) {
                    continue;
                }

                let crv = iso(self, k, surf_param, iso_param)?;
                for c in trim(&crv, &plane_pbox)? {
                    out.curves_3d.push(c);
                    out.curve_types.push(if is_tangent {
                        TsectCurveType::Tangent
                    } else {
                        TsectCurveType::Crossing
                    });
                }
            }
        }
        // Plane cuts RevolutionSurface at an angle
        else {
            return Ok(true);
        }

        // (the curve types are appended with the curves, as upstream's)
        for (c, t) in out.curves_3d.iter().zip(out.curve_types.iter_mut()) {
            out.surface1_uv_curves.push(None);
            out.surface2_uv_curves.push(None);
            if c.is_degenerate(k, EFF_ZERO, None)? {
                *t = TsectCurveType::Touching;
            }
            out.deviations.push(0.0);
        }
        Ok(false)
    }

    /// Rotates `point` about the axis onto the start (X/Z) half plane and returns the
    /// rotation angle(s) in degrees mapped into the sweep interval
    /// (`TransformPointToStartPlane`: `smgu_TransformPointToStartPlane` with the
    /// placement and the STEP U interval).
    ///
    /// # Errors
    ///
    /// Those of `smgu_TransformPointToStartPlane`.
    pub fn transform_point_to_start_plane(
        &self,
        point: Point3,
        dist_tol_3d: f64,
        snap_to_seams: bool,
    ) -> Result<StartPlanePoint> {
        let sweep_ivl_deg = self.anal_uv_domain.u_interval();
        transform_point_to_start_plane(
            point,
            &self.position,
            &sweep_ivl_deg,
            dist_tol_3d,
            snap_to_seams,
        )
    }
}

/// The first entry of an evaluation.
pub(crate) fn first(v: &[Vec3]) -> Result<Vec3> {
    v.first()
        .copied()
        .ok_or(SolidError::invalid_input(OP_EVAL_STEP, "empty evaluation"))
}

/// A copy of `generator` rotated by `angle_deg` about the axis of `position` (the body of
/// [`SurfOfRevolution::create_generator_from_angle`], on borrowed fields).
fn generator_rotated_by(
    k: &Kernel,
    generator: &Curve,
    position: &Axis2Placement,
    angle_deg: f64,
) -> Result<Curve> {
    // copy the current GenCurve
    let mut new_curve = generator.copy(k)?;

    // when rotating the genCurve
    if angle_deg.abs() > EFF_ZERO {
        // define the rotation matrix
        let mut rf = Axis2Placement::IDENTITY;
        rf.rotate_about_axis_at_point(angle_deg * PI / 180.0, position.origin(), position.z_axis());

        // rotate the GenCurve Copy
        new_curve.transform(k, &rf, None)?;
    }
    Ok(new_curve)
}

// ---- sm_TestForIsoCircles --------------------------------------------------------------

/// Not upstream (#15039): how far `IsArc`'s end angle moves, in radians times the radius,
/// per unit each of its four points moves, summed over the points: `S` with `|δθ| <= S δ /
/// r` when every point is within `δ` of its exact place. `IsArc` (`is_arc_base`) fits the
/// circle through its samples at `0`, `0.45` and `0.9` of `curve`'s interval and reads the
/// end point's angle from the first sample, so with the samples at angles `α_1 = 0`, `α_2`,
/// `α_3` and the end at `T` on the circle of radius `r` (read off `frame`, the fit's):
/// a sample moved along its normal `n_i` moves the centre and radius by `M⁻¹`, `M` the rows
/// `(cos α_i, sin α_i, 1)` (the circumcircle `n_i · (δp_i - δc) = δr`); a move along a
/// tangent does not move the centre. The angle `θ = ∠(p_e - c) - ∠(p_1 - c)` moves by
/// `(t_e · δp_e - t_1 · δp_1 + (t_1 - t_e) · δc) / r`, so with `w = (t_1 - t_e)ᵀ M⁻¹` (its
/// first two rows) `S = 1 + sqrt(1 + w_1²) + |w_2| + |w_3|`. A move out of the circle's
/// plane moves `θ` only to second order. This is the first-order sensitivity; it is 6.02
/// for a half turn sampled uniformly, 5.98 for one of two rational quarter turns, and grows
/// without bound as two samples close in, so it is read from the fit, not assumed.
///
/// `None` where a sample cannot be evaluated or `M` is singular.
pub(crate) fn end_angle_conditioning(
    curve: &BSplineCurve,
    frame: &Axis2Placement,
    end_ang_deg: f64,
) -> Option<f64> {
    let interval = curve.natural_interval();
    let (c, x, y) = (frame.origin(), frame.x_axis(), frame.y_axis());
    let mut alpha = [0.0_f64; 3];
    for (a, at) in alpha.iter_mut().zip([0.0, 0.45, 0.9]) {
        let d = curve.evaluate_point(interval.evaluate(at)).ok()? - c;
        *a = det::atan2(y.dot(d), x.dot(d));
    }
    let [a1, a2, a3] = alpha;
    let end = end_ang_deg.to_radians();
    // M⁻¹ by its cofactors: M = [[cos a_i, sin a_i, 1]] (rows i)
    let rows = [
        [det::cos(a1), det::sin(a1), 1.0],
        [det::cos(a2), det::sin(a2), 1.0],
        [det::cos(a3), det::sin(a3), 1.0],
    ];
    let [[m00, m01, m02], [m10, m11, m12], [m20, m21, m22]] = rows;
    let det = m00 * (m11 * m22 - m12 * m21) - m01 * (m10 * m22 - m12 * m20)
        + m02 * (m10 * m21 - m11 * m20);
    if det.abs().partial_cmp(&0.0) != Some(core::cmp::Ordering::Greater) {
        return None;
    }
    // the first two rows of M⁻¹ (columns i are the samples)
    let inv0 = [
        (m11 * m22 - m12 * m21) / det,
        (m02 * m21 - m01 * m22) / det,
        (m01 * m12 - m02 * m11) / det,
    ];
    let inv1 = [
        (m12 * m20 - m10 * m22) / det,
        (m00 * m22 - m02 * m20) / det,
        (m02 * m10 - m00 * m12) / det,
    ];
    // t_1 - t_e, tangents at the first sample and the end
    let (g0, g1) = (-det::sin(a1) + det::sin(end), det::cos(a1) - det::cos(end));
    let mut w = [0.0; 3];
    for ((wi, a), b) in w.iter_mut().zip(inv0).zip(inv1) {
        *wi = g0 * a + g1 * b;
    }
    let [w1, w2, w3] = w;
    let s = 1.0 + (1.0 + w1 * w1).sqrt() + w2.abs() + w3.abs();
    s.is_finite().then_some(s)
}

#[cfg(test)]
thread_local! {
    /// Iso curves [`test_for_iso_circles`] made on this thread, for the tests' work counts.
    pub(crate) static ISO_CURVES_TESTED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// [`test_for_iso_circles`] in both directions, as a sphere's and a torus's fit from their
/// NURB ask for it: `None` when either direction's iso curves are not all circles, else the
/// u and the v results. Each direction tests an iso curve at every knot of its own and two
/// between, and stops at the first that is no circle; both must find circles, and the test
/// changes nothing, so the order does not change the answer. The direction with fewer knots
/// goes first: a tube swept along a helix (a 40-turn coil, #25640) has a circle at each of
/// its hundreds of knots along the helix and no circle the other way, and testing the
/// helix's knots first made about 190 circles for each of the sphere and the torus before
/// the other direction refused at its first curve.
///
/// One difference only in what is raised: where the first direction finds no circles, an
/// error the other one would have raised (an iso curve it cannot make) is no longer reached,
/// as it was not before when the order was the other way.
///
/// # Errors
///
/// Those of [`test_for_iso_circles`] and of the knots.
pub(crate) fn iso_circles_both_ways(
    k: &Kernel,
    surface: &BSplineSurface,
    tol_3d: f64,
    ang_tol_rad: f64,
) -> Result<Option<(IsoCircles, IsoCircles)>> {
    let (u_knots, _) = surface.knots(SurfParamType::U, None)?;
    let (v_knots, _) = surface.knots(SurfParamType::V, None)?;
    let v_first = v_knots.len() < u_knots.len();
    let order = if v_first {
        [SurfParamType::V, SurfParamType::U]
    } else {
        [SurfParamType::U, SurfParamType::V]
    };
    let mut found = [None, None];
    for (slot, dir) in found.iter_mut().zip(order) {
        let iso = test_for_iso_circles(k, surface, dir, tol_3d, ang_tol_rad)?;
        if !iso.found_circles {
            return Ok(None);
        }
        *slot = Some(iso);
    }
    let [Some(first), Some(second)] = found else {
        return Ok(None);
    };
    Ok(Some(if v_first {
        (second, first)
    } else {
        (first, second)
    }))
}

/// Tests whether the iso curves of `surface` in `surf_param`'s direction are circular
/// arcs sharing a frame (`sm_TestForIsoCircles`): at every knot and two points in each
/// knot span, the non-degenerate (within `tol_3d`) iso curves must be arcs; the first
/// gives the radius, angles and frame; later ones are compared with it (parallel and
/// common planes, centres on its axis, start and end angles within `ang_tol_rad`, the
/// line common to their planes). Returns early with `found_circles` false at the first
/// iso curve that is not an arc.
///
/// # Errors
///
/// `SM_ERR` when every iso curve is degenerate; those of the knots, the iso curves and
/// the arc test.
pub fn test_for_iso_circles(
    k: &Kernel,
    surface: &BSplineSurface,
    surf_param: SurfParamType,
    tol_3d: f64,
    ang_tol_rad: f64,
) -> Result<IsoCircles> {
    // init outputs
    let mut out = IsoCircles {
        found_circles: true,
        parallel_planes: true,
        same_plane: true,
        coaxial_centers: true,
        planar_gen_curve: true,
        common_axis: true,
        radius: None,
        angles: None,
        reference_frame: None,
        common_line_point: None,
        common_line_vec: None,
        end_conditioning: None,
    };

    // locals
    let num_check = 3usize;
    let mut first_curve = true;
    let mut second = false;
    let mut z_axis = Vec3::ZERO;
    let mut x_axis = Vec3::ZERO;
    let mut ref_origin = Point3::ZERO;
    let mut ref_rad = 0.0;
    let mut this_common_line_point = Vec3::UNDEF;
    let mut this_common_line_vec = Vec3::UNDEF;
    let mut start_ang_deg1 = 0.0;
    let mut end_ang_deg1 = 0.0;

    // get surface knots in test directon
    let (knots, _) = surface.knots(surf_param, None)?;

    // Build testValues: for every knot value + lNumCheck sample points in between
    let mut test_vals: Vec<f64> = Vec::new();
    let Some(&k0) = knots.first() else {
        return Err(SolidError::invalid_input(OP_ISO_CIRCLES, "no knots"));
    };
    test_vals.push(k0);
    for pair in knots.windows(2) {
        let (last_knot, curr_knot) = match pair {
            [a, b] => (*a, *b),
            _ => continue,
        };
        for ll in 0..num_check - 1 {
            let t = (ll as f64 + 1.0) / num_check as f64;
            test_vals.push(last_knot + t * (curr_knot - last_knot));
        }
        test_vals.push(curr_knot);
    }

    // for every test value
    let mut n_degen = 0usize;
    for &val in &test_vals {
        // make isoParameter Curve
        let iso = surface
            .create_iso_parametric_curve(k, surf_param, val, IsoCurveOptions::default())?
            .curve;
        #[cfg(test)]
        ISO_CURVES_TESTED.with(|n| n.set(n.get().saturating_add(1)));

        // skip degenerate curves
        if iso.is_degenerate(k, tol_3d, None)? {
            n_degen += 1;
            continue;
        }

        // when isoParameterCurve is not a circular Arc
        // (not upstream: the first curve's end angle's conditioning is read off it, #15039)
        let samples = first_curve.then(|| iso.clone());
        let Some((this_ref_frame, rad, start_ang_deg, end_ang_deg)) =
            Curve::from(iso).is_arc(k, 5, tol_3d)?
        else {
            out.found_circles = false;
            return Ok(out);
        };

        // The first time through get output reference frame, radius and angle extent
        if first_curve {
            out.end_conditioning =
                samples.and_then(|c| end_angle_conditioning(&c, &this_ref_frame, end_ang_deg));
            first_curve = false;
            second = true;
            out.radius = Some(rad);
            out.angles = Some(Extent1d::from_min_max(start_ang_deg, end_ang_deg));
            out.reference_frame = Some(this_ref_frame);
            z_axis = this_ref_frame.z_axis();
            x_axis = this_ref_frame.x_axis();
            ref_origin = this_ref_frame.origin();
            ref_rad = rad;
            start_ang_deg1 = start_ang_deg;
            end_ang_deg1 = end_ang_deg;
            continue;
        }

        // compare 1st reference frame to current one
        // when Z axes are not parallel - isoParameter curves are not on parallel planes
        if out.parallel_planes && z_axis.dot(this_ref_frame.z_axis()) < 1.0 - EFF_ZERO {
            out.parallel_planes = false;
            out.same_plane = false;
        }

        // (SamePlane is already false if ParallelPlanes is.)
        if out.same_plane {
            let mut diff = this_ref_frame.origin() - ref_origin;
            let len = diff.length();
            if len >= tol_3d {
                diff /= len;
                if diff.dot(z_axis).abs() > tol_3d {
                    out.same_plane = false;
                }
            }
        }

        // Check centers all on same axis
        if out.coaxial_centers {
            let (dist_from_axis, _) =
                line_point_distance(ref_origin, z_axis, this_ref_frame.origin());
            if dist_from_axis > tol_3d {
                out.coaxial_centers = false;
            }
        }

        // when arcs do not start and stop on same plane
        if out.planar_gen_curve {
            // (AngleBetween's status is ignored upstream: a failure gives 0)
            let ang_rad = ignored(x_axis.angle_between(this_ref_frame.x_axis()))?.unwrap_or(0.0);
            // angle test only
            if ang_rad.abs() > ang_tol_rad
                || (start_ang_deg1 - start_ang_deg).abs() > ang_tol_rad
                || (end_ang_deg1 - end_ang_deg).abs() > ang_tol_rad
            {
                out.planar_gen_curve = false;
            }

            // position test
            if (rad * ang_rad).abs() > tol_3d
                || (rad * ((start_ang_deg1 - start_ang_deg) * PI / 180.0)).abs() > tol_3d
                || (rad * ((end_ang_deg1 - end_ang_deg) * PI / 180.0)).abs() > tol_3d
            {
                out.planar_gen_curve = false;
            }
        }

        // find line of intersection between two isoCurve planes
        if out.common_axis {
            // not upstream (WR-743): planes whose normals are within the angle tolerance are
            // parallel, so the line upstream gets from them (off the axis by rounding / angle) is
            // rounding. Within tol_3d of each other over both whole circles (see `circles_in_one_plane`) they are one plane, beyond it two,
            // whatever `intersect_two_planes` judges on its own coordinate-scaled tolerance; a
            // line it still finds is kept. Other planes are intersected as usual.
            let tilt = z_axis.cross(this_ref_frame.z_axis()).length();
            let near_parallel = tilt < ang_tol_rad;
            let planes = if near_parallel
                && circles_in_one_plane(
                    (ref_origin, z_axis, ref_rad),
                    (this_ref_frame.origin(), this_ref_frame.z_axis(), rad),
                    tilt,
                    tol_3d,
                ) {
                Ok(PlanesIntersection::Parallel { coincident: true })
            } else {
                intersect_two_planes(
                    ref_origin,
                    z_axis,
                    this_ref_frame.origin(),
                    this_ref_frame.z_axis(),
                )
                .map(|p| match p {
                    PlanesIntersection::Parallel { .. } if near_parallel => {
                        PlanesIntersection::Parallel { coincident: false }
                    }
                    p => p,
                })
            };
            let (success, coincident) = match planes {
                Ok(PlanesIntersection::Line { point, direction }) => {
                    this_common_line_point = point;
                    this_common_line_vec = direction;
                    (true, false)
                }
                Ok(PlanesIntersection::Parallel { coincident }) => (false, coincident),
                Err(e) if e.is_unported_or_cancelled() => return Err(e),
                Err(_) => (false, false),
            };

            // when this is the 2nd isoParamCurve
            if second {
                if success {
                    // when planes intersected uniquely - save common line
                    second = false;
                    out.common_line_point = Some(this_common_line_point);
                    out.common_line_vec = Some(this_common_line_vec);
                } else if !coincident {
                    // when planes were parallel but not coincident
                    out.common_axis = false;
                }
            } else {
                // not upstream (WR-743): a plane with no line (parallel, not coincident) has no common
                // line with the others; `this_common_line_*` are then the last `Line` answer's, stale
                if !success && !coincident {
                    out.common_axis = false;
                    continue;
                }
                // compare subsequent common lines against 1st common line
                let line_point = out.common_line_point.unwrap_or(Vec3::UNDEF);
                let line_vec = out.common_line_vec.unwrap_or(Vec3::UNDEF);
                let (dist1, _) = line_point_distance(line_point, line_vec, this_common_line_point);
                let (dist2, _) =
                    line_point_distance(this_common_line_point, this_common_line_vec, line_point);
                if dist1 > tol_3d || dist2 > tol_3d {
                    out.common_axis = false;
                }
            }
        }
    }

    // all done
    if n_degen == test_vals.len() {
        return Err(SolidError::surface(
            OP_ISO_CIRCLES,
            SurfaceFailure::NurbNotAnalytic {
                check: AnalyticCheck::IsoCurvesDegenerate,
            },
        ));
    }
    Ok(out)
}

/// Not upstream: the content digest ([`crate::geom::content`]). The generator and polar
/// curves are written through their own digests, so a surface of revolution about a curve
/// with none has none.
impl crate::geom::content::Content for SurfOfRevolution {
    fn content(&self, d: &mut crate::geom::content::Digest) -> Option<()> {
        let Self {
            base,
            gen_curve,
            make_nurb_gen_curve,
            planar_generator,
            position,
            anal_uv_domain,
            swap_uv,
            polar,
            polar_curve,
        } = self;
        d.tag(0x5E7);
        base.content(d)?;
        gen_curve.content(d)?;
        d.bool(*make_nurb_gen_curve);
        d.bool(*planar_generator);
        position.content(d)?;
        anal_uv_domain.content(d)?;
        d.bool(*swap_uv);
        polar.content(d)?;
        polar_curve.content(d)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::curve::line::{BoundedLineOptions, Line};
    use crate::geom::assert_array::ObjectKey;
    use crate::math::INFINITE_PARAMETER;
    use crate::nurbs::b_spline_curve::p1::NurbCircleParam;
    use crate::nurbs::crv_basic::Curve as NurbCurve;
    use crate::nurbs::math::{CPoint, NOW};
    use crate::surface::surface::Surface;

    fn k() -> Kernel {
        Kernel::default()
    }

    /// The cubic generator of `TestSmGeneral.cpp` (`CreateCanonical` about Z).
    fn bezier() -> Curve {
        let pts = [
            [2.0, 0.0, 0.0],
            [2.5, 0.4, 0.5],
            [3.2, -0.2, 1.7],
            [2.7, 0.3, 3.0],
        ];
        let pw = pts
            .iter()
            .map(|&[x, y, z]| CPoint::new(x, y, z, NOW))
            .collect();
        let cur = NurbCurve::new(pw, 3, vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0]).unwrap();
        Curve::from(BSplineCurve::from_nurb(cur, 3, false))
    }

    fn cone() -> SurfOfRevolution {
        let mut l = Line::from_points(Vec3::new(2.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 3.0), 3);
        l.make_nurb().unwrap();
        SurfOfRevolution::create_canonical(
            &k(),
            Curve::from(l),
            Vec3::ZERO,
            Vec3::new(0.0, 0.0, 3.0),
            false,
        )
        .unwrap()
    }

    #[test]
    fn polar_rebuild_retains_the_original_curve_identity() {
        let mut kernel = k();
        let mut revolution = cone();
        let mut original = revolution.polar_curve.take().unwrap();
        let key = kernel
            .context
            .geometry_key(original.notify_identity_slot())
            .unwrap();
        let before = original.evaluate_point(&kernel, 0.25).unwrap();
        let original = std::cell::RefCell::new(Some(original));
        revolution
            .rebuild_polar_converter(&kernel, &|_, _, _, _| {
                Ok(original.borrow_mut().take().unwrap())
            })
            .unwrap();
        assert!(original.borrow().is_none());
        let mut moved = Vec::new();
        moved.push(revolution);
        for _ in 0..16 {
            moved.push(cone());
        }
        let retained = &moved[0];
        let curve = retained.polar_curve.as_ref().unwrap();
        assert_eq!(curve.notify_key(), Some(key));
        assert_eq!(curve.evaluate_point(&kernel, 0.25).unwrap(), before);
        assert!(retained.polar_curve().is_some());
        for copy in [
            retained.clone(),
            retained.clone_exact(),
            retained.clone_for_evaluation(0).unwrap(),
        ] {
            let copied = copy.polar_curve.as_ref().unwrap();
            assert_eq!(copied.notify_key(), None);
            assert_eq!(copied.evaluate_point(&kernel, 0.25).unwrap(), before);
        }
        assert_eq!(
            retained.polar_curve.as_ref().unwrap().notify_key(),
            Some(key)
        );
    }

    #[test]
    fn canonical_line_is_a_cone() {
        let s = cone();
        assert!(s.planar_generator());
        assert!(s.have_polar_conversion());
        assert_eq!(
            s.step_uv_domain(),
            Extent2d::from_bounds(0.0, 0.0, 360.0, 1.0)
        );
        assert!(s.is_kind_of(SurfOfRevolution::TYPE).unwrap());
        assert!(s.is_bounded().unwrap());
        // half way up, a quarter turn: radius 1.5 at height 1.5 on the Y axis
        let p = s.evaluate_step_point(&k(), Point2::new(90.0, 0.5)).unwrap();
        assert!((p - Vec3::new(0.0, 1.5, 1.5)).length() < 1e-12);
        // the STEP domain clamps without out-of-bounds evaluation
        let q = s.evaluate_step_point(&k(), Point2::new(90.0, 2.0)).unwrap();
        assert!((q - Vec3::new(0.0, 1.0, 3.0)).length() < 1e-12);
        let (ivl, param) = s.gen_dir_param_extent();
        assert_eq!(param, SurfParamType::V);
        assert_eq!((ivl.min(), ivl.max()), (0.0, 1.0));
        let m = s.max_analytic_domain(&k()).unwrap();
        assert_eq!((m.min().x, m.max().x), (0.0, 360.0));
    }

    #[test]
    fn step_derivatives_are_per_degree() {
        let s = cone();
        let d = s.evaluate_step(&k(), Point2::new(0.0, 0.0), 1, 1).unwrap();
        assert_eq!(d.len(), 4);
        // Du at u = 0 on radius 2: 2 * PI / 180 along Y
        let du = d.get(2).copied().unwrap();
        assert!((du - Vec3::new(0.0, 2.0 * PI / 180.0, 0.0)).length() < 1e-12);
        let e = s
            .evaluate_step(&k(), Point2::new(0.0, 0.0), 4, 4)
            .unwrap_err();
        assert_eq!(
            e.surface_failure(),
            Some(&SurfaceFailure::DerivativeOrderTooHigh { max: 3 })
        );
        assert_eq!(e.sm_status(), Some(crate::error::SM_ERR));
        // Boundary iso curves request pure U derivatives, despite C++'s
        // debug-only equal-order assertion. These are all defined in release.
        let sweep = s.evaluate_step(&k(), Point2::new(0.0, 0.0), 3, 0).unwrap();
        assert_eq!(sweep.len(), 4);
        assert_eq!(sweep[1], du);
        assert!((sweep[2] - Vec3::new(-2.0 * det::powi(PI / 180.0, 2), 0.0, 0.0)).length() < 1e-12);
        assert!((sweep[3] - Vec3::new(0.0, -2.0 * det::powi(PI / 180.0, 3), 0.0)).length() < 1e-12);
    }

    #[test]
    fn sweep_iso_curve_is_a_circle() {
        let s = cone();
        let iso = s
            .create_iso_parametric_curve(&k(), SurfParamType::V, 0.5, None)
            .unwrap();
        let CurveKind::Ellipse(e) = iso.curve.kind() else {
            panic!("not a circle");
        };
        assert!(e.is_circle_class());
        assert!((e.radius() - 1.5).abs() < 1e-12);
        let d = s.create_directrix_at_generator_param(&k(), 0.5).unwrap();
        assert!((d.radius - 1.5).abs() < 1e-12);
        assert!((d.axis_point - Vec3::new(0.0, 0.0, 1.5)).length() < 1e-12);
        let e = s
            .create_directrix_at_generator_param(&k(), 1.5)
            .unwrap_err();
        assert_eq!(
            e.surface_failure(),
            Some(&SurfaceFailure::ParameterOutsideGenerator)
        );
        assert_eq!(e.sm_status(), Some(crate::error::SM_ERR));
        // the generator direction is a B-spline
        let gen = s
            .create_iso_parametric_curve(&k(), SurfParamType::U, 0.5, None)
            .unwrap();
        assert!(matches!(gen.curve.kind(), CurveKind::BSpline(_)));
    }

    /// #32353: the profile starts `r` = 2e-5 off the axis, 4000 along it from the axis point, as
    /// a round of radius 4000 does beside one 2e-5 wider. The axis kept is the one given, and
    /// the circle its start turns in has radius `r`: both to the rounding of the start point,
    /// which is `4000 eps` (9e-13). The product with the whole vector tilted the axis by
    /// `4000 eps / r`, and `sqrt(|v|^2 - 4000^2)` steps by 4e-5.
    #[test]
    fn a_profile_starting_near_the_axis_and_far_along_it_keeps_the_axis_and_its_circle() {
        let (r, h) = (2e-5, 4000.0);
        // the axis, and a direction square to it
        let turned = [
            Vec3::new(2.0, -3.0, 6.0) / 7.0,
            Vec3::new(3.0, 6.0, 2.0) / 7.0,
        ];
        for [z, x] in [[Vec3::Z, Vec3::new(1.0, 0.0, 0.0)], turned] {
            let mut l = Line::from_points(x * r + z * h, x * h, 3);
            l.make_nurb().unwrap();
            let s = SurfOfRevolution::create_canonical(&k(), Curve::from(l), Vec3::ZERO, z, false)
                .unwrap();
            let tilt = s.position.z_axis().cross(z).length();
            assert!(tilt < 4.0 * f64::EPSILON, "the axis turned by {tilt:e}");
            let iso = s
                .create_iso_parametric_curve(&k(), SurfParamType::V, 0.0, None)
                .unwrap();
            let CurveKind::Ellipse(e) = iso.curve.kind() else {
                panic!("not a circle");
            };
            let off = (e.radius() - r).abs();
            assert!(off < 4.0 * h * f64::EPSILON, "radius {:e}", e.radius());
        }
    }

    /// #32353: a cone whose tip lies on a slanted axis, `h` along it from the axis point. The tip
    /// rounds to within `h eps` of the axis (1e-10 at 1e6), which leaves its direction from the
    /// axis to rounding alone, or none at all. Every such cone builds, about the axis given: the
    /// product with the whole vector tilted it by up to 54 degrees.
    #[test]
    fn a_cone_with_its_tip_on_a_slanted_axis_keeps_the_axis() {
        // the axis, and a direction square to it
        let z = Vec3::new(2.0, 3.0, 5.0).unitize().unwrap();
        let x = Vec3::new(3.0, -2.0, 0.0).unitize().unwrap();
        for p in [Vec3::ZERO, Vec3::new(100_000.1, -200_000.2, 50_000.3)] {
            for i in 1..=200 {
                let h = f64::from(i) * 5000.1;
                let mut l = Line::from_points(p + z * h, p + x * h, 3);
                l.make_nurb().unwrap();
                let s = SurfOfRevolution::create_canonical(&k(), Curve::from(l), p, z, false)
                    .unwrap_or_else(|e| panic!("a tip {h} along the axis: {e:?}"));
                let tilt = s.position.z_axis().cross(z).length();
                // the frame is remade where its Y is more than `EFF_ZERO` from square
                assert!(tilt < 2.0 * EFF_ZERO, "{h}: turned by {tilt:e}");
            }
        }
    }

    #[test]
    fn nurbs_to_step_round_trip() {
        let s = cone();
        let step = s
            .convert_uv_from_nurbs_to_step(&k(), Point2::new(0.0, 0.25))
            .unwrap();
        assert!(step.x.abs() < 1e-12);
        assert!((step.y - 0.25).abs() < 1e-12);
    }

    #[test]
    fn generator_rotation_and_equality() {
        let k = k();
        let s =
            SurfOfRevolution::create_canonical(&k, bezier(), Vec3::ZERO, Vec3::Z, false).unwrap();
        assert!(!s.planar_generator());
        let g = s.create_generator_from_angle(&k, 90.0).unwrap();
        let p = g.evaluate_point(&k, 0.0).unwrap();
        assert!((p - Vec3::new(0.0, 2.0, 0.0)).length() < 1e-12);
        let c = s.clone();
        assert!(s.approx_eq(&k, &c).unwrap());
        let mut t = s.clone();
        t.toggle_swap_uv_bit();
        assert!(!s.approx_eq(&k, &t).unwrap());
        // a non-planar generator needs the general intersector
        let plane = Plane::from_normal(Vec3::ZERO, Vec3::Z);
        let (more, x) = s
            .intersect_with_plane(
                &k,
                &plane,
                &Extent2d::from_bounds(-1.0, -1.0, 1.0, 1.0),
                None,
            )
            .unwrap();
        assert!(more && x.curves_3d.is_empty());
        // a planar one is intersected here (the plane has no owner)
        let mut plane = plane;
        plane.make_nurb().unwrap();
        let r = cone().intersect_with_plane(
            &k,
            &plane,
            &Extent2d::from_bounds(-1.0, -1.0, 1.0, 1.0),
            None,
        );
        assert!(r.is_ok_and(|(_, x)| x.curves_3d.len() == x.curve_types.len()));
    }

    /// A lazy line generator (`Line::from_points`, no NURB yet, as upstream's two-point
    /// `SmLine`) reaches `new`'s on-plane test, where upstream's virtual `MakeNurb` makes
    /// its NURB. The profile `(1, 0, 0)`–`(2, 0, 1)` about Z is `S(u, v) = Rz(u) λ(v)`
    /// (`u` in degrees, `v` the line's parameter on `[0, 1]`): `λ(1) = (2, 0, 1)` turned by
    /// 90° is `(0, 2, 1)`, and the profile lies on the X/Z plane.
    #[test]
    fn a_lazy_line_generator_revolves_through_its_on_plane_test() {
        for fixes in [
            crate::kernel::UpstreamFixes::default(),
            crate::kernel::UpstreamFixes::all(),
        ] {
            let k = Kernel {
                fixes,
                ..Kernel::default()
            };
            let line = Line::from_points(Vec3::new(1.0, 0.0, 0.0), Vec3::new(2.0, 0.0, 1.0), 3);
            assert!(line.base().gw_nurb().is_none());
            let s = SurfOfRevolution::create_canonical(
                &k,
                Curve::from(line),
                Vec3::ZERO,
                Vec3::Z,
                false,
            )
            .unwrap();
            assert!(s.planar_generator);
            let p = s.evaluate_step_point(&k, Point2::new(90.0, 1.0)).unwrap();
            assert!((p - Vec3::new(0.0, 2.0, 1.0)).length() <= 1e-12, "{p:?}");
        }
    }

    #[test]
    fn line_on_axis_has_no_frame() {
        let mut l = Line::from_points(Vec3::ZERO, Vec3::new(0.0, 0.0, 2.0), 3);
        l.make_nurb().unwrap();
        let r =
            SurfOfRevolution::create_canonical(&k(), Curve::from(l), Vec3::ZERO, Vec3::Z, false);
        assert!(matches!(&r, Err(e) if e.upstream_status() == Some(crate::error::SM_ERR)));
    }

    /// 2^-18, a start radius whose direction is lost 4 from the axis at 128 from the origin.
    const NARROW: f64 = 1.0 / 262_144.0;

    /// The whole turn of the line from `(near, 0, 0)` to `to` about the z axis through
    /// `(128, 0, 0)`, its points given from there (#33133).
    fn narrow_start(k: &Kernel, near: f64, to: Vec3) -> SurfOfRevolution {
        narrow_start_over(k, near, to, (0.0, 360.0))
    }

    /// [`narrow_start`] over the sweep `sweep` (start and end angle, in degrees).
    fn narrow_start_over(k: &Kernel, near: f64, to: Vec3, sweep: (f64, f64)) -> SurfOfRevolution {
        let origin = Vec3::new(128.0, 0.0, 0.0);
        let near = Vec3::new(near, 0.0, 0.0);
        let mut l = Line::from_points(origin + near, origin + to, 3);
        l.make_nurb().unwrap();
        let domain = Extent2d::from_bounds(sweep.0, 0.0, sweep.1, 1.0);
        let mut s =
            SurfOfRevolution::new(k, Curve::from(l), origin, Vec3::X, Vec3::Y, domain, false)
                .unwrap();
        s.make_nurb(k).unwrap();
        s
    }

    fn polar_radius(s: &SurfOfRevolution) -> f64 {
        let Some(CurveKind::Ellipse(e)) = s.polar_curve.as_ref().map(Curve::kind) else {
            panic!("the polar curve is a circle");
        };
        e.radius().abs()
    }

    /// The far end's circle is chosen by where the generator's ends are, not by how the line
    /// is parameterised: its NURB interval stretched from `[0, 1]` to `[0, 1e9]` is the same
    /// segment, and the polar circle is the far one before and after (#33133). Its ends read
    /// at STEP parameters as if they were NURB ones, the far radius came out as the near one.
    #[test]
    fn the_far_polar_circle_is_chosen_whatever_the_line_s_parameterisation() {
        let k = k();
        let mut s = narrow_start(&k, NARROW, Vec3::new(4.0, 0.0, 2.0));
        assert!((polar_radius(&s) - 4.0).abs() < 1e-9);
        let Some(CurveKind::Line(l)) = s.gen_curve.as_mut().map(Curve::kind_mut) else {
            panic!("a line generator");
        };
        l.edit_parameterization(&Extent1d::from_min_max(0.0, 1.0e9))
            .unwrap();
        s.rebuild_polar_converter(&k, &SurfOfRevolution::own_sweep_iso)
            .unwrap();
        assert!((polar_radius(&s) - 4.0).abs() < 1e-9);
    }

    /// The largest distance of `s`'s NURB at the converted parameters from its formula over a
    /// few points, as a fraction of test 8's tolerance, `10 * EFF_ZERO * (1 + size)`.
    fn off_the_formula(k: &Kernel, s: &SurfOfRevolution) -> f64 {
        let mut worst = 0.0_f64;
        for a in [0.125, 0.25, 0.5, 0.6, 0.85] {
            for b in [0.25, 0.5, 0.9, 1.0] {
                let uv = s.step_uv_domain().evaluate(a, b);
                let want = s.evaluate_step_point(k, uv).unwrap();
                let nurb = s.convert_uv_from_step_to_nurbs(k, uv).unwrap();
                let got = s.base.evaluate_point(nurb).unwrap();
                worst = worst
                    .max(want.distance(got) / (10.0 * EFF_ZERO * (1.0 + want.max_dimension())));
            }
        }
        worst
    }

    /// A line whose ends lie in different half planes through the axis: one through the axis
    /// (a double cone's, its far end half a turn round) and one skew to it (a hyperboloid's,
    /// its far end `atan(3 / 2)` round). Each circle's angles are measured from the line's own
    /// point on it, so the far circle's are the sweep's there as on one nappe, and the far
    /// circle is taken (#33133). A STEP parameter converts to the NURB parameter of the same
    /// point, to the tolerance of the surface check's test 8: `(90, 1)` on the first is
    /// `(128, -4, 2)`. Measured from the frame's x-axis, the far circle of the first gave
    /// the sweep's start there, `(124, 0, 2)`. Over `[-30, 200]` the third line's start circle
    /// is 8.5 times that tolerance off at the far end, its far circle 4e-5 of it.
    #[test]
    fn the_far_polar_circle_measures_the_sweep_in_any_half_plane() {
        let k = k();
        for (near, to) in [
            (NARROW, Vec3::new(-4.0, 0.0, 2.0)),
            (NARROW, Vec3::new(2.0, 3.0, 2.0)),
            (-NARROW, Vec3::new(4.0, 0.0, 2.0)),
        ] {
            for sweep in [(0.0, 360.0), (-30.0, 200.0)] {
                let s = narrow_start_over(&k, near, to, sweep);
                assert!(polar_radius(&s) > 1.0, "{near:e} {to:?} {sweep:?}");
                let off = off_the_formula(&k, &s);
                assert!(off < 1.0, "{near:e} {to:?} {sweep:?}: {off:e}");
            }
        }
        let double_cone = narrow_start(&k, NARROW, Vec3::new(-4.0, 0.0, 2.0));
        let p = double_cone
            .evaluate_step_point(&k, Point2::new(90.0, 1.0))
            .unwrap();
        assert!(p.distance(Vec3::new(128.0, -4.0, 2.0)) < 1e-9, "{p:?}");
    }

    /// The far circle is not taken where its angles are a turn off the sweep's: the far end in
    /// the direction of the frame's x-axis and the sweep `[-245, -195]`, which the iso curve
    /// there counts as `[115, 165]`; the NURB at its angles is up to 3.3 off the formula. The
    /// start circle, across the axis, is counted in the sweep's own turn and is kept.
    #[test]
    fn a_far_polar_circle_a_turn_off_the_sweep_is_not_taken() {
        let k = k();
        let s = narrow_start_over(&k, -NARROW, Vec3::new(4.0, 0.0, 2.0), (-245.0, -195.0));
        assert!(polar_radius(&s) < 1.0);
        let off = off_the_formula(&k, &s);
        assert!(off < 1.0, "{off:e}");
    }

    /// An arc that starts a hair off the axis, as a round's section does where it runs round one
    /// a hair wider (#32353): a quarter circle of radius `r` from `gap` off the axis at `r` along
    /// it, out to `r + gap`. On its start circle a coordinate's rounding turned the angles by
    /// `1e-13 / gap`, which put the NURB off the formula at the far end by up to 3 times the
    /// check's tolerance; its far circle keeps every point within it.
    #[test]
    fn an_arc_starting_near_the_axis_measures_its_angles_on_its_far_circle() {
        let k = k();
        for (r, gap, h) in [(12.865_881, 1.19e-4, 98.68), (26.860_535, 4.65e-4, 238.28)] {
            for i in 0..40 {
                let f = f64::from(i);
                let at = Vec3::new(1234.5 + 7.31 * f, -777.7 - 5.17 * f, h - r);
                // in the direction (cos, sin) of a turn of 9 degrees each
                let (s, c) = det::sin_cos(f * PI / 20.0);
                let out = Vec3::new(c, s, 0.0);
                let centre = at + out * gap;
                let arc = BSplineCurve::create_arc_from_points(
                    centre,
                    centre + Vec3::Z * r,
                    centre + out * r,
                    NurbCircleParam::Quadratic,
                )
                .unwrap();
                let s =
                    SurfOfRevolution::create_canonical(&k, arc.into(), at, Vec3::Z, false).unwrap();
                let off = off_the_formula(&k, &s);
                assert!(off < 0.1, "{r} {i}: {off:e}");
                assert!((polar_radius(&s) - r - gap).abs() < 1e-9, "{r} {i}");
            }
        }
    }

    /// The polar circle is the surface's whole sweep iso, so its angles are the surface's
    /// sweep interval, wherever the surface sits (#18461). The line `(rho, 0, 0)`-`(1.3, 0,
    /// 1.29)` swept about Z from 0 to `span` degrees starts on a circle of radius `rho`.
    /// Measured from its NURB's end points away from the world origin, that circle's angles
    /// were off by the rounding of a coordinate over `rho`: 2e-10 degrees at `rho` 0.003 and
    /// 130 mm, past `SmSurfOfRevolution` Test #7's 1.2e-10 degrees for a sweep of 123.4, and
    /// 3e-7 degrees at `rho` 0.001 and 1e5 mm. 55 of these 100 surfaces were off before.
    #[test]
    fn the_polar_circle_spans_the_sweep_interval_far_from_the_origin() {
        let k = k();
        let mut checked = 0;
        let mut off = Vec::new();
        for origin in [
            Vec3::ZERO,
            Vec3::new(128.88, 6.05, 43.89),
            Vec3::new(-1290.5, 730.25, 4400.125),
            Vec3::new(1.0e5, 0.0, 0.0),
        ] {
            for rho in [1.0, 0.1, 0.01, 0.003, 0.001] {
                for span in [90.0, 89.999_999_999_913_81, 37.5, 123.4, 270.0] {
                    let mut l = Line::from_points(
                        origin + Vec3::new(rho, 0.0, 0.0),
                        origin + Vec3::new(1.3, 0.0, 1.29),
                        3,
                    );
                    l.make_nurb().unwrap();
                    let mut s = SurfOfRevolution::new(
                        &k,
                        Curve::from(l),
                        origin,
                        Vec3::X,
                        Vec3::Y,
                        Extent2d::from_bounds(0.0, 0.0, span, 1.0),
                        false,
                    )
                    .unwrap();
                    s.make_nurb(&k).unwrap();
                    assert!(s.have_polar_conversion());
                    let sweep = s.step_uv_domain().u_interval();
                    let polar = s.polar_curve().unwrap().step_interval();
                    if (polar.min(), polar.max()) != (sweep.min(), sweep.max()) {
                        off.push(format!(
                            "at {origin:?}, rho {rho}, span {span}: sweep [{}, {}], polar [{}, {}]",
                            sweep.min(),
                            sweep.max(),
                            polar.min(),
                            polar.max()
                        ));
                    }
                    checked += 1;
                }
            }
        }
        assert_eq!(checked, 100);
        assert!(
            off.is_empty(),
            "{} of {checked}:\n{}",
            off.len(),
            off.join("\n")
        );
    }

    /// The full revolution about Z through the origin of the unbounded line
    /// `point + s * vector` (`Line::create_canonical`, as the STEP reader builds a
    /// `LINE` profile).
    fn unbounded_line_revolution(point: Point3, vector: Vec3) -> (Kernel, SurfOfRevolution) {
        let k = k();
        let line = Line::create_canonical(point, vector);
        let s =
            SurfOfRevolution::create_canonical(&k, Curve::from(line), Vec3::ZERO, Vec3::Z, false)
                .unwrap();
        (k, s)
    }

    /// Asserts that `point` inverts to the STEP parameters `uv` (exact to rounding),
    /// both in the surface's domain and without it (the STEP window's
    /// `step_inversion_unbounded`), and that the surface evaluates there back to
    /// `point`.
    fn assert_inverts(k: &Kernel, s: &SurfOfRevolution, point: Point3, uv: Point2) {
        let bounded = s.step_inversion(k, &s.step_uv_domain(), point, 1e-9, None);
        let unbounded = s.step_inversion_unbounded(k, point, 1e-9);
        for (mode, r) in [("bounded", bounded), ("unbounded", unbounded)] {
            let (got, _) =
                r.unwrap_or_else(|e| panic!("{point:?} does not invert ({mode}): {e:?}"));
            assert!(
                (got.x - uv.x).abs() <= 1e-9 && (got.y - uv.y).abs() <= 1e-9,
                "{point:?} inverts ({mode}) to {got:?}, expected {uv:?}"
            );
        }
        let back = s.evaluate_step_point(k, uv).unwrap();
        assert!(
            (back - point).length() <= 1e-9,
            "({uv:?}) evaluates to {back:?}"
        );
    }

    /// tangency-labs/solidcore#2628 item 4: the profile `(1, 0, 0) + s (1, 0, 1)`
    /// crosses the axis at `s = -1`. The surface is `S(u, v) = Rz(u) λ(v)` (ISO
    /// 10303-42 `surface_of_revolution`: `u = 0` is the profile itself), so
    /// `λ(1) = (2, 0, 1)` is `(u, v) = (0, 1)`; turned by 90° about Z it is
    /// `(0, 2, 1) = (90, 1)`; `λ(-1/2) = (1/2, 0, -1/2)`, between the crossing and the
    /// profile's origin, is `(0, -1/2)`. The frame faces the profile's origin,
    /// X = (1, 0, 0) (WR-738). Upstream's frame faces the line's start at
    /// `s = -SM_INFINITE_PARAMETER`, past the axis: X = (-1, 0, 0), and its inversion
    /// refuses these points, on the nappe of the profile's origin (`SM_ERR`).
    #[test]
    fn unbounded_line_crossing_the_axis_inverts_on_its_origin_side() {
        let (point, vector) = (Vec3::new(1.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 1.0));
        let (k, s) = unbounded_line_revolution(point, vector);
        assert_eq!(s.position().x_axis(), Vec3::new(1.0, 0.0, 0.0));
        assert_inverts(&k, &s, Vec3::new(2.0, 0.0, 1.0), Point2::new(0.0, 1.0));
        assert_inverts(&k, &s, Vec3::new(0.0, 2.0, 1.0), Point2::new(90.0, 1.0));
        assert_inverts(&k, &s, Vec3::new(0.5, 0.0, -0.5), Point2::new(0.0, -0.5));
    }

    /// The mirror image: `(-1, 0, 0) + s (-1, 0, 1)` lies on the -X side of the axis
    /// near its origin, and its start at `s = -SM_INFINITE_PARAMETER` on the +X side.
    /// The frame faces the origin, X = (-1, 0, 0) and Y = Z x X = (0, -1, 0):
    /// `λ(1) = (-2, 0, 1)` is `(0, 1)`, and `(0, -2, 1)`, along Y, is `(90, 1)`.
    #[test]
    fn unbounded_line_on_the_other_side_inverts() {
        let (point, vector) = (Vec3::new(-1.0, 0.0, 0.0), Vec3::new(-1.0, 0.0, 1.0));
        let (k, s) = unbounded_line_revolution(point, vector);
        assert_eq!(s.position().x_axis(), Vec3::new(-1.0, 0.0, 0.0));
        assert_inverts(&k, &s, Vec3::new(-2.0, 0.0, 1.0), Point2::new(0.0, 1.0));
        assert_inverts(&k, &s, Vec3::new(0.0, -2.0, 1.0), Point2::new(90.0, 1.0));
    }

    /// The generator line `(1, 0, 0) + s (1, 0, 1)` on `[from, to]`.
    fn slanted_line(from: f64, to: f64) -> Curve {
        Curve::from(Line::bounded(
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 1.0),
            &Extent1d::from_min_max(from, to),
            &BoundedLineOptions {
                scale: 2.0_f64.sqrt(),
                ..BoundedLineOptions::default()
            },
        ))
    }

    /// The cubic Bezier generator of `points` on the knots `[from, to]`.
    fn cubic(points: &[[f64; 3]], from: f64, to: f64) -> Curve {
        let net = points
            .iter()
            .map(|&[x, y, z]| CPoint::new(x, y, z, NOW))
            .collect();
        let knots = vec![from, from, from, from, to, to, to, to];
        let curve = NurbCurve::new(net, 3, knots).unwrap();
        Curve::from(BSplineCurve::from_nurb(curve, 3, false))
    }

    /// Asserts that the NURB of `s` at the converted parameters is the surface's own point
    /// `S(u, v) = Rz(u) λ(v)`, that the parameters convert back, and that the surface passes
    /// its check.
    fn assert_converts(name: &str, s: SurfOfRevolution) {
        let k = k();
        let domain = s.step_uv_domain();
        for (fu, fv) in [(0.1, 0.2), (0.3, 0.9), (0.4567, 0.7654), (0.8, 0.1)] {
            let uv = domain.evaluate(fu, fv);
            let nurbs_uv = s.convert_uv_from_step_to_nurbs(&k, uv).unwrap();
            let on_nurb = s.base().evaluate_point(nurbs_uv).unwrap();
            let point = s.evaluate_step_point(&k, uv).unwrap();
            assert!(
                on_nurb.distance(point) <= 1e-13,
                "{name} at {uv:?}: {on_nurb:?} and {point:?}"
            );
            let back = s.convert_uv_from_nurbs_to_step(&k, nurbs_uv).unwrap();
            assert!(
                (back.x - uv.x).abs() <= 1e-11 && (back.y - uv.y).abs() <= 1e-13,
                "{name} at {uv:?}: back at {back:?}"
            );
        }
        let surface = Surface::from(s);
        let mut reports = crate::geom::assert_array::AssertArray::new();
        let key = ObjectKey(1);
        let valid = surface.assert_valid(&k, Some(&mut reports), 2, key);
        assert!(valid.unwrap(), "{name}: {:?}", reports.reports());
    }

    /// The angle of a surface of revolution is measured from its profile (`S(u, v) =
    /// Rz(u) λ(v)`, ISO 10303-42), whichever way its placement's X axis faces, so the NURB
    /// at the converted parameters is the surface's own point. The profile's start, where
    /// the polar converter's circle is taken, is out of the X axis's direction for
    ///
    /// - a line that crosses the axis, its placement facing the side of parameter 0;
    /// - a spline whose plane misses the axis, and one in space, with parameter 0 inside
    ///   their knots (the same splines on `[0, 1]` start at parameter 0);
    /// - a placement given with its X axis across the axis from the profile, or square to it.
    ///
    /// The converter measured from the X axis: up to the diameter of the profile's circle off.
    #[test]
    fn conversions_measure_the_angle_from_the_profile() {
        let k = k();
        let canonical =
            |c| SurfOfRevolution::create_canonical(&k, c, Vec3::ZERO, Vec3::Z, false).unwrap();
        let crossing = canonical(slanted_line(-3.0, 1.0));
        assert_eq!(crossing.position().x_axis(), Vec3::X);
        assert_converts("a line across the axis", crossing);
        let swapped = SurfOfRevolution::create_canonical(
            &k,
            slanted_line(-3.0, 1.0),
            Vec3::ZERO,
            Vec3::Z,
            true,
        )
        .unwrap();
        assert_converts("a line across the axis, u and v swapped", swapped);

        let beside = [
            [2.0, 0.0, 0.0],
            [2.0, 1.0, 1.0],
            [2.0, 2.0, 2.0],
            [2.0, 3.0, 3.0],
        ];
        let in_space = [
            [2.0, 0.0, 0.0],
            [2.0, 2.0, 1.0],
            [0.0, 3.0, 2.0],
            [-2.0, 2.0, 3.0],
        ];
        for from in [0.0, -1.0] {
            let name = format!("a plane beside the axis, knots from {from}");
            assert_converts(&name, canonical(cubic(&beside, from, 1.0)));
            let name = format!("a space curve, knots from {from}");
            assert_converts(&name, canonical(cubic(&in_space, from, 1.0)));
        }

        for x in [Vec3::X, -Vec3::X, Vec3::Y] {
            for (start, end) in [(0.0, 360.0), (30.0, 250.0), (-90.0, 45.0)] {
                let domain = Extent2d::from_bounds(start, 0.0, end, 1.0);
                let line = slanted_line(0.0, 1.0);
                let y = Vec3::Z.cross(x);
                let mut s =
                    SurfOfRevolution::new(&k, line, Vec3::ZERO, x, y, domain, false).unwrap();
                s.make_nurb(&k).unwrap();
                assert_eq!(s.step_uv_domain(), domain);
                assert_converts(&format!("X axis {x:?}, [{start}, {end}]"), s);
            }
        }
    }

    /// The largest distance of `off` from the offset of `s` by `d`, worked out from the
    /// profile alone. `S(u, v) = Rz(u) P(v)` has the normal `Rz(u) N(v)` with `N` along
    /// `(z x P) x P'` (the other way with u and v swapped), so the offset is the revolution of
    /// `P + d N`: every point of `off` must have the radius and height of a point of that
    /// curve (4000 chords, within 1e-7 of it here), and its corners must be the corners of `s`
    /// moved by `d N`.
    fn distance_from_the_true_offset(s: &SurfOfRevolution, off: &Surface, d: f64) -> f64 {
        let k = k();
        let domain = s.step_uv_domain();
        let side = if s.swap_uv() { -d } else { d };
        let moved = |u: f64, v: f64| {
            let at = |v| s.evaluate_step_point(&k, Point2::new(u, v)).unwrap();
            let p = at(v);
            // the derivative to second order, from points inside the profile
            let h = if v + 2e-5 <= domain.max().y {
                1e-5
            } else {
                -1e-5
            };
            let tangent = (4.0 * at(v + h) - at(v + 2.0 * h) - 3.0 * p) / h;
            let n = Vec3::Z.cross(p).cross(tangent);
            p + side / n.length() * n
        };
        let (from, to) = (domain.min(), domain.max());
        let meridian: Vec<(f64, f64)> = (0..=4000)
            .map(|i| moved(from.x, from.y + (to.y - from.y) * f64::from(i) / 4000.0))
            .map(|p| (det::hypot(p.x, p.y), p.z))
            .collect();
        let nat = off.natural_uv_domain_with_nurb(&k).unwrap();
        let point = |a: f64, b: f64| {
            let (a, b) = if s.swap_uv() { (b, a) } else { (a, b) };
            off.evaluate_point(&k, nat.evaluate(a, b)).unwrap()
        };
        let mut worst = 0.0_f64;
        for (a, u) in [(0.0, from.x), (1.0, to.x)] {
            for (b, v) in [(0.0, from.y), (1.0, to.y)] {
                worst = worst.max(point(a, b).distance(moved(u, v)));
            }
        }
        for i in 0..=8 {
            for j in 0..=8 {
                let q = point(f64::from(i) / 8.0, f64::from(j) / 8.0);
                let (r, z) = (det::hypot(q.x, q.y), q.z);
                let nearest = meridian.windows(2).fold(f64::INFINITY, |best, w| {
                    let ((r0, z0), (r1, z1)) = (w[0], w[1]);
                    let (dr, dz) = (r1 - r0, z1 - z0);
                    let t = ((r - r0) * dr + (z - z0) * dz) / (dr * dr + dz * dz);
                    let t = t.clamp(0.0, 1.0);
                    best.min(det::hypot(r - r0 - t * dr, z - z0 - t * dz))
                });
                worst = worst.max(nearest);
            }
        }
        worst
    }

    /// solidcraft#33592: the offset of a surface of revolution is at its distance along the
    /// surface's normal, wherever the profile lies about the axis and wherever the sweep
    /// starts, and it passes the surface check. The copies of the sweep circle were flipped to
    /// the other side of the axis for a sweep starting between 90 and 270 degrees, and the
    /// profile was moved within the frame's x-z plane whether it lay there or not.
    #[test]
    fn an_offset_lies_along_the_normals_whatever_the_profile_and_sweep() {
        let k = k();
        let profiles = [
            ("line in the xz plane", slanted_line(0.0, 1.0)),
            (
                "cubic in the xz plane",
                cubic(
                    &[
                        [2.0, 0.0, 0.0],
                        [2.3, 0.0, 1.0],
                        [2.1, 0.0, 2.0],
                        [2.5, 0.0, 3.0],
                    ],
                    0.0,
                    1.0,
                ),
            ),
            (
                "cubic beside the axis",
                cubic(
                    &[
                        [2.0, 0.0, 0.0],
                        [2.0, 1.0, 1.0],
                        [2.5, 2.0, 2.0],
                        [2.0, 3.0, 3.0],
                    ],
                    0.0,
                    1.0,
                ),
            ),
            (
                "cubic in space",
                cubic(
                    &[
                        [2.0, 0.0, 0.0],
                        [2.0, 2.0, 1.0],
                        [0.0, 3.0, 2.0],
                        [-2.0, 2.0, 3.0],
                    ],
                    0.0,
                    1.0,
                ),
            ),
        ];
        let sweeps = [
            (0.0, 360.0),
            (0.0, 90.0),
            (80.0, 170.0),
            (100.0, 200.0),
            (200.0, 260.0),
            (280.0, 350.0),
            (-60.0, 30.0),
            (-120.0, 60.0),
        ];
        let mut wrong = Vec::new();
        for (name, profile) in &profiles {
            for (from, to) in sweeps {
                for x in [Vec3::X, -Vec3::X] {
                    for swap in [false, true] {
                        let domain = Extent2d::from_bounds(from, 0.0, to, 1.0);
                        let y = Vec3::Z.cross(x);
                        let gen = profile.clone();
                        let mut s =
                            SurfOfRevolution::new(&k, gen, Vec3::ZERO, x, y, domain, swap).unwrap();
                        s.make_nurb(&k).unwrap();
                        let surface = Surface::from(s.clone());
                        for d in [0.1, -0.1] {
                            let off = surface.create_offset_surface(&k, d, 1e-6).unwrap().unwrap();
                            let e = distance_from_the_true_offset(&s, &off, d);
                            let valid = off.assert_valid(&k, None, 2, ObjectKey(1)).unwrap();
                            if e.is_nan() || e > 1e-6 || !valid {
                                wrong.push(format!(
                                    "{name}, [{from}, {to}], X {:+}, swapped {swap}, by {d}: {e:.3e} off, valid {valid}",
                                    x.x
                                ));
                            }
                        }
                    }
                }
            }
        }
        assert!(wrong.is_empty(), "{}:\n{}", wrong.len(), wrong.join("\n"));
    }

    /// The largest distance, in radius and height, of the points `P + d N` of `s`'s profile for
    /// `v` in `[low, high]` from the profile of `off` (the true offset's points, against `off`'s
    /// meridian at its first angle as 50000 chords). Unlike [`distance_from_the_true_offset`] it
    /// measures a stretch of the profile only, away from where it touches the axis. The chords
    /// are within `L^2 k / (8 n^2)` of the meridian, under 4e-8 for the length `L < 13` and the
    /// curvature `k <= 4` of the profiles here.
    fn distance_to_the_offset_profile(
        s: &SurfOfRevolution,
        off: &Surface,
        d: f64,
        low: f64,
        high: f64,
    ) -> f64 {
        let k = k();
        let domain = s.step_uv_domain();
        let side = if s.swap_uv() { -d } else { d };
        let u = domain.min().x;
        let at = |v| s.evaluate_step_point(&k, Point2::new(u, v)).unwrap();
        let nat = off.natural_uv_domain_with_nurb(&k).unwrap();
        let meridian: Vec<(f64, f64)> = (0..=50000)
            .map(|i| {
                let (a, b) = (0.0, f64::from(i) / 50000.0);
                let (a, b) = if s.swap_uv() { (b, a) } else { (a, b) };
                off.evaluate_point(&k, nat.evaluate(a, b)).unwrap()
            })
            .map(|p| (det::hypot(p.x, p.y), p.z))
            .collect();
        let mut worst = 0.0_f64;
        for i in 0..=60 {
            let v = low + (high - low) * f64::from(i) / 60.0;
            let p = at(v);
            let h = 1e-5;
            let tangent = (at(v + h) - at(v - h)) * (0.5 / h);
            let n = Vec3::Z.cross(p).cross(tangent);
            let q = p + side / n.length() * n;
            let (r, z) = (det::hypot(q.x, q.y), q.z);
            let nearest = meridian.windows(2).fold(f64::INFINITY, |best, w| {
                let ((r0, z0), (r1, z1)) = (w[0], w[1]);
                let (dr, dz) = (r1 - r0, z1 - z0);
                let t = (((r - r0) * dr + (z - z0) * dz) / (dr * dr + dz * dz)).clamp(0.0, 1.0);
                best.min(det::hypot(r - r0 - t * dr, z - z0 - t * dz))
            });
            worst = worst.max(nearest);
        }
        worst
    }

    /// [`generator_side`](super::super::p2::generator_side) reads a line or circle from the
    /// NURB it makes for it, measured from the axis through `origin`: a lazy line (no NURB yet)
    /// behind the axis, ahead of it and across it, from two axes; a line that ends on an axis a
    /// million along x, 1.2e-10 past it by rounding (the spacing of doubles there), within the
    /// zero of its size; a whole circle about `(-3, 0, 1)` in the x-z plane, behind the axis
    /// with radius 1 and across it with radius 4; and arcs of the circle of radius 4, whose
    /// whole circle crosses the axis, read over the arc alone: the half from 90 to 270 degrees
    /// (`x <= -3`) behind, the same half mirrored about the axis (`x >= 3`) ahead, and the arc
    /// from -60 to 60 degrees (`x` from -1 to 1) across. Each arc is read as constructed (the
    /// constructor makes its NURB) and with its NURB made again. An arc reaches this without
    /// its NURB only from a file read ([`Ellipse::empty`] filled); the half behind, built that
    /// way about the origin and read from an axis 3 along x, must read the same.
    #[test]
    fn a_line_or_circle_generator_s_side_is_read_from_its_nurb() {
        let k = k();
        let side = |c: Curve, origin: Vec3| {
            super::super::p2::generator_side(&k, &c, origin, Vec3::X).unwrap()
        };
        let line = |a: Vec3, b: Vec3| {
            let l = Line::from_points(a, b, 3);
            assert!(l.base().gw_nurb().is_none());
            Curve::from(l)
        };
        for o in [Vec3::ZERO, Vec3::new(10.0, 0.0, 5.0)] {
            let at = |x: f64, z: f64| o + Vec3::new(x, 0.0, z);
            assert_eq!(side(line(at(-1.0, 0.0), at(-2.0, 1.0)), o), -1.0, "{o:?}");
            assert_eq!(side(line(at(1.0, 0.0), at(2.0, 1.0)), o), 1.0, "{o:?}");
            assert_eq!(side(line(at(-1.0, 0.0), at(2.0, 1.0)), o), 1.0, "{o:?}");
        }
        let far = Vec3::new(1.0e6, 0.0, 0.0);
        let grazing = line(
            far + Vec3::new(1.0e-10, 0.0, 0.0),
            far + Vec3::new(-1.0, 0.0, 1.0),
        );
        assert_eq!(side(grazing, far), -1.0);
        let circle = |radius: f64| {
            let whole = Extent1d::from_min_max(0.0, 360.0);
            let centre = Vec3::new(-3.0, 0.0, 1.0);
            let options = EllipseOptions::default();
            let c = Ellipse::new_circle(&k, centre, Vec3::X, Vec3::Z, whole, radius, &options);
            Curve::from(c.unwrap())
        };
        assert_eq!(side(circle(1.0), Vec3::ZERO), -1.0);
        assert_eq!(side(circle(4.0), Vec3::ZERO), 1.0);
        let arc = |centre: f64, from: f64, to: f64, again: bool| {
            let span = Extent1d::from_min_max(from, to);
            let centre = Vec3::new(centre, 0.0, 1.0);
            let options = EllipseOptions::default();
            let c = Ellipse::new_circle(&k, centre, Vec3::X, Vec3::Z, span, 4.0, &options);
            let mut c = c.unwrap();
            if again {
                c.make_nurb(&k).unwrap();
            }
            Curve::from(c)
        };
        for again in [false, true] {
            assert_eq!(
                side(arc(-3.0, 90.0, 270.0, again), Vec3::ZERO),
                -1.0,
                "{again}"
            );
            assert_eq!(
                side(arc(3.0, -90.0, 90.0, again), Vec3::ZERO),
                1.0,
                "{again}"
            );
            assert_eq!(
                side(arc(-3.0, -60.0, 60.0, again), Vec3::ZERO),
                1.0,
                "{again}"
            );
        }
        let mut read = Ellipse::empty(3);
        read.set_radius(4.0);
        read.set_step_interval(Extent1d::from_min_max(90.0, 270.0));
        assert!(read.base().gw_nurb().is_none());
        assert_eq!(side(Curve::from(read), Vec3::new(3.0, 0.0, 0.0)), -1.0);
    }

    /// The side a generator lies on is read from the whole generator, not from its ends and
    /// middle. Two quartic profiles `x(t) = x0 + c t (1 - t) (2t - 1)^2`, `z = 4t`, have their
    /// ends and middle at `x0`. The first (`x0 = 0`, `c = -16`) lies behind the axis and touches
    /// it only at those three points. The second (`x0 = -0.2`, `c = 16`) lies on both sides and
    /// is ahead of the axis only between them. A generator on both sides keeps the side of +x,
    /// right for its part ahead of the axis. Each whole profile is swept, and its offset is
    /// measured over a stretch away from the axis: the first over `t` in `[0.1, 0.4]` (`x` from
    /// -1 to -0.15), the second over `[0.05, 0.35]`, wholly ahead (`x` from 0.12 to 0.8). Read
    /// from the three points, the first took the side of +x and the second that of -x, and each
    /// offset lay about 2 |d| from the true one there. A third profile is the half of the circle
    /// of radius 4 about `(-3, 0, 1)` from 90 to 270 degrees, behind the axis though its whole
    /// circle crosses it, measured from 100 to 260 degrees (its offset is the concentric arc).
    #[test]
    fn a_generator_s_side_is_read_between_its_ends_and_middle() {
        let k = k();
        // the Bernstein coefficients of `t (1 - t) (2t - 1)^2` are 0, 1/4, -1/3, 1/4, 0
        let quartic = |x: [f64; 5]| {
            let z = [0.0, 1.0, 2.0, 3.0, 4.0];
            let net = x
                .iter()
                .zip(z)
                .map(|(&x, z)| CPoint::new(x, 0.0, z, NOW))
                .collect();
            let knots = vec![0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0, 1.0];
            let nurb = NurbCurve::new(net, 4, knots).unwrap();
            Curve::from(BSplineCurve::from_nurb(nurb, 4, false))
        };
        let half = Ellipse::new_circle(
            &k,
            Vec3::new(-3.0, 0.0, 1.0),
            Vec3::X,
            Vec3::Z,
            Extent1d::from_min_max(90.0, 270.0),
            4.0,
            &EllipseOptions::default(),
        )
        .unwrap();
        let profiles = [
            (
                "behind",
                quartic([0.0, -4.0, 16.0 / 3.0, -4.0, 0.0]),
                (0.0, 1.0),
                0.1,
                0.4,
            ),
            (
                "on both sides",
                quartic([-0.2, 3.8, -0.2 - 16.0 / 3.0, 3.8, -0.2]),
                (0.0, 1.0),
                0.05,
                0.35,
            ),
            (
                "half circle behind",
                Curve::from(half),
                (90.0, 270.0),
                100.0,
                260.0,
            ),
        ];
        let mut wrong = Vec::new();
        for (name, profile, (start, end), low, high) in &profiles {
            for (from, to) in [(0.0, 360.0), (80.0, 170.0), (200.0, 260.0)] {
                for swap in [false, true] {
                    let domain = Extent2d::from_bounds(from, *start, to, *end);
                    let gen = profile.clone();
                    let mut s =
                        SurfOfRevolution::new(&k, gen, Vec3::ZERO, Vec3::X, Vec3::Y, domain, swap)
                            .unwrap();
                    s.make_nurb(&k).unwrap();
                    let surface = Surface::from(s.clone());
                    for d in [0.1, -0.1] {
                        let off = surface.create_offset_surface(&k, d, 1e-6).unwrap().unwrap();
                        let e = distance_to_the_offset_profile(&s, &off, d, *low, *high);
                        if e.is_nan() || e > 1e-6 {
                            wrong.push(format!(
                                "{name}, [{from}, {to}], swapped {swap}, by {d}: {e:.3e} off"
                            ));
                        }
                    }
                }
            }
        }
        assert!(wrong.is_empty(), "{}:\n{}", wrong.len(), wrong.join("\n"));
    }

    /// solidcraft#33592: the side of a profile of degree 11, past the degree the spans' ranges
    /// take, is read from its control points, and a profile they leave open keeps the side of +x
    /// rather than refusing the offset. The Bezier profiles of degree 11 with the controls
    /// `x_i = -2 + 0.3 sin(1.3 i)`, `z_i = 4 i / 11` (`x` from -2.3 to -1.7, wholly behind the
    /// axis) and the same mirrored (wholly ahead) read -1 and 1, and each swept and offset by
    /// 0.1 either way lies on the true offset over `t` in `[0.02, 0.98]`; the side was refused
    /// and the offset with it. The controls `x_i = -1 + 2 i / 11 + 0.3 sin(1.3 i)` lie on both
    /// sides of the axis, and so does the profile: 1, not a refusal. So do the profiles the
    /// controls cannot bound, a weight below or at zero (the quadratic with controls
    /// `(-1, 0)`, `(-2, 1)`, `(-1, 2)` and the middle weight -0.5 or 0).
    /// Three profiles reach the axis and read -1: the controls of the first moved by their
    /// largest `x` so that control 6 lies on the axis (the profile itself keeps 3.53e-3 from
    /// it), the same moved on by the side's zero `EFF_ZERO (1 + size)` (5e-12 with size 4),
    /// and the first's controls scaled by `(11 - i) / 11`, which ends on the axis. Each lies
    /// on the true offset 0.1 away from the axis, and the first two 1e-3 towards it, which
    /// leaves room to the axis: read +1, the offset would go the other way.
    #[test]
    fn a_generator_of_any_degree_has_its_side_read_or_kept() {
        let k = k();
        let side = |c: &Curve| super::super::p2::generator_side(&k, c, Vec3::ZERO, Vec3::X);
        let profile = |x: &dyn Fn(f64) -> f64| {
            let net = (0..12)
                .map(|i| {
                    let i = f64::from(i);
                    CPoint::new(x(i), 0.0, 4.0 * i / 11.0, NOW)
                })
                .collect();
            let knots = [[0.0; 12], [1.0; 12]].concat();
            let nurb = NurbCurve::new(net, 11, knots).unwrap();
            Curve::from(BSplineCurve::from_nurb(nurb, 11, false))
        };
        let behind = profile(&|i| -2.0 + 0.3 * det::sin(1.3 * i));
        let ahead = profile(&|i| 2.0 - 0.3 * det::sin(1.3 * i));
        let across = profile(&|i| -1.0 + 2.0 * i / 11.0 + 0.3 * det::sin(1.3 * i));
        let last = (0..12).fold(f64::NEG_INFINITY, |m, i| {
            m.max(-2.0 + 0.3 * det::sin(1.3 * f64::from(i)))
        });
        let touching = profile(&|i| -2.0 + 0.3 * det::sin(1.3 * i) - last);
        let zero = EFF_ZERO * (1.0 + 4.0);
        let grazing = profile(&|i| -2.0 + 0.3 * det::sin(1.3 * i) - last + zero);
        let ending = profile(&|i| (-2.0 + 0.3 * det::sin(1.3 * i)) * (11.0 - i) / 11.0);
        let mut wrong = Vec::new();
        for (name, gen, want) in [
            ("behind", &behind, -1.0),
            ("ahead", &ahead, 1.0),
            ("across", &across, 1.0),
            ("touching", &touching, -1.0),
            ("grazing", &grazing, -1.0),
            ("ending on the axis", &ending, -1.0),
        ] {
            match side(gen) {
                Ok(got) if got == want => {}
                got => wrong.push(format!("{name}: side {got:?}, not {want}")),
            }
        }
        for weight in [-0.5, 0.0] {
            let net = vec![
                CPoint::new(-1.0, 0.0, 0.0, NOW),
                CPoint::new(-2.0 * weight, 0.0, weight, weight),
                CPoint::new(-1.0, 0.0, 2.0, NOW),
            ];
            let nurb = NurbCurve::new(net, 2, vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0]).unwrap();
            let gen = Curve::from(BSplineCurve::from_nurb(nurb, 2, false));
            let got = side(&gen);
            if got.as_ref().ok() != Some(&1.0) {
                wrong.push(format!("middle weight {weight}: side {got:?}, not 1"));
            }
        }
        for (name, gen) in [("behind", &behind), ("ahead", &ahead)] {
            for swap in [false, true] {
                let domain = Extent2d::from_bounds(0.0, 0.0, 360.0, 1.0);
                let mut s = SurfOfRevolution::new(
                    &k,
                    gen.clone(),
                    Vec3::ZERO,
                    Vec3::X,
                    Vec3::Y,
                    domain,
                    swap,
                )
                .unwrap();
                s.make_nurb(&k).unwrap();
                let surface = Surface::from(s.clone());
                for d in [0.1, -0.1] {
                    match surface.create_offset_surface(&k, d, 1e-6) {
                        Ok(Some(off)) => {
                            let e = distance_to_the_offset_profile(&s, &off, d, 0.02, 0.98);
                            if e.is_nan() || e > 1e-6 {
                                wrong.push(format!("{name}, swapped {swap}, by {d}: {e:.3e} off"));
                            }
                        }
                        Ok(None) => {
                            wrong.push(format!("{name}, swapped {swap}, by {d}: no offset"));
                        }
                        Err(e) => wrong.push(format!("{name}, swapped {swap}, by {d}: {e}")),
                    }
                }
            }
        }
        // `d` away from the axis, unswapped: towards it by no more than leaves room to it
        for (name, gen, by) in [
            ("touching", &touching, &[0.1, -1e-3][..]),
            ("grazing", &grazing, &[0.1, -1e-3][..]),
            ("ending on the axis", &ending, &[0.1][..]),
        ] {
            for swap in [false, true] {
                let domain = Extent2d::from_bounds(0.0, 0.0, 360.0, 1.0);
                let mut s = SurfOfRevolution::new(
                    &k,
                    gen.clone(),
                    Vec3::ZERO,
                    Vec3::X,
                    Vec3::Y,
                    domain,
                    swap,
                )
                .unwrap();
                s.make_nurb(&k).unwrap();
                let surface = Surface::from(s.clone());
                for &away in by {
                    let d = if swap { -away } else { away };
                    match surface.create_offset_surface(&k, d, 1e-6) {
                        Ok(Some(off)) => {
                            let e = distance_to_the_offset_profile(&s, &off, d, 0.02, 0.98);
                            if e.is_nan() || e > 1e-6 {
                                wrong.push(format!("{name}, swapped {swap}, by {d}: {e:.3e} off"));
                            }
                        }
                        Ok(None) => {
                            wrong.push(format!("{name}, swapped {swap}, by {d}: no offset"));
                        }
                        Err(e) => wrong.push(format!("{name}, swapped {swap}, by {d}: {e}")),
                    }
                }
            }
        }
        assert!(wrong.is_empty(), "{}:\n{}", wrong.len(), wrong.join("\n"));
    }

    /// solidcraft#42740: the cubic profile `x = (-1, 0.328667, 0.328667, -1)`,
    /// `z = (0, 4/3, 8/3, 4)` lies behind the axis, 3.5e-3 from it at its middle. Elevated to
    /// degree 11, its controls run from -1 to 0.0871, across the axis. Its side is still -1, and
    /// an offset away from the axis stays on the profile's side of the axis.
    #[test]
    fn a_degree_11_profile_behind_the_axis_with_controls_across_it_offsets_on_its_side() {
        let k = k();
        let cubic = NurbCurve::new(
            vec![
                CPoint::new(-1.0, 0.0, 0.0, NOW),
                CPoint::new(0.328667, 0.0, 4.0 / 3.0, NOW),
                CPoint::new(0.328667, 0.0, 8.0 / 3.0, NOW),
                CPoint::new(-1.0, 0.0, 4.0, NOW),
            ],
            3,
            vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
        )
        .unwrap();
        let elevated = cubic.elevate_degree(8).unwrap();
        let gen = Curve::from(BSplineCurve::from_nurb(elevated, 11, false));
        assert_eq!(
            super::super::p2::generator_side(&k, &gen, Vec3::ZERO, Vec3::X).unwrap(),
            -1.0
        );
        let domain = Extent2d::from_bounds(0.0, 0.0, 360.0, 1.0);
        for swap in [false, true] {
            let mut s =
                SurfOfRevolution::new(&k, gen.clone(), Vec3::ZERO, Vec3::X, Vec3::Y, domain, swap)
                    .unwrap();
            s.make_nurb(&k).unwrap();
            let surface = Surface::from(s.clone());
            let d = if swap { -0.1 } else { 0.1 };
            let off = surface
                .create_offset_surface(&k, d, 1e-6)
                .unwrap()
                .expect("an offset away from the axis");
            let error = distance_to_the_offset_profile(&s, &off, d, 0.02, 0.98);
            assert!(error <= 1e-6, "swap {swap}: {error:.3e} off");
        }
    }

    /// A profile a hair off the X axis's half plane is measured from itself too: the line from
    /// `(1, 1e-6, 0)` to `(1, 1e-6, 1)` about z, the placement's X axis `(1, 0, 0)`, a whole
    /// turn. Its circle's point is 1e-6 rad round from X, an angle below `EFF_ZERO_DEG` but a
    /// chord of 1e-6 at radius 1, a million times the rounding of its coordinates. Kept for its
    /// small angle, the circle left the NURB 1e-6 off the formula and the check refused it.
    #[test]
    fn a_profile_a_hair_off_the_x_axis_is_measured_from_itself() {
        let k = k();
        let mut l = Line::from_points(Vec3::new(1.0, 1e-6, 0.0), Vec3::new(1.0, 1e-6, 1.0), 3);
        l.make_nurb().unwrap();
        let domain = Extent2d::from_bounds(0.0, 0.0, 360.0, 1.0);
        let mut s = SurfOfRevolution::new(
            &k,
            Curve::from(l),
            Vec3::ZERO,
            Vec3::X,
            Vec3::Y,
            domain,
            false,
        )
        .unwrap();
        s.make_nurb(&k).unwrap();
        assert_converts("a line 1e-6 off the X axis's half plane", s);
    }

    /// A circle kept is judged at the widest circle of the surface, not at its own: a cubic
    /// in the xz plane from `(1e-4, 0, 0)` out to `(3, 0, 2)` on the knots `[0, 1]`, about z,
    /// its placement's X axis 1e-8 rad round from the profile. The converter's circle is
    /// the start's, 1e-4 in radius, where the angle makes a chord of 1e-12, within the
    /// rounding there; kept, it left the far end 3e-8 off the formula and the check refused it.
    #[test]
    fn a_kept_circle_is_judged_at_the_widest_radius() {
        let k = k();
        let pts = [
            [1e-4, 0.0, 0.0],
            [1.0, 0.0, 0.5],
            [2.5, 0.0, 1.2],
            [3.0, 0.0, 2.0],
        ];
        let x = Vec3::new(det::cos(1e-8), det::sin(1e-8), 0.0);
        let domain = Extent2d::from_bounds(0.0, 0.0, 360.0, 1.0);
        let mut s = SurfOfRevolution::new(
            &k,
            cubic(&pts, 0.0, 1.0),
            Vec3::ZERO,
            x,
            Vec3::Z.cross(x),
            domain,
            false,
        )
        .unwrap();
        s.make_nurb(&k).unwrap();
        assert!((polar_radius(&s) - 1e-4).abs() <= 1e-12);
        assert_converts("a start 1e-4 off the axis, X 1e-8 off the profile", s);
    }

    /// A circle whose point is off the X axis by no more than the rounding of its coordinates
    /// is kept bit for bit: a cubic in a plane through the axis, `(1e-13, 0)` to `(3, 2)` in
    /// radius and height, about the z axis through `(1000, -1000, 1000)`. The direction from
    /// the axis to the converter's circle point there is that rounding, so turning the circle
    /// by it moves the converter by noise (the NURB 7.3e-13 off its formula against 5.3e-13).
    #[test]
    fn a_circle_off_its_x_axis_by_its_rounding_is_kept() {
        let k = k();
        let o = Vec3::new(1000.0, -1000.0, 1000.0);
        let pts: Vec<[f64; 3]> = [(1e-13, 0.0), (1.0, 0.5), (2.5, 1.2), (3.0, 2.0)]
            .iter()
            .map(|&(r, h)| [o.x + r, o.y, o.z + h])
            .collect();
        let domain = Extent2d::from_bounds(0.0, 0.0, 360.0, 1.0);
        let mut s = SurfOfRevolution::new(
            &k,
            cubic(&pts, 0.0, 1.0),
            o,
            Vec3::X,
            Vec3::Y,
            domain,
            false,
        )
        .unwrap();
        s.make_nurb(&k).unwrap();
        let Some(CurveKind::Ellipse(e)) = s.polar_curve.as_ref().map(Curve::kind) else {
            panic!("the polar curve is a circle");
        };
        assert_eq!(e.position().x_axis(), Vec3::X);
        assert!(off_the_formula(&k, &s) <= 1.0);
    }

    /// A trim that leaves the far side of a profile across the axis moves the NURB's start to
    /// the other side: the sweep interval stays the whole turn it was, `[0, 360]`, and the
    /// angles stay measured from the profile. (It became `[180, 540]`, the angles of the old
    /// start.)
    #[test]
    fn a_trim_past_the_axis_keeps_the_sweep() {
        let k = k();
        let mut s = SurfOfRevolution::create_canonical(
            &k,
            slanted_line(-3.0, 1.0),
            Vec3::ZERO,
            Vec3::Z,
            false,
        )
        .unwrap();
        let whole = s.base().natural_uv_domain();
        // the profile from parameter 0: the side the placement faces
        let cut = whole.evaluate(0.0, 0.75);
        s.trim_with_domain(
            &k,
            &Extent2d::from_bounds(whole.min().x, cut.y, whole.max().x, whole.max().y),
        )
        .unwrap();
        let sweep = s.step_uv_domain().u_interval();
        assert!(
            sweep.min().abs() <= 1e-11 && (sweep.max() - 360.0).abs() <= 1e-11,
            "{sweep:?}"
        );
        assert_converts("the near side", s);
    }

    /// A line parallel to the axis, `(2, 0, 0) + s (0, 0, 1)` (a cylinder of radius 2),
    /// never crosses it: the frame from its origin (WR-738) and upstream's (from the
    /// line's point at 45% of its interval, its start being within 1° of the axis
    /// direction) agree, X = (1, 0, 0), and `(2, 0, 1)` is `(0, 1)`, `(0, -2, 5)` is
    /// `(270, 5)`.
    #[test]
    fn unbounded_line_parallel_to_the_axis_inverts_either_way() {
        let (k, s) = unbounded_line_revolution(Vec3::new(2.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 1.0));
        assert_eq!(s.position().x_axis(), Vec3::new(1.0, 0.0, 0.0));
        assert_inverts(&k, &s, Vec3::new(2.0, 0.0, 1.0), Point2::new(0.0, 1.0));
        assert_inverts(&k, &s, Vec3::new(0.0, -2.0, 5.0), Point2::new(270.0, 5.0));
    }

    /// tangency-labs/solidcore#2628 item 7: a profile that crosses the axis lies on
    /// both sides of it, so a point's circle about the axis meets the generator's
    /// plane in two points, one on each half plane, and `STEPInversion` must solve
    /// both. The profile `λ(s) = (1, 0, 0) + s (1, 0, 1)` crosses at `s = -1`;
    /// `λ(-3) = (-2, 0, -3)` lies on the profile itself, `(u, v) = (0, -3)` (`u = 0` is
    /// the profile, ISO 10303-42), turned by 90° about Z it is `(0, -2, -3) = (90, -3)`,
    /// and `λ(1) = (2, 0, 1) = (0, 1)` lies on the other side of the axis. All of them
    /// invert (WR-738), whichever way the frame faces: the frame from the profile's
    /// origin (X = (1, 0, 0)) and upstream's from its start (X = (-1, 0, 0)). Upstream
    /// turns a point onto its frame's +X half plane only, so its frame inverts the side
    /// it faces, `(-2, 0, -3)` and `(0, -2, -3)`, and refuses `(2, 0, 1)` (`SM_ERR`).
    #[test]
    fn profile_crossing_the_axis_inverts_on_both_sides() {
        let (point, vector) = (Vec3::new(1.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 1.0));
        let points = [
            (Vec3::new(-2.0, 0.0, -3.0), Point2::new(0.0, -3.0)),
            (Vec3::new(0.0, -2.0, -3.0), Point2::new(90.0, -3.0)),
            (Vec3::new(2.0, 0.0, 1.0), Point2::new(0.0, 1.0)),
            (Vec3::new(0.0, 2.0, 1.0), Point2::new(90.0, 1.0)),
        ];

        let (k, origin_frame) = unbounded_line_revolution(point, vector);
        assert_eq!(origin_frame.position().x_axis(), Vec3::X);
        let line = Curve::from(Line::create_canonical(point, vector));
        let domain = Extent2d::from_bounds(0.0, -INFINITE_PARAMETER, 360.0, INFINITE_PARAMETER);
        let mut start_frame =
            SurfOfRevolution::new(&k, line, Vec3::ZERO, -Vec3::X, -Vec3::Y, domain, false).unwrap();
        start_frame.make_nurb(&k).unwrap();
        for s in [&origin_frame, &start_frame] {
            for (p, uv) in points {
                assert_inverts(&k, s, p, uv);
            }
        }
    }

    /// tangency-labs/solidcore#2628 item 8: the segment `λ(s) = s (1, 0, 1)` on
    /// `[-9, 11]` has its point at parameter 0 and the one at 45 % of its interval
    /// (`-9 + 0.45 * 20 = 0`) both at the origin, on the axis. The frame is taken from
    /// the interval's start before the 45 % point: `λ(-9) = (-9, 0, -9)`,
    /// X = (-1, 0, 0), as upstream's, and `λ(-5) = (-5, 0, -5)` is `(0, -5)`; with the
    /// two-sided inversion `λ(5) = (5, 0, 5)`, across the axis, is `(0, 5)`.
    #[test]
    fn frame_from_the_interval_start_when_the_origin_is_on_the_axis() {
        let k = k();
        let line = Line::bounded(
            Vec3::ZERO,
            Vec3::new(1.0, 0.0, 1.0),
            &Extent1d::from_min_max(-9.0, 11.0),
            &BoundedLineOptions {
                scale: 2.0_f64.sqrt(),
                ..BoundedLineOptions::default()
            },
        );
        let s =
            SurfOfRevolution::create_canonical(&k, Curve::from(line), Vec3::ZERO, Vec3::Z, false)
                .unwrap();
        assert_eq!(s.position().x_axis(), -Vec3::X);
        assert_inverts(&k, &s, Vec3::new(-5.0, 0.0, -5.0), Point2::new(0.0, -5.0));
        // the other side of the axis (item 7)
        assert_inverts(&k, &s, Vec3::new(5.0, 0.0, 5.0), Point2::new(0.0, 5.0));
    }

    /// tangency-labs/solidcore#2628 item 9: whether the frame's reference point is on
    /// the axis is decided by its distance from the axis. The profile's origin
    /// `λ(0) = (1, 0, 1000)` of `(1, 0, 1000) + s (1, 0, 1)` is one unit from the axis,
    /// but its direction from the axis point is within 1° of the axis (0.057°), the
    /// test upstream applies. It is not on the axis, and the frame faces it:
    /// X = (1, 0, 0), and `λ(1) = (2, 0, 1001)` is `(0, 1)`. Upstream's test takes the
    /// 45 % point instead, past the crossing: X = (-1, 0, 0).
    #[test]
    fn frame_point_on_the_axis_by_its_distance() {
        let (point, vector) = (Vec3::new(1.0, 0.0, 1000.0), Vec3::new(1.0, 0.0, 1.0));
        let (k, s) = unbounded_line_revolution(point, vector);
        assert_eq!(s.position().x_axis(), Vec3::X);
        assert_inverts(&k, &s, Vec3::new(2.0, 0.0, 1001.0), Point2::new(0.0, 1.0));
    }

    /// A bounded profile whose interval starts at its parameter origin keeps
    /// upstream's frame, from its start `(2, 0, 0)`: the cubic of `TestSmGeneral.cpp`
    /// (interval [0, 1]) and the cone's segment.
    #[test]
    fn bounded_profile_frame_is_upstreams() {
        let a =
            SurfOfRevolution::create_canonical(&k(), bezier(), Vec3::ZERO, Vec3::Z, false).unwrap();
        for s in [&a, &cone()] {
            assert_eq!(s.position().origin(), Vec3::ZERO);
            assert_eq!(s.position().x_axis(), Vec3::X);
            assert_eq!(s.position().y_axis(), Vec3::Y);
            assert_eq!(s.position().z_axis(), Vec3::Z);
        }
    }

    #[test]
    fn start_plane_of_an_axis_point_has_two_angles() {
        let s = cone();
        let r = s
            .transform_point_to_start_plane(Vec3::new(0.0, 0.0, 1.0), 1e-6, false)
            .unwrap();
        assert_eq!(r.angles_deg.len(), 2);
    }

    #[test]
    fn iso_circles_of_a_revolved_surface() {
        let k = k();
        let s =
            SurfOfRevolution::create_canonical(&k, bezier(), Vec3::ZERO, Vec3::Z, false).unwrap();
        let r = test_for_iso_circles(&k, s.base(), SurfParamType::V, 1e-6, 1e-6).unwrap();
        assert!(r.found_circles && r.parallel_planes && r.coaxial_centers);
        assert!(!r.same_plane);
        assert!(r.radius.is_some() && r.reference_frame.is_some());
        // the generator direction is not circular
        let g = test_for_iso_circles(&k, s.base(), SurfParamType::U, 1e-6, 1e-6).unwrap();
        assert!(!g.found_circles);
    }

    /// WR-743 with a small `tolerance_scale`: a cylinder 2e-12 high at z = 4 has parallel circle planes
    /// further apart than `tol_3d` (1e-13) but within the coordinate-scaled tolerance
    /// `intersect_two_planes` judges coincidence by. They are two planes with no common line, so
    /// there is no common axis (it stayed true, with no line written).
    #[test]
    fn near_parallel_planes_beyond_tol_3d_are_not_coincident_by_the_helper_tolerance() {
        let k = k();
        let mut l = Line::from_points(
            Vec3::new(1.0, 0.0, 4.0),
            Vec3::new(1.0, 0.0, 4.0 + 2e-12),
            3,
        );
        l.make_nurb().unwrap();
        let s = SurfOfRevolution::create_canonical(&k, Curve::from(l), Vec3::ZERO, Vec3::Z, false)
            .unwrap();
        let r = test_for_iso_circles(&k, s.base(), SurfParamType::V, 1e-13, 1e-9).unwrap();
        assert!(r.found_circles && r.parallel_planes);
        assert!(!r.common_axis);
        assert!(r.common_line_point.is_none());
    }

    /// WR-743: iso circles in `z = 0` (first), in `y = 0` (its plane meets the first
    /// along the X axis, which is saved as the common line), and then, last, in `z = 5`,
    /// parallel to the first plane and not coincident with it. That plane has no common
    /// line with the others, so there is no common axis (it stayed true: the comparison
    /// used the stale line of the last `Line` answer, the saved one). The surface is
    /// degree 1 in `v` with doubled interior knots, three constant pieces.
    #[test]
    fn a_later_parallel_non_coincident_plane_has_no_common_axis() {
        use crate::nurbs::srf_basic::Surface as NurbSurface;
        let k = k();
        let w = std::f64::consts::FRAC_1_SQRT_2;
        // quarter circle of radius 1 about (0, 0, z) in the plane `z = z0`, or in `y = 0`
        let arc = |plane_y0: bool, z0: f64| {
            let q = |x: f64, y: f64| {
                let (y, z) = if plane_y0 { (0.0, y) } else { (y, z0) };
                CPoint::new(x, y, z, 1.0)
            };
            [
                q(1.0, 0.0),
                CPoint::new(
                    w,
                    if plane_y0 { 0.0 } else { w },
                    if plane_y0 { w } else { z0 * w },
                    w,
                ),
                q(0.0, 1.0),
            ]
        };
        let pieces = [arc(false, 0.0), arc(true, 0.0), arc(false, 5.0)];
        let net: Vec<Vec<CPoint>> = (0..3)
            .map(|i| pieces.iter().flat_map(|a| [a[i], a[i]]).collect())
            .collect();
        let nurb = NurbSurface::new(
            net,
            2,
            1,
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            vec![0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 3.0, 3.0],
        )
        .unwrap();
        let s = BSplineSurface::from_nurb(nurb, false);
        let r = test_for_iso_circles(&k, &s, SurfParamType::V, 1e-9, 1e-9).unwrap();
        assert!(r.found_circles);
        assert!(!r.common_axis);
    }

    /// solidcraft#32292: a small cylinder far from the origin whose STEP sweep domain is
    /// adjusted to an interval differing from 360 degrees only by coordinate rounding
    /// (so its rebuilt NURB is a closed whole turn) keeps the closed whole turn on both
    /// `anal_uv_domain` and `polar_curve`, passing `surface_assert_valid`, while a genuinely
    /// partial sweep stays open.
    #[test]
    fn issue_32292_far_cylinder_adjust_step_uv_domain_short_by_rounding_stays_valid() {
        use crate::geom::assert_array::{AssertArray, ObjectKey};
        use crate::surface::cone::Cone;
        use crate::surface::surface::Surface;

        let k = k();
        let origin = Point3::new(100_000.0, -200_000.0, 50_000.0);
        let mut placement = Axis2Placement::default();
        placement.set_canonical(origin, Vec3::X, Vec3::Y).unwrap();

        for radius in [0.15_f64, 0.01] {
            for u_max in [359.999_999_987_709_54, 360.0, 360.0 + 1.0e-10] {
                let mut cone = Cone::create_canonical_cylinder(&k, &placement, radius).unwrap();
                let domain = Extent2d::from_bounds(0.0, 0.05, u_max, 0.30);
                cone.adjust_step_uv_domain(&k, &domain).unwrap();

                let step_u = cone.rev().step_uv_domain().u_interval();
                let polar_u = cone.rev().polar_curve().unwrap().step_interval();
                assert!(
                    step_u.min().abs() < 1e-12 && (step_u.max() - 360.0).abs() < 1e-12,
                    "radius {radius}, u_max {u_max}: step_u=[{}, {}]",
                    step_u.min(),
                    step_u.max()
                );
                assert!(
                    polar_u.min().abs() < 1e-12 && (polar_u.max() - 360.0).abs() < 1e-12,
                    "radius {radius}, u_max {u_max}: polar_u=[{}, {}]",
                    polar_u.min(),
                    polar_u.max()
                );

                let surf = Surface::from(cone);
                let mut report = AssertArray::new();
                let valid = surf
                    .assert_valid(&k, Some(&mut report), 3, ObjectKey(1))
                    .unwrap();
                assert!(valid, "radius {radius}, u_max {u_max}: {report:?}");
            }

            // Negative control: a genuinely partial sweep stays open and valid.
            let mut partial = Cone::create_canonical_cylinder(&k, &placement, radius).unwrap();
            let domain = Extent2d::from_bounds(0.0, 0.05, 359.0, 0.30);
            partial.adjust_step_uv_domain(&k, &domain).unwrap();
            let step_u = partial.rev().step_uv_domain().u_interval();
            assert!(
                step_u.min().abs() < 1e-9 && (step_u.max() - 359.0).abs() < 1e-9,
                "radius {radius}: partial step_u=[{}, {}]",
                step_u.min(),
                step_u.max()
            );
            let surf = Surface::from(partial);
            let mut report = AssertArray::new();
            let valid = surf
                .assert_valid(&k, Some(&mut report), 3, ObjectKey(1))
                .unwrap();
            assert!(valid, "radius {radius} partial: {report:?}");
        }

        // Fallback control: when the measured sweep iso is a whole turn and the
        // sweep endpoints match within coordinate rounding, but the closed 360°
        // interval fails its endpoint check, fall back to main's
        // `circle.set_step_interval(sweep)` instead of keeping the measured interval.
        let fallback = Cone::create_canonical_cylinder(&k, &placement, 0.01).unwrap();
        let mut rev = fallback.rev().clone_exact();
        let mut iso_curve = rev.polar_curve.take().unwrap();
        if let CurveKind::Ellipse(c) = iso_curve.kind_mut() {
            c.set_step_interval(Extent1d::from_min_max(0.0, 360.000_05));
        }
        rev.anal_uv_domain = Extent2d::from_bounds(-0.000_08, 0.05, 360.000_08, 0.30);
        let iso = std::cell::RefCell::new(Some(iso_curve));
        rev.rebuild_polar_converter(&k, &|_, _, _, _| Ok(iso.borrow_mut().take().unwrap()))
            .unwrap();
        let polar_u = rev.polar_curve().unwrap().step_interval();
        assert!(
            (polar_u.min() - (-0.000_08)).abs() < 1e-12
                && (polar_u.max() - 360.000_08).abs() < 1e-12,
            "fallback polar_u=[{}, {}]",
            polar_u.min(),
            polar_u.max()
        );
    }
}

/// WR-743: nearly parallel iso-circle planes (`tilt` = |n1 x n2|) are one plane when every point of
/// each circle is within `tol_3d` of the other circle's plane: that circle's centre offset from the
/// other plane plus its own radius * tilt. Each circle is bounded by its own radius.
fn circles_in_one_plane(
    (o1, n1, r1): (Point3, Vec3, f64),
    (o2, n2, r2): (Point3, Vec3, f64),
    tilt: f64,
    tol_3d: f64,
) -> bool {
    let d = o2 - o1;
    d.dot(n1).abs() + r2 * tilt <= tol_3d && d.dot(n2).abs() + r1 * tilt <= tol_3d
}

#[cfg(test)]
mod circles_in_one_plane_tests {
    use super::*;

    /// Coincident centres, radii 100 and 1, tilt 1e-7, tol 1e-6: the small circle stays within
    /// tol (1e-7) of the large one's plane, the large one reaches 1e-5 from the small one's.
    #[test]
    fn the_larger_circles_extent_also_counts() {
        let o = Point3::ZERO;
        assert!(!circles_in_one_plane(
            (o, Vec3::Z, 100.0),
            (o, Vec3::Z, 1.0),
            1e-7,
            1e-6
        ));
        assert!(circles_in_one_plane(
            (o, Vec3::Z, 1.0),
            (o, Vec3::Z, 1.0),
            1e-7,
            1e-6
        ));
    }
}

/// The rotation a sweep window of `span_deg` degrees makes (#2928): a revolution turns
/// at most once, so a window past a whole turn by no more than the rounding of its
/// ends' angles (`SM_EFF_ZERO` relative to the turn, the scale of its ends, which lie
/// within [-360, 360]) is that whole turn. A STEP window of a whole turn whose ends sit
/// a rounding error either side of ±180° (u -180.0000000000005 to 179.99999999999955)
/// spans 360.00000000000006: built as is, its sweep circle is refused past 360.
/// Any other span is kept, so a window more than a rounding error past a turn is
/// still refused by the circle.
fn sweep_span_deg(span_deg: f64) -> f64 {
    const TURN: f64 = 360.0;
    if span_deg > TURN && span_deg - TURN <= EFF_ZERO * TURN {
        TURN
    } else {
        span_deg
    }
}
