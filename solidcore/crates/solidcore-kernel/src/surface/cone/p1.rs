//! `SmCone` / `SmCylinder`, part 1: the cone object ([`Cone`], a surface of revolution
//! of a line) with its constructors, `CreateCanonical`, equality, the iso-parametric
//! curves (lines and circles), the STEP / NURB parameter conversions, NURB and STEP
//! evaluation, the apex and height queries, STEP inversion, transform and database
//! input, and the curve coincidence test of the cone intersector
//! ([`total_coincidence_checker`]).
//!
//! Upstream: `source/SMLib/src/SmCone.cpp`, `source/SMLib/inc/SmCone.h`,
//! `source/SMLib/src/SmCylinder.cpp`, `source/SMLib/inc/SmCylinder.h`.
//!
//! | Rust                                              | Upstream                                         |
//! |---------------------------------------------------|--------------------------------------------------|
//! | [`Cone`]                                          | `SmCone`, `SmCylinder` (with [`Cone::is_cylinder_class`]) |
//! | [`Cone::empty`]                                   | `SmCone()`, `SmCylinder()`                       |
//! | [`Cone::new_unbounded`]                           | `SmCone(Origin, XAxis, YAxis, BotRadius, SemiAngleDeg, bSwapUV, bInsideOut)` |
//! | [`Cone::new_bounded`]                             | `SmCone(Origin, XAxis, YAxis, BotRadius, TopRadius, StartAngle, EndAngle, Height, bSwapUV, bInsideOut, bMakeNurbGenCurve)` |
//! | [`Cone::new_cylinder_unbounded`], [`Cone::new_cylinder_bounded`] | the two `SmCylinder` constructors  |
//! | `Clone`                                           | copy constructors, `Copy` (both classes)         |
//! | `Drop` (implicit)                                 | `~SmCone`, `~SmCylinder`                         |
//! | [`Cone::approx_eq`]                               | `operator==` (both classes)                      |
//! | [`Cone::create_canonical_with_semi_angle`], [`Cone::create_canonical`] | `CreateCanonical` (both overloads) |
//! | [`Cone::create_canonical_cylinder`]               | `SmCylinder::CreateCanonical`                    |
//! | [`Cone::make_nurb`]                               | `SmSurfOfRevolution::MakeNurb` (inherited; its polar converter rebuild calls the cone's iso curves) |
//! | [`Cone::adjust_step_uv_domain`]                   | `AdjustSTEPUVDomain`                             |
//! | [`Cone::apex`], [`Apex`]                          | `GetApex`                                        |
//! | [`Cone::canonical`], [`ConeCanonical`]            | `GetCanonical`                                   |
//! | [`Cone::create_iso_parametric_curve`]             | `CreateIsoParametricCurve`                       |
//! | [`Cone::create_iso_circle_from_point`]            | `CreateIsoCircleFromPoint`                       |
//! | [`Cone::convert_uv_from_step_to_nurbs`], [`Cone::convert_uv_from_nurbs_to_step`] | `ConvertUVFromSTEPToNURBS`, `ConvertUVFromNURBSToSTEP` |
//! | [`Cone::evaluate`], [`Cone::evaluate_point`]      | `Evaluate`, `EvaluatePoint`                      |
//! | [`Cone::evaluate_step`], [`Cone::evaluate_step_point`] | `EvaluateSTEP`, `EvaluateSTEPPoint`         |
//! | [`Cone::height`]                                  | `GetHeight`                                      |
//! | [`Cone::step_linear_param_extent`]                | `GetSTEPLinearParamExtent`                       |
//! | [`Cone::max_analytic_domain`]                     | `GetMaxAnalyticDomain` (both classes)            |
//! | [`Cone::step_inversion`], [`ConeStepInversion`]   | `STEPInversion` (with `SmSurfOfRevolution::STEPInversion`, co-ported) |
//! | [`Cone::step_inversion_unbounded`]                | none (#2578: `STEPInversion` without the domain) |
//! | [`Cone::positive_point`], [`PositivePoint`]       | `GetPositivePoint`                               |
//! | [`Cone::transform`]                               | `Transform`                                      |
//! | [`Cone::read_from_db`]                            | `ReadFromDB` (both classes)                      |
//! | [`Cone::is_kind_of`], [`Cone::type_code`], [`Cone::type_string`], [`Cone::class_string`] | `IsKindOf`, `GetType`, `GetTypeString`, `GetClassString` (`SM_COMMON`, both classes) |
//! | [`Cone::radius`], [`Cone::bot_radius`], [`Cone::top_radius`], [`Cone::bot_height`], [`Cone::top_height`] | `GetRadius`, `GetBotRadius`, `GetTopRadius`, `GetBotHeight`, `GetTopHeight` (inline) |
//! | [`Cone::is_cylinder`], [`Cone::inside_out`], [`Cone::base_radius`], [`Cone::semi_angle_deg`] | `IsCylinder` (both classes), `GetInsideOut` (inline), the members |
//! | [`total_coincidence_checker`], [`Coincidence`]    | `sm_TotalCoincidenceChecker` (static)            |
//!
//! Deviations:
//! - **Derived classes.** `SmCone` derives from `SmSurfOfRevolution`; the base object
//!   is the [`Cone::rev`] field. `SmCylinder` adds no data: it is a [`Cone`] with
//!   [`Cone::is_cylinder_class`] set (its type, `IsCylinder` and
//!   `GetMaxAnalyticDomain` differ). The cone joins
//!   [`crate::surface::surface::SurfaceKind`] with the units porting the remaining
//!   `SmSurfOfRevolution` overrides (`surface.surf_of_revolution_p2`, `_p3`).
//! - **Virtual calls into the cone.** The inherited `MakeNurb` rebuilds the polar
//!   converter through the virtual `CreateIsoParametricCurve`; [`Cone::make_nurb`]
//!   runs it with the cone's override. The unbounded constructor's generator line has
//!   the cone as owner when its interval is adjusted: the line's `MakeNurb` then asks
//!   the cone for its generator-direction NURB interval, which makes the cone's NURB
//!   (`GetOrCreateGwNurbPointer`) and reparameterises the line to it; the constructor
//!   does these steps explicitly.
//! - **Generator.** The cone's generator is always an `SmLine` here (constructors);
//!   `GetApex`, `STEPInversion` and `GetMaxAnalyticDomain` dispatch on the curve kind.
//!   The `SmSurfOfRevolution` constructor runs with a `NULL` generator, so the
//!   generator is never tested for planarity (`m_bPlanarGenerator` stays `TRUE`).
//! - **`SmSurfOfRevolution::STEPInversion`** (unit `surface.surf_of_revolution_p2`) is
//!   co-ported for the planar generator every cone has; its other branch returns
//!   [`SolidError::Unported`].
//! - **Statuses.** Out-params become return values; `SmContext` arguments and the
//!   arguments upstream marks `NotUsed` are dropped. Calls whose status upstream
//!   ignores keep upstream's values, except that [`SolidError::Unported`] always
//!   propagates and a failure whose output upstream would read uninitialised (a failed
//!   point evaluation in `CreateIsoParametricCurve`) is returned. `GetApex` of a cylinder and
//!   `STEPInversion` of a point outside the sweep return `SM_ERR` upstream with their
//!   outputs set (callers use them): here they return the outputs ([`Apex::is_cylinder`],
//!   [`ConeStepInversion::inside`]). `Evaluate` and `EvaluateSTEP` entries upstream
//!   does not write are `0`. `ConvertUVFromSTEPToNURBS` without polar curve (upstream
//!   dereferences `NULL`) is `InvalidInput`. The unbounded constructor propagates an
//!   error from `GetApex` (upstream ignores its status and then reads an
//!   uninitialised `dApexParam`); a cylinder's apex is not an error here.
//!   `GetHeight` ignores point-evaluation errors and retains `Vec3::UNDEF` for an
//!   unwritten point (the initialized default `SmPoint3d`), including zero height
//!   when both conversions fail because the polar curve is missing.
//!   [`Cone::apex`] propagates an error from the generator's STEP inversion of the
//!   apex, whereas `GetPositivePoint` and `STEPInversion` upstream ignore `GetApex`'s
//!   status and still use the apex point it wrote. This differs only for a generator
//!   whose inversion fails (e.g. a `MakeNurb` B-spline generator); no difftest case
//!   reaches it.
//!   `CreateIsoCircleFromPoint` returns the error of `ConvertUVFromSTEPToNURBS`
//!   (upstream ignores it and reads what a failed polar conversion wrote, or an unset
//!   value).
//! - **`CreateIsoCircleFromPoint` (WR-704).** The circle's STEP height is the point's
//!   projection onto the axis clamped to the height interval, with no inversion (the
//!   SolidCraft fork's 1279539). Upstream inverts the point moved onto the cone at that
//!   height, which past an apex end lands on the far nappe and fails.
//! - **Unbounded cones (WR-713).** The unbounded constructor rotates the generator for
//!   every cone that is no cylinder (upstream: for a semi-angle above `SM_EFF_ZERO`
//!   radians only), a cone of negative semi-angle runs from `-SM_INFINITE_PARAMETER` up
//!   to its apex, and an apex beyond `SM_INFINITE_PARAMETER` leaves that end at the
//!   infinite parameter (upstream runs out to it, up to 1e14 radii away). The parameter conversions map an inside-out unbounded cone's height
//!   linearly onto its NURB's reversed interval, as for a bounded cone, where upstream
//!   negates it. Upstream's unbounded cones are then parameterised unlike their NURB.
//!   A semi-angle outside `(-90, 90)` is taken modulo 180 into it (the same tangent and
//!   generator line; upstream kept it, and ran the domain on the nappe without the base
//!   circle); 90 modulo 180 (a plane), non-finite numbers and axes with no frame are
//!   refused.
//! - **`STEPInversion` out of bounds.** Upstream's `const` `STEPInversion` calls
//!   `m_pGenCurve->SetOutOfBoundsEnabled(TRUE)`, changing the generator for good; here
//!   the inversion turns it on in a clone of the generator. Results are the same:
//!   [`Cone::set_out_of_bounds_enabled`] already propagates the flag to the generator.
//! - **ASCII `ReadFromDB`.** A failed numeric extraction leaves the field at its
//!   initial value (`UNDEF_DOUBLE` for the radius and semi-angle); C++11 `>>` stores `0`.
//!   The record then fails anyway: the surface of revolution record that follows
//!   cannot be read from the failed stream.
//! - **`sm_TotalCoincidenceChecker`** returns `FALSE` (`0`, not `SM_SUCCESS`) for two
//!   lines that are not coincident: that is the `SmStatus` 0 error here.
//! - **Unported callees.** `AdjustSTEPUVDomain` past its radius checks calls
//!   `SmSurfOfRevolution::AdjustSTEPUVDomain` (unit `surface.surf_of_revolution_p2`):
//!   [`SolidError::Unported`]. `Transform` finishes in `SmSurfOfRevolution::Transform`
//!   (its polar-converter rebuild given the cone's iso curves, as upstream's virtual
//!   call does) and `ReadFromDB` in [`SurfOfRevolution::read_from_db`].
//! - **NURB.** The queries expect the NURB made ([`Cone::make_nurb`], as the
//!   `CreateCanonical` functions do); upstream's `GetNaturalUVDomain` makes a missing
//!   one through the `const` object. A bare cone's domain is then `[0, 0] x [0, 0]`;
//!   a cone in a [`crate::surface::surface::Surface`] makes it and keeps it there
//!   (`Surface::kind_with_nurb`, `Surface::natural_uv_domain_with_nurb`), as upstream.
//! - **`CreateCanonical` argument handling (`WR-63`).**
//!   [`Cone::create_canonical_with_semi_angle`] with `Some(height)` passes `(inside_out,
//!   false)` for `(inside_out, make_nurb_gen_curve)` to [`Cone::new_bounded`], as the
//!   bounded two-radius overload does; upstream passes `(false, inside_out)`
//!   (`SmCone.cpp:341-348`), dropping an inside-out request. [`Cone::create_canonical`]
//!   with `height <= 0.0` builds the infinite cone of [`Cone::new_unbounded`] with
//!   `top_radius` as the semi-angle in degrees, as upstream (`SmCone.cpp:392-400`, the
//!   header's "0 = make infinite cone").
//! - **Debug code.** The `SM_DEBUG_CODE` checks and drawing are omitted.

use crate::curve::curve::p2::{CIRCLE_TYPE, LINE_TYPE};
use crate::curve::curve::{Curve, CurveKind};
use crate::curve::ellipse::{Ellipse, EllipseOptions};
use crate::curve::line::{BoundedLineOptions, Line};
use crate::error::{
    ignore_status, ignored, Failure, Result, SolidError, SM_ERR, SM_ERR_NULL_POINTER,
};
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::certified::next_up;
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::geom::geom_utility::p1::line_closest_point;
use crate::geom::global_solver::SolverOperation;
use crate::geom::tol::{approx_tol3d, are_same, are_same_to_tol, is_zero};
use crate::geom::vector2d::Point2;
use crate::geom::vector3d::{Point3, Vec3};
use crate::kernel::Kernel;
use crate::math::det;
use crate::math::{
    max3, BIG_DOUBLE, EFF_ZERO, EFF_ZERO_SQRT, INFINITE_PARAMETER, PI, UNDEF_DOUBLE,
};
use crate::nurbs::b_spline_surface::p2::EditNotify;
use crate::nurbs::b_spline_surface::{
    BSplineSurface, BSplineSurfaceForm, IsoCurveOptions, LocationType, SurfParamType,
};
use crate::nurbs::b_spline_surface_n_lib::p2::EvaluateFlags;
use crate::nurbs::cone_section::ConeSection;
use crate::surface::surf_of_revolution::p1::gen_max_analytic_domain;
use crate::surface::surf_of_revolution::{RevolutionIsoCurve, SurfOfRevolution};
use crate::surface::surface::p2::{scale_step_angular_derivatives, CONE_TYPE, CYLINDER_TYPE};
use crate::topology::database_io::{DatabaseReader, FileType};

const OP_CANONICAL: &str = "surface::cone::p1::Cone::create_canonical";
const OP_CYL_CANONICAL: &str = "surface::cone::p1::Cone::create_canonical_cylinder";
const OP_CYL_BOUNDED_CANONICAL: &str = "surface::cone::p1::Cone::create_canonical_bounded_cylinder";
const OP_ADJUST: &str = "surface::cone::p1::Cone::adjust_step_uv_domain";
const OP_ISO: &str = "surface::cone::p1::Cone::create_iso_parametric_curve";
const OP_TO_NURBS: &str = "surface::cone::p1::Cone::convert_uv_from_step_to_nurbs";
const OP_TO_STEP: &str = "surface::cone::p1::Cone::convert_uv_from_nurbs_to_step";
const OP_EVAL: &str = "surface::cone::p1::Cone::evaluate";
const OP_EVAL_STEP: &str = "surface::cone::p1::Cone::evaluate_step";
const OP_GEN: &str = "surface::cone::p1::Cone::gen_curve";
const OP_NEW_UNBOUNDED: &str = "surface::cone::p1::Cone::new_unbounded";
const OP_TRANSFORM: &str = "surface::cone::p1::Cone::transform";

use crate::error::surface::SurfaceFailure;

/// `SM_DEG2RAD(a)` = `a * (SM_PI / 180.0)`.
fn deg2rad(a: f64) -> f64 {
    a * (PI / 180.0)
}

/// The apex of a cone ([`Cone::apex`], `GetApex`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Apex {
    /// The shape is a cylinder (`bIsCylinder`): no apex, `point` is the origin and
    /// `param` is `0` (upstream returns `SM_ERR` with these outputs).
    pub is_cylinder: bool,
    /// The apex point, or the cylinder's origin (`rApexPoint`).
    pub point: Point3,
    /// The STEP (height) parameter of `point` (`dApexParam`).
    pub param: f64,
}

/// The canonical data of a cone ([`Cone::canonical`], `GetCanonical`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ConeCanonical {
    /// The placement: origin on the axis (bottom circle centre), 0 and 90 degree axes.
    pub origin: Axis2Placement,
    /// The radius at the origin (`rdRadius`).
    pub radius: f64,
    /// The semi-angle in degrees (`rdSemiAngleDeg`; `0` for a cylinder).
    pub semi_angle_deg: f64,
    /// The NURB's u is the linear direction (`pOptSwapUV`).
    pub swap_uv: bool,
    /// The NURB's linear direction runs from the top (`pOptInsideOut`).
    pub inside_out: bool,
}

/// A point mirrored through the apex ([`Cone::positive_point`], `GetPositivePoint`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PositivePoint {
    /// The point was on the far side of the apex and has been reflected (the return
    /// value).
    pub negated: bool,
    /// The point, or its reflection through the apex (`rPositivePoint`).
    pub point: Point3,
    /// The apex parameter (`dApexParam`).
    pub apex_param: f64,
}

/// The STEP parameters of a point on the cone ([`Cone::step_inversion`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ConeStepInversion {
    /// STEP parameters: angle in degrees, height (`rdAnalUVParameter`).
    pub uv: Point2,
    /// The point's location (`reLocation`).
    pub location: LocationType,
    /// The angle is inside the sweep (upstream returns `SM_ERR` with these outputs
    /// otherwise).
    pub inside: bool,
}

/// The result of [`total_coincidence_checker`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Coincidence {
    /// The curves coincide (`rbAreCoinc`).
    pub coincident: bool,
    /// Their senses are opposite (`rbReversed`); `None` is `UNSURE`.
    pub reversed: Option<bool>,
}

/// A cone (`SmCone`) or cylinder (`SmCylinder`): the surface of revolution of a line
/// at the semi-angle to the axis, `S(u, v) = O + R(v) (cos u X + sin u Y) + v Z` with
/// `R(v) = base_radius + tan(semi_angle) v`, `u` in degrees and `v` the height along
/// the axis from the origin.
#[derive(Debug, Clone)]
pub struct Cone {
    /// The `SmSurfOfRevolution` base object.
    pub rev: SurfOfRevolution,
    /// `m_dBaseRadius`: the radius at the origin.
    pub(crate) base_radius: f64,
    /// `m_dSemiAngleDeg`: the angle from the axis to the surface, in degrees
    /// (negative when the radius shrinks along the axis).
    pub semi_angle_deg: f64,
    /// `m_bInsideOut`: the NURB's linear direction runs from the top to the bottom.
    pub(crate) inside_out: bool,
    /// The object is an `SmCylinder`.
    pub cylinder: bool,
}

/// Whether an unbounded cone's height maps onto its NURB's linear interval as a bounded
/// cone's does (reversed when inside out) instead of upstream's negation (WR-713, #2313):
/// when inside out and the negated STEP height interval is not the NURB's. An inside-out
/// unbounded cone's NURB runs over the STEP heights reversed, so negation holds only for
/// an interval symmetric about 0 (the infinite cylinder's), where it is kept. Upstream
/// negates every inside-out unbounded height, which names another height on the NURB.
pub(crate) fn unbounded_maps_linearly(
    inside_out: bool,
    step_ivl: &Extent1d,
    nurb_ivl: &Extent1d,
) -> bool {
    inside_out
        && (nurb_ivl.min().to_bits() != (-step_ivl.max()).to_bits()
            || nurb_ivl.max().to_bits() != (-step_ivl.min()).to_bits())
}

/// The cone's `ConvertUVFromNURBSToSTEP` on its base parts (the virtual the
/// inherited `UpdateAnalyticalDomain` calls); see [`Cone::convert_uv_from_nurbs_to_step`].
pub(crate) fn cone_convert_uv_from_nurbs_to_step(
    rev: &SurfOfRevolution,
    inside_out: bool,
    k: &Kernel,
    nurbs_uv: Point2,
) -> Result<Point2> {
    Ok(cone_convert_uv_from_nurbs_to_step_exact(rev, inside_out, k, nurbs_uv)?.0)
}

/// [`cone_convert_uv_from_nurbs_to_step`] with the polar converter's exactness: `false`
/// where the sweep angle is not a closed form's.
pub(crate) fn cone_convert_uv_from_nurbs_to_step_exact(
    rev: &SurfOfRevolution,
    inside_out: bool,
    k: &Kernel,
    nurbs_uv: Point2,
) -> Result<(Point2, bool)> {
    let (sweep, height) = if rev.swap_uv {
        (nurbs_uv.y, nurbs_uv.x)
    } else {
        (nurbs_uv.x, nurbs_uv.y)
    };

    // convert sweep coordinate
    let circle = rev
        .polar_curve()
        .ok_or_else(|| SolidError::surface(OP_TO_STEP, SurfaceFailure::NoPolarConverter))?;
    let (x, exact) = rev.polar.convert_to_polar_parameter(k, circle, sweep)?;
    let y = cone_height_from_nurbs(rev, inside_out, height)?;
    Ok((Point2::new(x, y), exact))
}

/// The affine height map, shared by trimming and the generator check before a shrink.
fn cone_height_from_nurbs(rev: &SurfOfRevolution, inside_out: bool, height: f64) -> Result<f64> {
    let step_ivl = rev.anal_uv_domain.v_interval();
    let nurb_domain = rev.base.natural_uv_domain();
    let nurb_ivl = if rev.swap_uv {
        nurb_domain.u_interval()
    } else {
        nurb_domain.v_interval()
    };
    // WR-713: see `unbounded_maps_linearly`.
    let step_height = if rev.is_bounded()?
        || unbounded_maps_linearly(inside_out, &step_ivl, &nurb_ivl)
    {
        if inside_out {
            step_ivl.min() + ((height - nurb_ivl.max()) / -nurb_ivl.length() * step_ivl.length())
        } else {
            step_ivl.min() + ((height - nurb_ivl.min()) / nurb_ivl.length() * step_ivl.length())
        }
    } else if inside_out {
        -height
    } else {
        height
    };
    Ok(step_height)
}

/// The cone's `CreateIsoParametricCurve` on its base parts (the virtual the
/// inherited NURB rebuild calls).
pub(crate) fn cone_iso_curve(
    rev: &SurfOfRevolution,
    inside_out: bool,
    k: &Kernel,
    surf_param: SurfParamType,
    iso_parameter: f64,
    domain: Option<&Extent2d>,
    uv_iso_curve: bool,
) -> Result<RevolutionIsoCurve> {
    // get the BSplineCurve
    let iso = rev.base.create_iso_parametric_curve(
        k,
        surf_param,
        iso_parameter,
        IsoCurveOptions {
            domain: domain.copied(),
            uv_iso_curve,
        },
    )?;

    // low work - when curve is degenerate don't bother making a circle or line
    if iso.curve.is_degenerate(k, EFF_ZERO, None)? {
        return Ok(RevolutionIsoCurve {
            curve: Curve::from(iso.curve),
            max_gap_3d: iso.max_gap_3d,
            uv_iso_curve: iso.uv_iso_curve,
        });
    }
    let iso_curve = &iso.curve;

    // Step Isoparameter direction
    let step_param = if rev.swap_uv {
        if surf_param == SurfParamType::U {
            SurfParamType::V
        } else {
            SurfParamType::U
        }
    } else {
        surf_param
    };

    // Cone locals
    let cone_origin = rev.position.origin();
    let cone_x_axis = rev.position.x_axis();
    let cone_y_axis = rev.position.y_axis();
    let cone_z_axis = rev.position.z_axis();

    // Nurb Surface size - trimmed to optional domain
    let nurb_domain = rev.base.natural_uv_domain();
    let nurb_span_size = if surf_param == SurfParamType::U {
        let min_y = domain.map_or_else(|| nurb_domain.min().y, |d| d.min().y);
        let max_y = domain.map_or_else(|| nurb_domain.max().y, |d| d.max().y);
        max_y - min_y
    } else {
        let min_x = domain.map_or_else(|| nurb_domain.min().x, |d| d.min().x);
        let max_x = domain.map_or_else(|| nurb_domain.max().x, |d| d.max().x);
        max_x - min_x
    };

    // pIsoCurve Sample Points - watch for reversed linear isoCurves (statuses ignored
    // upstream, whose points would then be uninitialised)
    let nurb_ivl = iso_curve.natural_interval();
    let (min_point, max_point) = if inside_out && step_param == SurfParamType::U {
        let max_point = iso_curve.evaluate_point(nurb_ivl.min())?;
        let min_point = iso_curve.evaluate_point(nurb_ivl.max())?;
        (min_point, max_point)
    } else {
        let min_point = iso_curve.evaluate_point(nurb_ivl.min())?;
        let max_point = iso_curve.evaluate_point(nurb_ivl.max())?;
        (min_point, max_point)
    };
    let mid_point = iso_curve.evaluate_point(nurb_ivl.mid())?;

    let scaled_zero = EFF_ZERO
        * (1.0
            + max3(
                min_point.max_dimension(),
                mid_point.max_dimension(),
                cone_origin.max_dimension(),
            ));

    // branch on direction to make and return a circle or a line
    let curve = if step_param == SurfParamType::V {
        // constant V, varying U is a circle

        // Offset vector = projection of MidPoint onto cone ZAxis (averaged)
        let offset_mid = (mid_point - cone_origin).dot(cone_z_axis);
        let offset_min = (min_point - cone_origin).dot(cone_z_axis);
        let offset_max = (max_point - cone_origin).dot(cone_z_axis);
        let offset = (offset_mid + offset_min + offset_max) / 3.0;

        // Center = O + offset * Z
        let center = cone_origin + offset * cone_z_axis;
        let start_vec = min_point - center;
        let end_vec = max_point - center;

        // Get isoCurve analytic domain (SetMinMax's status is ignored: a reversed
        // pair leaves the "inside out" init)
        let mut anal_interval = Extent1d::new();
        if let Some(_dom) = domain {
            // let Ivl = angles (deg) to min/max points measured in circle coordinate
            // system (statuses ignored upstream; a failed angle is 0)
            let z_axis = cone_z_axis;
            let angle_min_rad =
                ignored(z_axis.ccw_angle_between(cone_x_axis, start_vec))?.unwrap_or(0.0);
            let angle_max_rad =
                ignored(z_axis.ccw_angle_between(cone_x_axis, end_vec))?.unwrap_or(0.0);
            let angle_min_deg = angle_min_rad * 180.0 / PI;
            let mut angle_max_deg = angle_max_rad * 180.0 / PI;
            if angle_max_deg < angle_min_deg
                || (is_zero(angle_max_deg - angle_min_deg) && !is_zero(nurb_span_size))
            {
                angle_max_deg += 360.0;
            }
            let _ = anal_interval.set_min_max(angle_min_deg, angle_max_deg);
        } else {
            // let anlytic interval = cone sweep interval
            let _ =
                anal_interval.set_min_max(rev.anal_uv_domain.min().x, rev.anal_uv_domain.max().x);
        }

        // radius = averaged length of the point to center vectors
        let radius_min = start_vec.length();
        let radius_mid = (mid_point - center).length();
        let radius_max = end_vec.length();
        let radius = (radius_min + radius_mid + radius_max) / 3.0;

        // create the circle using the isoCurve parameterization
        let circle = Ellipse::new_circle(
            k,
            center,
            cone_x_axis,
            cone_y_axis,
            anal_interval,
            radius,
            &EllipseOptions {
                dim: 3,
                nurb: Some(iso_curve),
                inside_out: false,
            },
        )?;
        Curve::from(circle)
    } else {
        // contant U, varying V is a line

        // direction and scale
        let mut line_vec = max_point - min_point;
        let length = line_vec.length();
        if length < scaled_zero {
            return Err(SolidError::surface(
                OP_ISO,
                SurfaceFailure::DegenerateIsoCurve,
            ));
        }
        let scale = length / line_vec.dot(cone_z_axis);
        line_vec /= length;

        // Get isoCurve analytic domain (SetMinMax's status is ignored)
        let mut anal_interval = Extent1d::new();
        if domain.is_none() {
            // let anlytic interval = cone linear interval
            let _ =
                anal_interval.set_min_max(rev.anal_uv_domain.min().y, rev.anal_uv_domain.max().y);
        } else {
            // let Ivl = heights to min/max points
            let min_height = (min_point - cone_origin).dot(cone_z_axis);
            let max_height = (max_point - cone_origin).dot(cone_z_axis);
            let _ = anal_interval.set_min_max(min_height, max_height);
        }

        // pick StartPoint to set IsoCurveMinPoint = StartPoint + sAnalIvl.GetMin() * dScale * dVec
        let start_point = min_point - scale * anal_interval.min() * line_vec;

        // allocate the line - with analytic domain
        let mut line = Line::bounded(
            start_point,
            line_vec,
            &anal_interval,
            &BoundedLineOptions {
                scale,
                dim: 3,
                nurb: Some(iso_curve),
                inside_out,
            },
        );

        // set pLine Nurb domain (status ignored)
        ignore_status(line.edit_parameterization(&nurb_ivl))?;
        Curve::from(line)
    };
    Ok(RevolutionIsoCurve {
        curve,
        max_gap_3d: iso.max_gap_3d,
        uv_iso_curve: iso.uv_iso_curve,
    })
}

impl Cone {
    /// `SmCone_TYPE` (`SURF_BASE_TYPE + 12`).
    pub const TYPE: i64 = CONE_TYPE;
    /// `SmCylinder_TYPE` (`SURF_BASE_TYPE + 13`).
    pub const CYLINDER_TYPE: i64 = CYLINDER_TYPE;

    // ---- construction ---------------------------------------------------------------

    /// The empty cone (or cylinder) `ReadFromDB` fills (`SmCone()`, `SmCylinder()`):
    /// the empty surface of revolution, undefined radius and semi-angle.
    #[must_use]
    pub fn empty(cylinder: bool) -> Self {
        Self {
            rev: SurfOfRevolution::empty(),
            base_radius: UNDEF_DOUBLE,
            semi_angle_deg: UNDEF_DOUBLE,
            inside_out: false,
            cylinder,
        }
    }

    /// The canonical placement of `origin` and the axes taken as directions: their own
    /// when `SetCanonical` makes a frame of them, else theirs scaled by their largest
    /// coordinate (a tiny axis such as `(0, -1e-300, 0)` is a direction its unit length
    /// underflows, a huge one such as `(0, -1e300, 1)` one its length overflows);
    /// `None` when a direction is zero or not finite (the inputs define no frame; a `Y`
    /// parallel to `X` takes `SetCanonical`'s perpendicular).
    ///
    /// (WR-713: upstream's `SetCanonical` status is ignored, so axes it refuses left a
    /// placement that is no frame (a zero axis becomes `Z`, a tiny one stays tiny) and a
    /// cone whose STEP form, generator and NURB disagree.)
    fn canonical_frame(origin: Point3, x_axis: Vec3, y_axis: Vec3) -> Option<Axis2Placement> {
        // `SetCanonical` can succeed without a frame: an axis whose squared length
        // overflows (a coordinate of 1e300) unitizes to zero
        let unit = |a: Vec3| {
            a.x.is_finite()
                && a.y.is_finite()
                && a.z.is_finite()
                && (a.dot(a) - 1.0).abs() <= EFF_ZERO
        };
        let framed = |f: &Axis2Placement| {
            unit(f.x_axis()) && unit(f.y_axis()) && f.x_axis().dot(f.y_axis()).abs() <= EFF_ZERO
        };
        let mut frame = Axis2Placement::IDENTITY;
        if frame.set_canonical(origin, x_axis, y_axis).is_ok() && framed(&frame) {
            return Some(frame);
        }
        let dir = |a: Vec3| {
            let m = a.x.abs().max(a.y.abs()).max(a.z.abs());
            (m > 0.0 && m.is_finite()).then(|| a * (1.0 / m))
        };
        let (x, y) = (dir(x_axis)?, dir(y_axis)?);
        let mut frame = Axis2Placement::IDENTITY;
        frame.set_canonical(origin, x, y).ok()?;
        framed(&frame).then_some(frame)
    }

    /// The `SmSurfOfRevolution(NULL, origin, x, y, domain, swap_uv)` base object.
    fn rev_base(
        origin: Point3,
        x_axis: Vec3,
        y_axis: Vec3,
        domain: Extent2d,
        swap_uv: bool,
    ) -> SurfOfRevolution {
        let mut rev = SurfOfRevolution::empty();
        rev.planar_generator = true;
        rev.position = Self::canonical_frame(origin, x_axis, y_axis)
            .unwrap_or_else(|| Axis2Placement::new(origin, x_axis, y_axis));
        rev.anal_uv_domain = domain;
        rev.swap_uv = swap_uv;

        // set form factor
        rev.base
            .set_b_spline_surface_form(BSplineSurfaceForm::SurfOfRevolution);
        rev
    }

    /// The infinitely long cone with radius `base_radius` at `origin` and semi-angle
    /// `semi_angle_deg` (protected constructor `SmCone(Origin, XAxis, YAxis,
    /// BotRadius, SemiAngleDeg, bSwapUV, bInsideOut)`), without NURB: angles `[0,
    /// 360]` by heights `[apex, SM_INFINITE_PARAMETER]` (`[-SM_INFINITE_PARAMETER,
    /// apex]` for a negative semi-angle, `[-SM_INFINITE_PARAMETER,
    /// SM_INFINITE_PARAMETER]` for a cylinder; an apex beyond `SM_INFINITE_PARAMETER`
    /// leaves that end there). With `X`, `Y` the axes of the canonical
    /// placement made from `x_axis`, `y_axis`, the generator line starts at `origin +
    /// base_radius X`, along `X x Y` rotated about `Y` by the semi-angle, with speed
    /// `1 / cos(semi_angle)` so that its parameter is the height. Adjusting a cone's
    /// line to its apex makes the cone's NURB (see the module notes).
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] for inputs that define no cone: axes with no
    /// canonical frame (a zero or non-finite axis; tiny axes are directions, and a `Y`
    /// parallel to `X` takes a perpendicular, as `SetCanonical` does), a
    /// semi-angle of 90 degrees modulo 180 (a plane) or not finite, a non-finite origin or
    /// radius. A semi-angle outside `(-90, 90)` is taken modulo 180 into it (the same
    /// cone). Those of
    /// the apex (the generator's inversion), and [`SolidError::Unported`] from the NURB
    /// made for the line's owner.
    pub fn new_unbounded(
        k: &Kernel,
        origin: Point3,
        x_axis: Vec3,
        y_axis: Vec3,
        base_radius: f64,
        semi_angle_deg: f64,
        swap_uv: bool,
        inside_out: bool,
    ) -> Result<Self> {
        // (WR-713: inputs that define no cone are refused: axes with no canonical frame
        // (a zero axis has no direction, so there is no axis `Z`), a semi-angle of
        // 90 degrees modulo 180 (below), and non-finite numbers. Upstream built them, with
        // a placement, generator and NURB that disagree.)
        let finite = origin.x.is_finite()
            && origin.y.is_finite()
            && origin.z.is_finite()
            && base_radius.is_finite();
        if !finite {
            return Err(SolidError::invalid_input(
                OP_NEW_UNBOUNDED,
                "the origin or the base radius is not finite",
            ));
        }
        // (WR-713: `Rad(V) = BaseRadius + tan(SemiAngle) V` and the generator line depend
        // on the semi-angle only through its value modulo 180 degrees: `s` and `s - 180`
        // give the same tangent, and generator directions that are each other's negatives,
        // so the same line. A semi-angle outside (-90, 90) is taken to its representative
        // inside, which the class holds (`m_dSemiAngleDeg` is documented between -90 and
        // 90, its sign the side of the apex). Upstream kept it, so a semi-angle of 120 ran
        // its domain from the apex up, on the nappe that does not hold the base circle.
        // `%` is IEEE `fmod`, exact; the `-+ 180` of a remainder past 90 is exact
        // (Sterbenz). A semi-angle of 90 modulo 180 has no tangent: the generator is
        // perpendicular to the axis and sweeps a plane, every point at height 0, which no
        // height parameterises; NaN and infinities have no remainder. Both are refused.)
        let semi_angle_deg = {
            let r = semi_angle_deg % 180.0;
            if r > 90.0 {
                r - 180.0
            } else if r < -90.0 {
                r + 180.0
            } else {
                r
            }
        };
        if semi_angle_deg.is_nan() || semi_angle_deg.abs() >= 90.0 {
            return Err(SolidError::invalid_input(
                OP_NEW_UNBOUNDED,
                "the semi-angle is 90 degrees modulo 180 (the plane) or not a number",
            ));
        }
        let Some(frame) = Self::canonical_frame(origin, x_axis, y_axis) else {
            return Err(SolidError::invalid_input(
                OP_NEW_UNBOUNDED,
                "the axes define no frame (a zero or non-finite axis)",
            ));
        };
        let mut cone = Self {
            rev: Self::rev_base(origin, x_axis, y_axis, Extent2d::new(), swap_uv),
            base_radius,
            semi_angle_deg,
            inside_out,
            cylinder: false,
        };

        // Create generator curve (SmLine)
        // (WR-713: in the canonical placement the STEP form evaluates in; upstream takes
        // the caller's axes as given, so axes that are not orthonormal gave a generator off
        // the cone, skew to its axis for a non-zero semi-angle.)
        let (x_axis, y_axis) = (frame.x_axis(), frame.y_axis());
        let line_pnt = origin + cone.base_radius * x_axis;
        let z_axis = x_axis.cross(y_axis);
        let mut line_vec = z_axis;
        let angle_rad = deg2rad(cone.semi_angle_deg);
        let scale = 1.0 / det::cos(angle_rad);
        // (WR-713: upstream rotates for a semi-angle above `SM_EFF_ZERO` radians only,
        // leaving the generator of a negative one, and of a positive one below that
        // (`5.7e-11` degrees) that is no cylinder (`SM_IS_ZERO` of the degrees), parallel
        // to the axis: off the cone by `v tan(semi)`, up to 1e-6 at the infinite end. The
        // generator follows the cone whenever it is one, the cone's own cylinder test.)
        // (WR-713: the direction rotates as a vector; upstream rotates the point `origin +
        // Z scale` about the axis through `origin` and subtracts `origin` again, which for
        // an origin far from 0 cancels to its rounding: 1e-11 radians at 1e5, 1e-5 off at
        // the infinite end)
        if !is_zero(cone.semi_angle_deg) {
            let mut rf = Axis2Placement::IDENTITY; // m_vPosition leads to bug
            rf.rotate_about_axis(angle_rad, y_axis);
            line_vec = rf.transform_vector(z_axis * scale);
        }
        // unitize LineVec (status ignored)
        let line_vec = line_vec.unitize_or_z();

        // init domain to +/- infinity for cylinders - cones will be adjusted
        let _ = cone.rev.anal_uv_domain.set_min_max_coords(
            0.0,
            -INFINITE_PARAMETER,
            360.0,
            INFINITE_PARAMETER,
        );

        // build generator curve
        let line = Line::bounded(
            line_pnt,
            line_vec,
            &cone.rev.anal_uv_domain.v_interval(),
            &BoundedLineOptions {
                scale,
                dim: 3,
                nurb: None,
                inside_out,
            },
        );
        cone.rev.gen_curve = Some(Curve::from(line));

        // The parameterization of the generator is now the height from the origin.
        // (status ignored)
        let apex = cone.apex(k)?;

        // infinite cylinders run between +/- infinity
        // infinite cones     run between apex and +infinity
        // (WR-713: a negative semi-angle's cone runs from -infinity up to its apex. An
        // apex beyond SM_INFINITE_PARAMETER (a semi-angle below about `r0 / 1234567`
        // radians) leaves that end at the infinite parameter, as a cylinder's: upstream ran such a
        // cone out to its apex, up to 1e14 radii away, and its NURB's linear map then
        // rounded every height near the base circle by up to 1e-3 of a radius.)
        if !apex.is_cylinder {
            let (min, max) = if cone.semi_angle_deg < 0.0 {
                (-INFINITE_PARAMETER, apex.param.min(INFINITE_PARAMETER))
            } else {
                (apex.param.max(-INFINITE_PARAMETER), INFINITE_PARAMETER)
            };
            let _ = cone
                .rev
                .anal_uv_domain
                .set_min_max_coords(0.0, min, 360.0, max);
            // adjust generator curve domain
            cone.adjust_gen_line_with_owner(k, &Extent1d::from_min_max(min, max))?;
        }
        Ok(cone)
    }

    /// `SmLine::AdjustSTEPInterval` of the generator line owned by this cone: when the
    /// interval changes, the line's NURB is rebuilt and, its owner being a surface of
    /// revolution, reparameterised to the cone's generator-direction NURB interval
    /// (whose query makes the cone's NURB when missing).
    fn adjust_gen_line_with_owner(&mut self, k: &Kernel, ivl: &Extent1d) -> Result<()> {
        let Some(CurveKind::Line(line)) = self.rev.gen_curve.as_mut().map(Curve::kind_mut) else {
            return Err(Failure::new(
                OP_GEN,
                SurfaceFailure::Defect {
                    why: "the cone's generator is not a line, though its one caller, the cone's \
                          construction, set it to a line just before",
                },
            )
            .with_status(SM_ERR_NULL_POINTER)
            .into_error());
        };
        let dom = line.step_interval();
        if ivl.is_contained_by(&dom, EFF_ZERO) && dom.is_contained_by(ivl, EFF_ZERO) {
            return Ok(());
        }
        let had_nurb = line.base().gw_nurb().is_some();
        line.adjust_step_interval(ivl)?;
        if !had_nurb {
            return Ok(());
        }

        // (SmLine::MakeNurb, owner SmSurfOfRevolution) GetGenDirParamExtent ->
        // GetNaturalUVDomain -> GetOrCreateGwNurbPointer (status ignored)
        if self.rev.base.gw_nurb().is_none() {
            ignore_status(self.make_nurb(k))?;
        }
        let (nurb_ivl, _) = self.rev.gen_dir_param_extent();
        if let Some(CurveKind::Line(line)) = self.rev.gen_curve.as_mut().map(Curve::kind_mut) {
            // (EditParameterization's status ignored)
            ignore_status(line.edit_parameterization(&nurb_ivl))?;
        }
        Ok(())
    }

    /// The bounded cone from the bottom circle of radius `bot_radius` at `origin` to
    /// the top circle of radius `top_radius` at `height` along `X x Y`, over the angles
    /// `[start_angle, end_angle]` (constructor `SmCone(Origin, XAxis, YAxis, BotRadius,
    /// TopRadius, StartAngle, EndAngle, Height, bSwapUV, bInsideOut,
    /// bMakeNurbGenCurve)`), without NURB. The semi-angle is
    /// `atan2(top - bot, height)` in degrees (`0` when the radii agree within
    /// `SM_EFF_ZERO`), stepped up by a few ulps where a top radius of zero would
    /// otherwise come out below zero (tangency-labs/solidcore#3689); the generator line
    /// runs from `origin + bot_radius X` over the heights `[0, height]`.
    #[must_use]
    pub fn new_bounded(
        origin: Point3,
        x_axis: Vec3,
        y_axis: Vec3,
        bot_radius: f64,
        top_radius: f64,
        start_angle: f64,
        end_angle: f64,
        height: f64,
        swap_uv: bool,
        inside_out: bool,
        make_nurb_gen_curve: bool,
    ) -> Self {
        let mut cone = Self {
            rev: Self::rev_base(
                origin,
                x_axis,
                y_axis,
                Extent2d::from_bounds(start_angle, 0.0, end_angle, height),
                swap_uv,
            ),
            base_radius: bot_radius,
            semi_angle_deg: 0.0,
            inside_out,
            cylinder: false,
        };

        // Specify GenCurve type
        cone.rev.make_nurb_gen_curve = make_nurb_gen_curve;

        // modify m_dSemiAngleDeg for nonCylinder shapes
        let radius_diff = top_radius - bot_radius;
        if radius_diff.abs() > EFF_ZERO {
            cone.semi_angle_deg = det::atan2(radius_diff, height) * 180.0 / PI;
            // Not upstream (tangency-labs/solidcore#3689): the radius at the top is
            // `bot + tan(semi-angle) height` (`Self::radius`), the semi-angle kept in
            // degrees, so it carries the angle's rounding times `height / cos^2`. A top on
            // the axis of a nearly flat cone came out below zero (-6.9e-12 for a radius of
            // 100 falling over 0.1), past the cone check's `-EFF_ZERO` (`Bad Cone Radius`).
            // The semi-angle is stepped up to the next doubles, each widening the top,
            // until the radius there is not negative: the nearest representable angle
            // whose cone does not pass its apex. The bottom radius is `bot` exactly, and a
            // top radius above zero has nothing to step for. A few steps cover the
            // rounding of `atan2`, the degrees and `tan`. The stepped angle is kept only
            // where its top radius is the requested one within `EFF_ZERO_SQRT (1 + bot)`,
            // the tolerance within which this module takes two end radii as one
            // (`Cone::rebuild_step_from_nurb_parameters`, WR-385): on a cone so flat that
            // one step of the angle moves the top by more (radius 1e6 falling over 1e-6:
            // one step about 220), no double angle gives the requested top, and the angle
            // is kept as `atan2` gave it, refused as before.
            if top_radius >= 0.0 {
                let rounded = cone.semi_angle_deg;
                for _ in 0..16 {
                    if cone.radius(height) >= 0.0 {
                        break;
                    }
                    cone.semi_angle_deg = next_up(cone.semi_angle_deg);
                }
                let top = cone.radius(height);
                let near = (top - top_radius).abs() <= EFF_ZERO_SQRT * (1.0 + bot_radius.abs());
                if !(top >= 0.0 && near) {
                    cone.semi_angle_deg = rounded;
                }
            }
        }

        // The parameterization of the generator is the height from the origin.
        // (WR-713: in the canonical placement the STEP form evaluates in, when the axes
        // have one; upstream takes the caller's axes as given, so axes that are not
        // orthonormal gave a generator off the cone. Axes with no frame define no cone;
        // this constructor cannot refuse, and keeps upstream's generator for them.)
        let (x_axis, y_axis) = Self::canonical_frame(origin, x_axis, y_axis)
            .map_or((x_axis, y_axis), |f| (f.x_axis(), f.y_axis()));
        let z_axis = x_axis.cross(y_axis).unitize_or_z();
        let line_vec = height * z_axis + (top_radius - bot_radius) * x_axis;
        let length = line_vec.length();
        let line = Line::bounded(
            origin + bot_radius * x_axis,
            line_vec / length,
            &Extent1d::from_min_max(0.0, height),
            &BoundedLineOptions {
                scale: length / height,
                dim: 3,
                nurb: None,
                inside_out,
            },
        );
        cone.rev.gen_curve = Some(Curve::from(line));
        cone
    }

    /// The infinite cylinder of radius `radius` about the axis through `origin`
    /// (protected constructor `SmCylinder(Origin, XAxis, YAxis, Radius, bSwapUV,
    /// bInsideOut)`: [`Self::new_unbounded`] with semi-angle `0`).
    ///
    /// # Errors
    ///
    /// Those of [`Self::new_unbounded`].
    pub fn new_cylinder_unbounded(
        k: &Kernel,
        origin: Point3,
        x_axis: Vec3,
        y_axis: Vec3,
        radius: f64,
        swap_uv: bool,
        inside_out: bool,
    ) -> Result<Self> {
        let mut c =
            Self::new_unbounded(k, origin, x_axis, y_axis, radius, 0.0, swap_uv, inside_out)?;
        c.cylinder = true;
        Ok(c)
    }

    /// The bounded cylinder (constructor `SmCylinder(Origin, XAxis, YAxis, Radius,
    /// StartAngleDeg, EndAngleDeg, Height, bSwapUV, bInsideOut, bMakeNurbGenCurve)`:
    /// [`Self::new_bounded`] with equal radii).
    #[must_use]
    pub fn new_cylinder_bounded(
        origin: Point3,
        x_axis: Vec3,
        y_axis: Vec3,
        radius: f64,
        start_angle: f64,
        end_angle: f64,
        height: f64,
        swap_uv: bool,
        inside_out: bool,
        make_nurb_gen_curve: bool,
    ) -> Self {
        let mut c = Self::new_bounded(
            origin,
            x_axis,
            y_axis,
            radius,
            radius,
            start_angle,
            end_angle,
            height,
            swap_uv,
            inside_out,
            make_nurb_gen_curve,
        );
        c.cylinder = true;
        c
    }

    /// Makes the NURB (the inherited `SmSurfOfRevolution::MakeNurb`), its polar
    /// converter rebuilt with the cone's iso curves.
    ///
    /// # Errors
    ///
    /// Those of `SmSurfOfRevolution::MakeNurb`.
    pub fn make_nurb(&mut self, k: &Kernel) -> Result<()> {
        let inside_out = self.inside_out;
        self.rev
            .make_nurb_with_sweep_params_using(k, None, &|s, k, p, t| {
                Ok(cone_iso_curve(s, inside_out, k, p, t, None, false)?.curve)
            })
    }

    /// Builds the NURB of a new cone (the tail of `CreateCanonical`): `SM_ERR` when
    /// `MakeNurb` fails or leaves no NURB.
    fn finish_canonical(mut self, k: &Kernel, operation: &'static str) -> Result<Self> {
        // Build NURB; fail cleanly if degenerate (single zero-radius apex is valid).
        match self.make_nurb(k) {
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Err(e) => return Err(SolidError::surface_nurb_not_made(operation, SM_ERR, Err(e))),
            Ok(()) => {}
        }
        if self.rev.base.gw_nurb().is_none() {
            return Err(SolidError::surface(
                operation,
                SurfaceFailure::Defect {
                    why: "the cone's make_nurb returned success yet left no NURB, though on \
                          success it sets the NURB of the revolution it builds",
                },
            ));
        }
        Ok(self)
    }

    /// The cone of radius `bot_radius` at the placement's origin and semi-angle
    /// `semi_angle_deg` (`CreateCanonical(Origin, BotRadius, SemiAngleDeg, pOptHeight,
    /// bSwapUV, bInsideOut)`): infinitely long without `height` ([`Self::new_unbounded`]),
    /// else bounded by the top circle at `height` ([`Self::new_bounded`] over `[0,
    /// 360]` with `inside_out` and a line generator, as the two-radius overload; upstream
    /// passes `FALSE` as its `bInsideOut` and `inside_out` as its `bMakeNurbGenCurve`,
    /// dropping the request — `WR-63`), with its NURB.
    ///
    /// # Errors
    ///
    /// `SM_ERR` when the NURB cannot be made; those of [`Self::new_unbounded`].
    pub fn create_canonical_with_semi_angle(
        k: &Kernel,
        origin: &Axis2Placement,
        bot_radius: f64,
        semi_angle_deg: f64,
        height: Option<f64>,
        swap_uv: bool,
        inside_out: bool,
    ) -> Result<Self> {
        // construct parameterized cone
        let cone = match height {
            None => Self::new_unbounded(
                k,
                origin.origin(),
                origin.x_axis(),
                origin.y_axis(),
                bot_radius,
                semi_angle_deg,
                swap_uv,
                inside_out,
            )?,
            Some(h) => {
                let top_radius = bot_radius + det::tan(deg2rad(semi_angle_deg)) * h;
                // Not upstream (WR-63): upstream passes `FALSE` as `bInsideOut` and the
                // caller's `bInsideOut` as `bMakeNurbGenCurve`, dropping the request; the
                // bounded two-radius overload passes `(inside_out, false)`, as here.
                Self::new_bounded(
                    origin.origin(),
                    origin.x_axis(),
                    origin.y_axis(),
                    bot_radius,
                    top_radius,
                    0.0,
                    360.0,
                    h,
                    swap_uv,
                    inside_out,
                    false,
                )
            }
        };
        cone.finish_canonical(k, OP_CANONICAL)
    }

    /// The cone from the bottom circle of radius `bot_radius` at the placement's origin
    /// to the top circle of radius `top_radius` at `height` (`CreateCanonical(Origin,
    /// BotRadius, TopRadius, Height, bSwapUV, bInsideOut)`), over `[0, 360]`, with its
    /// NURB. A `height` not above 0 asks for the infinite cone (upstream's "0 = make
    /// infinite cone", `SmCone.h`): [`Self::new_unbounded`] with `top_radius` as its
    /// semi-angle in degrees, as upstream's call documents it (`SmCone.cpp:392-400`).
    /// Two circles about one axis at one height lie on no single cone of revolution
    /// unless their radii agree, and then on every one, so the radii cannot give the
    /// infinite cone's angle.
    ///
    /// # Errors
    ///
    /// `SM_ERR` when the NURB cannot be made; those of [`Self::new_unbounded`].
    pub fn create_canonical(
        k: &Kernel,
        origin: &Axis2Placement,
        bot_radius: f64,
        top_radius: f64,
        height: f64,
        swap_uv: bool,
        inside_out: bool,
    ) -> Result<Self> {
        Self::create_canonical_over(
            k,
            origin,
            bot_radius,
            top_radius,
            height,
            (0.0, 360.0),
            swap_uv,
            inside_out,
        )
    }

    /// [`Self::create_canonical`] over the sweep `sweep` (start and end angle, in degrees)
    /// instead of `[0, 360]`; the infinite cone (`height` not above 0) is a full turn.
    ///
    /// # Errors
    ///
    /// Those of [`Self::create_canonical`].
    #[allow(clippy::too_many_arguments)]
    pub(super) fn create_canonical_over(
        k: &Kernel,
        origin: &Axis2Placement,
        bot_radius: f64,
        top_radius: f64,
        height: f64,
        sweep: (f64, f64),
        swap_uv: bool,
        inside_out: bool,
    ) -> Result<Self> {
        // construct parameterized cone: a height not above 0 asks for the infinite cone,
        // `top_radius` then being its semi-angle in degrees (upstream's documented form)
        let cone = if height <= 0.0 {
            Self::new_unbounded(
                k,
                origin.origin(),
                origin.x_axis(),
                origin.y_axis(),
                bot_radius,
                top_radius,
                swap_uv,
                inside_out,
            )?
        } else {
            Self::new_bounded(
                origin.origin(),
                origin.x_axis(),
                origin.y_axis(),
                bot_radius,
                top_radius,
                sweep.0,
                sweep.1,
                height,
                swap_uv,
                inside_out,
                false,
            )
        };
        cone.finish_canonical(k, OP_CANONICAL)
    }

    /// The infinite cylinder of radius `radius` about the placement's Z axis
    /// (`SmCylinder::CreateCanonical`), with its NURB.
    ///
    /// # Errors
    ///
    /// `SM_ERR` for a radius not above `SM_EFF_ZERO` or when the NURB cannot be made;
    /// those of [`Self::new_cylinder_unbounded`].
    pub fn create_canonical_cylinder(
        k: &Kernel,
        origin: &Axis2Placement,
        radius: f64,
    ) -> Result<Self> {
        // Reject non-positive radius (ctor assert is a no-op in release).
        if radius.partial_cmp(&EFF_ZERO) != Some(core::cmp::Ordering::Greater) {
            return Err(SolidError::surface(
                OP_CYL_CANONICAL,
                SurfaceFailure::RadiusNotPositive,
            ));
        }
        let cylinder = Self::new_cylinder_unbounded(
            k,
            origin.origin(),
            origin.x_axis(),
            origin.y_axis(),
            radius,
            false,
            false,
        )?;
        cylinder.finish_canonical(k, OP_CYL_CANONICAL)
    }

    /// Construct a cylinder from a written analytic placement. For a signed
    /// coordinate axis, the quarter-turn of the reference direction is exact.
    /// Form both radial axes from that direction so the stored frame has one scale.
    ///
    /// # Errors
    /// Those of [`Self::create_canonical_cylinder`].
    pub fn create_canonical_cylinder_from_written_frame(
        k: &Kernel,
        placement: &Axis2Placement,
        radius: f64,
    ) -> Result<Self> {
        let axis = placement.z_axis();
        let x = placement.x_axis();
        let y = placement.y_axis();
        let placement = if [Vec3::X, -Vec3::X, Vec3::Y, -Vec3::Y, Vec3::Z, -Vec3::Z].contains(&axis)
            && axis.dot(x) == 0.0
            && axis.dot(y) == 0.0
        {
            Axis2Placement::from_stored(placement.origin(), x, axis.cross(x))
        } else {
            *placement
        };
        Self::create_canonical_cylinder(k, &placement, radius)
    }

    /// The cylinder of `radius` about the placement's Z axis over the angles
    /// `start_angle..end_angle` (degrees) and the height `[0, height]` along it, with its NURB.
    ///
    /// # Errors
    ///
    /// `SM_ERR` for a radius not above `SM_EFF_ZERO` (or NaN) and when the NURB cannot be made;
    /// those of [`Self::new_cylinder_bounded`].
    pub fn create_canonical_bounded_cylinder(
        k: &Kernel,
        origin: &Axis2Placement,
        radius: f64,
        start_angle: f64,
        end_angle: f64,
        height: f64,
    ) -> Result<Self> {
        if radius.partial_cmp(&EFF_ZERO) != Some(core::cmp::Ordering::Greater) {
            return Err(SolidError::surface(
                OP_CYL_BOUNDED_CANONICAL,
                SurfaceFailure::RadiusNotPositive,
            ));
        }
        let cylinder = Self::new_cylinder_bounded(
            origin.origin(),
            origin.x_axis(),
            origin.y_axis(),
            radius,
            start_angle,
            end_angle,
            height,
            false,
            false,
            false,
        );
        cylinder.finish_canonical(k, OP_CYL_BOUNDED_CANONICAL)
    }

    // ---- access ---------------------------------------------------------------------

    /// The `SmSurfOfRevolution` base object.
    #[must_use]
    pub const fn rev(&self) -> &SurfOfRevolution {
        &self.rev
    }

    /// Enables or disables out-of-bounds evaluation of the surface and of its
    /// generator (`SmSurfOfRevolution::SetOutOfBoundsEnabled`, inherited).
    pub fn set_out_of_bounds_enabled(&mut self, enabled: bool) {
        self.rev.set_out_of_bounds_enabled(enabled);
    }

    /// The object is an `SmCylinder` (not only a cone of semi-angle 0).
    #[must_use]
    pub const fn is_cylinder_class(&self) -> bool {
        self.cylinder
    }

    /// The radius at the origin (`m_dBaseRadius`).
    #[must_use]
    pub const fn base_radius(&self) -> f64 {
        self.base_radius
    }

    /// The semi-angle in degrees (`m_dSemiAngleDeg`).
    #[must_use]
    pub const fn semi_angle_deg(&self) -> f64 {
        self.semi_angle_deg
    }

    /// The NURB's linear direction runs from the top (`GetInsideOut`).
    #[must_use]
    pub const fn inside_out(&self) -> bool {
        self.inside_out
    }

    /// The radius at the height `height` (`GetRadius`).
    #[must_use]
    pub fn radius(&self, height: f64) -> f64 {
        if self.semi_angle_deg == 0.0 {
            return self.base_radius + self.semi_angle_deg * height;
        }
        self.base_radius + det::tan(deg2rad(self.semi_angle_deg)) * height
    }

    /// Not upstream: the tangent of the semi-angle, the radius's slope along the axis as
    /// [`Self::radius`] takes it (the stored angle's, not a difference of two radii).
    #[must_use]
    pub fn tan_semi_angle(&self) -> f64 {
        det::tan(deg2rad(self.semi_angle_deg))
    }

    /// The radius at the bottom of the STEP domain (`GetBotRadius`; `SmCylinder`'s
    /// `GetRadius()`).
    #[must_use]
    pub fn bot_radius(&self) -> f64 {
        self.radius(self.rev.anal_uv_domain.min().y)
    }

    /// The radius at the top of the STEP domain (`GetTopRadius`).
    #[must_use]
    pub fn top_radius(&self) -> f64 {
        self.radius(self.rev.anal_uv_domain.max().y)
    }

    /// The bottom height (`GetBotHeight`).
    #[must_use]
    pub const fn bot_height(&self) -> f64 {
        self.rev.anal_uv_domain.min().y
    }

    /// The top height (`GetTopHeight`).
    #[must_use]
    pub const fn top_height(&self) -> f64 {
        self.rev.anal_uv_domain.max().y
    }

    /// `IsCylinder`: always for an `SmCylinder`; for a cone, a semi-angle below
    /// `SM_EFF_ZERO` in magnitude.
    #[must_use]
    pub fn is_cylinder(&self) -> bool {
        self.cylinder || self.semi_angle_deg.abs() < EFF_ZERO
    }

    /// Not upstream: a lower bound on the distance from `point` to every point of the cone
    /// carried on past its domain both ways along the axis and through the apex (the whole
    /// double cone its STEP evaluation `O + R(v) (cos u X + sin u Y) + v Z` traces for every
    /// `u` and `v`, with `R(v)` the radius [`Self::radius`]), so to every point of any face on
    /// it; `None` where it is not known in closed form (a generator that is not planar, or a
    /// frame that is not orthonormal to `1e-12`).
    ///
    /// For `point` at height `h` along the axis and distance `ρ` from it, and a point of the
    /// cone at height `v` on the meridian at angle `θ` from `point`'s, the squared distance is
    /// `(h - v)² + ρ² + R(v)² - 2 ρ |R(v)| cos θ ≥ (h - v)² + (ρ - |R(v)|)²`: at least the
    /// distance in the meridian half-plane from `(h, ρ)` to the pair of lines `±R(v)`, which
    /// is `|ρ - |R(h)|| cos α` (`α` the semi-angle, `tan α` the radius's slope). Rounding
    /// moves it by a few units in the last place of the coordinates; [`Self::misses_by`]
    /// allows for it.
    #[must_use]
    pub fn distance_lower_bound(&self, point: Point3) -> Option<f64> {
        let (x, y, z) = self.orthonormal_axes()?;
        let d = point - self.rev.position.origin();
        let h = d.dot(z);
        let rho = det::hypot(d.dot(x), d.dot(y));
        let slope = self.tan_semi_angle();
        let bound = (rho - self.radius(h).abs()).abs() / det::sqrt(1.0 + slope * slope);
        bound.is_finite().then_some(bound)
    }

    /// Not upstream: whether `point` lies farther than `tolerance` from every point of the
    /// cone carried on past its domain ([`Self::distance_lower_bound`]), past a margin of
    /// `1e-9` of the coordinates' size for the bound's rounding (far above it, far below any
    /// modelling tolerance). `false` where the bound is not known.
    #[must_use]
    pub fn misses_by(&self, point: Point3, tolerance: f64) -> bool {
        let size = 1.0 + (point - self.rev.position.origin()).length() + self.base_radius.abs();
        self.distance_lower_bound(point)
            .is_some_and(|bound| bound > tolerance + 1.0e-9 * size)
    }

    /// Not upstream (solidcraft#39522): whether every point of `other` at a height in `heights` lies
    /// farther than `distance` from this cone carried on past its domain
    /// ([`Self::distance_lower_bound`]), past the margin [`Self::misses_by`] allows for rounding. The
    /// heights are those along this cone's axis, from its origin. `false` for two that are not about
    /// one axis, up to that margin, and for heights at which either of them runs through its apex.
    ///
    /// Such a point lies at a height `h` and `|R'(h)|` from the axis, so by that bound it is at least
    /// `||R'(h)| - |R(h)|| cos α` from this cone. Where neither radius passes zero, the difference of
    /// the two is linear in `h`: it is least at an end of the heights, or zero between two ends of
    /// other signs. Two cones that lean alike keep one distance, so an inset held as a cone is told
    /// from its own face at once, up to the wall itself.
    #[must_use]
    pub fn clears_about_its_axis(
        &self,
        other: &Self,
        (from, to): (f64, f64),
        distance: f64,
    ) -> bool {
        let (Some((_, _, z)), Some((_, _, other_z))) =
            (self.orthonormal_axes(), other.orthonormal_axes())
        else {
            return false;
        };
        let way = if other_z.dot(z) < 0.0 { -1.0 } else { 1.0 };
        let apart = other.rev.position.origin() - self.rev.position.origin();
        let up = apart.dot(z);
        // the radii at those heights, and a little past them
        let size = 1.0
            + apart.length()
            + from.abs().max(to.abs())
            + self.base_radius.abs()
            + other.base_radius.abs();
        let margin = 1.0e-9 * size;
        let [(own_a, a), (own_b, b)] =
            [from - margin, to + margin].map(|h| (self.radius(h), other.radius(way * (h - up))));
        let short_of_apexes = own_a * own_b > 0.0 && a * b > 0.0;
        if !short_of_apexes {
            return false;
        }
        // how far a point of `other` moves when that is turned and moved onto this axis
        let reach = (from - up).abs().max((to - up).abs()) + a.abs().max(b.abs());
        let off = (apart - z * up).length() + (other_z * way - z).length() * reach;
        let (at_a, at_b) = (a.abs() - own_a.abs(), b.abs() - own_b.abs());
        let least = if at_a * at_b > 0.0 {
            at_a.abs().min(at_b.abs())
        } else {
            0.0
        };
        let slope = self.tan_semi_angle();
        // (a NaN clears nothing)
        off <= margin && least / det::sqrt(1.0 + slope * slope) > distance + 2.0 * margin
    }

    /// Where the line through `origin` along unit `direction` crosses this cylinder or cone, in
    /// closed form, as distances along it, nearest first: `Some(vec![])` when the line passes
    /// farther than `reach` from the whole side, carried on past its domain to a cone's apex,
    /// `Some([s, t])` when it crosses it at two clearly apart points, and `Some([t])` when it is
    /// steeper than a cone's side and so crosses it once. `None` (decide by a solve) for no square
    /// axes, a line within about 3° of the side's own direction, one passing within `reach` of
    /// tangency (grazing the side), a cone whose domain reaches past its apex, and anything not
    /// finite.
    #[must_use]
    pub fn line_crossings(&self, origin: Point3, direction: Vec3, reach: f64) -> Option<Vec<f64>> {
        if !self.is_cylinder() {
            return self.leaning_side_crossings(origin, direction, reach);
        }
        let (x, y, _) = self.orthonormal_axes()?;
        let r = self.radius(0.0).abs();
        let p = origin - self.rev.position.origin();
        let (px, py, dx, dy) = (p.dot(x), p.dot(y), direction.dot(x), direction.dot(y));
        // the square of the sine of the angle to the axis
        let a = dx * dx + dy * dy;
        if a.is_nan() || a < 0.003 {
            return None;
        }
        // the line's nearest distance from the axis, and where along it
        let at = -(px * dx + py * dy) / a;
        let (qx, qy) = (px + at * dx, py + at * dy);
        let nearest = det::hypot(qx, qy);
        if !(nearest.is_finite() && r.is_finite() && at.is_finite()) {
            return None;
        }
        if nearest > r + reach {
            return Some(Vec::new());
        }
        if nearest > r - reach {
            return None;
        }
        let half = (r * r - nearest * nearest).sqrt() / a.sqrt();
        Some(vec![at - half, at + half])
    }

    /// [`Self::line_crossings`] of a cone that leans. With `ρ` the distance from the axis and `R`
    /// the radius at the same height, `(ρ - R) cos α` is no more than the distance from the
    /// side, and zero on it. Along a line `ρ` is convex and `R` linear, so it is convex too: it
    /// is zero twice about a lowest value below zero, never where that is above, or once where
    /// it only falls or only rises. The zeros are those of `ρ² = R²` with `R` not negative.
    fn leaning_side_crossings(
        &self,
        origin: Point3,
        direction: Vec3,
        reach: f64,
    ) -> Option<Vec<f64>> {
        let (x, y, z) = self.orthonormal_axes()?;
        // the side of the apex the domain is on: there the radius counts as positive
        let (bottom, top) = (self.bot_radius(), self.top_radius());
        let sign = if bottom >= 0.0 && top >= 0.0 {
            1.0
        } else if bottom <= 0.0 && top <= 0.0 {
            -1.0
        } else {
            return None;
        };
        let slope = sign * self.tan_semi_angle();
        let cosine = 1.0 / det::sqrt(1.0 + slope * slope);
        // distances from the line's point nearest the frame's origin, for the rounding
        let from = origin - self.rev.position.origin();
        let start = -from.dot(direction);
        let p = from + direction * start;
        let (px, py, dx, dy) = (p.dot(x), p.dot(y), direction.dot(x), direction.dot(y));
        let radius = sign * self.radius(p.dot(z));
        // what the line gains along itself: across the axis, and in the radius
        let (across, widening) = (det::hypot(dx, dy), slope * direction.dot(z));
        let known = [start, px, py, radius, across, widening];
        if !known.iter().all(|x| x.is_finite()) || (across - widening.abs()).abs() * cosine < 0.05 {
            return None;
        }
        // `a t² + 2 b t + c = 0` where `ρ² = R²`
        let a = (across - widening) * (across + widening);
        let b = px * dx + py * dy - radius * widening;
        let c = px * px + py * py - radius * radius;
        if a > 0.0 {
            // the lowest value of `ρ - R`
            let nearest = (px * dy - py * dx).abs() / across;
            let there = radius - widening * (px * dx + py * dy) / (across * across);
            let lowest = (nearest * det::sqrt(a) / across - there) * cosine;
            if lowest > reach {
                return Some(Vec::new());
            }
            if lowest.is_nan() || lowest > -reach {
                return None;
            }
        }
        let root = det::sqrt((b * b - a * c).max(0.0));
        let sum = if b > 0.0 { -b - root } else { -b + root };
        if sum == 0.0 {
            return None;
        }
        let (one, other) = (sum / a, c / sum);
        let (first, last) = (one.min(other), one.max(other));
        // Where the radius at a zero is far smaller than at `p`, as near the apex, `b² - a c`
        // loses the digits the zero needs: Newton's steps on `ρ - R` itself bring them back. The
        // slope tells the two zeros apart: `ρ - R` falls to the first and rises from the last.
        let settled = |mut t: f64, rises: bool| {
            for _ in 0..8 {
                let (qx, qy) = (px + t * dx, py + t * dy);
                let rho = det::hypot(qx, qy);
                let past = rho - (radius + widening * t);
                let slope = (qx * dx + qy * dy) / rho - widening;
                if !slope.is_finite() || slope == 0.0 || (slope > 0.0) != rises {
                    return None;
                }
                let step = past / slope;
                if step.abs() <= 1.0e-14 * (radius.abs() + t.abs() + rho) {
                    return Some(start + t);
                }
                t -= step;
            }
            None
        };
        Some(if a > 0.0 {
            vec![settled(first, false)?, settled(last, true)?]
        } else if widening > 0.0 {
            // (the other zero is on the far side of the apex)
            vec![settled(last, false)?]
        } else {
            vec![settled(first, true)?]
        })
    }

    /// Not upstream: whether every point of the segment from `a` to `b` lies farther than
    /// `tolerance` from the cylinder carried on past its domain both ways along the axis, past
    /// the margin [`Self::misses_by`] allows for rounding. `false` for a cone that is not a
    /// cylinder ([`Self::is_cylinder`]) and where the frame is not known in closed form
    /// ([`Self::distance_lower_bound`]). Across the axis the segment is a 2D segment and the
    /// cylinder a circle between the radii at the segment's ends' heights: the distance from
    /// the axis is convex along a segment, so the segment lies inside by more than `tolerance`
    /// when both its ends do, and outside when its point nearest the axis does. A ray along a
    /// bore's axis (a hole's, square to the face it is drilled in) is answered here without a
    /// solve.
    #[must_use]
    pub fn segment_misses_by(&self, a: Point3, b: Point3, tolerance: f64) -> bool {
        if !self.is_cylinder() {
            return false;
        }
        let Some((x, y, z)) = self.orthonormal_axes() else {
            return false;
        };
        let origin = self.rev.position.origin();
        let (da, db) = (a - origin, b - origin);
        let (ra, rb) = (self.radius(da.dot(z)), self.radius(db.dot(z)));
        // (the radius is linear along the axis: between the ends' radii when both have one sign)
        if (ra * rb).partial_cmp(&0.0) != Some(std::cmp::Ordering::Greater) {
            return false;
        }
        let (ra, rb) = (ra.abs(), rb.abs());
        let size = 1.0 + da.length().max(db.length()) + self.base_radius.abs();
        let margin = tolerance + 1.0e-9 * size;
        let (pa, pb) = (
            Point2::new(da.dot(x), da.dot(y)),
            Point2::new(db.dot(x), db.dot(y)),
        );
        let inside = det::hypot(pa.x, pa.y).max(det::hypot(pb.x, pb.y)) < ra.min(rb) - margin;
        let (ex, ey) = (pb.x - pa.x, pb.y - pa.y);
        let span = ex * ex + ey * ey;
        let t = if span > 0.0 {
            (-(pa.x * ex + pa.y * ey) / span).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let nearest = det::hypot(pa.x + t * ex, pa.y + t * ey);
        let outside = nearest > ra.max(rb) + margin;
        (inside || outside) && margin.is_finite()
    }

    /// The axes of the cone's frame, when its generator is planar and the frame orthonormal to
    /// `1e-12` ([`Self::distance_lower_bound`]).
    fn orthonormal_axes(&self) -> Option<(Vec3, Vec3, Vec3)> {
        if !self.rev.planar_generator {
            return None;
        }
        let frame = &self.rev.position;
        let (x, y, z) = (frame.x_axis(), frame.y_axis(), frame.z_axis());
        let unit = |v: Vec3| (v.length() - 1.0).abs() <= 1.0e-12;
        let square =
            x.dot(y).abs() <= 1.0e-12 && x.dot(z).abs() <= 1.0e-12 && y.dot(z).abs() <= 1.0e-12;
        (unit(x) && unit(y) && unit(z) && square).then_some((x, y, z))
    }

    /// The canonical data (`GetCanonical`).
    #[must_use]
    pub const fn canonical(&self) -> ConeCanonical {
        ConeCanonical {
            origin: self.rev.position,
            radius: self.base_radius,
            semi_angle_deg: self.semi_angle_deg,
            swap_uv: self.rev.swap_uv,
            inside_out: self.inside_out,
        }
    }

    /// Whether this is the cylinder of `placement`'s z axis and `radius` to `EFF_ZERO` as far as
    /// `form` reaches: the radii's difference and the distance between the axes, at the height of
    /// either end of the form, together. Which way an axis points does not count. `false` for a
    /// cone, or where the form gives no point. Not upstream: a reader that works a cylinder back
    /// out of its form asks it before it takes the written numbers instead (solidcraft#29904).
    #[must_use]
    pub fn is_cylinder_over(
        &self,
        placement: &Axis2Placement,
        radius: f64,
        form: &BSplineSurface,
    ) -> bool {
        if !self.cylinder {
            return false;
        }
        let (o, z) = (placement.origin(), placement.z_axis());
        let (own_o, own_z) = (self.rev.position.origin(), self.rev.position.z_axis());
        let domain = form.natural_uv_domain();
        [domain.min(), domain.max()].into_iter().all(|uv| {
            form.evaluate_point(uv).is_ok_and(|p| {
                // From the own origin: a world coordinate far out would round the distance away.
                let on_axis = (o - own_o) + z * (p - o).dot(z);
                let axes = on_axis.cross(own_z).length();
                axes + (self.base_radius - radius).abs() <= EFF_ZERO
            })
        })
    }

    /// `SmCone_TYPE` or `SmCylinder_TYPE` (`GetType`).
    #[must_use]
    pub const fn type_code(&self) -> i64 {
        if self.cylinder {
            CYLINDER_TYPE
        } else {
            CONE_TYPE
        }
    }

    /// `"SmCone_TYPE"` or `"SmCylinder_TYPE"` (`GetTypeString`: `SM_COMMON`'s `#ty`).
    #[must_use]
    pub const fn type_string(&self) -> &'static str {
        if self.cylinder {
            "SmCylinder_TYPE"
        } else {
            "SmCone_TYPE"
        }
    }

    /// `"SmCone"` or `"SmCylinder"` (`GetClassString`: `SM_COMMON`'s `#cl`).
    #[must_use]
    pub const fn class_string(&self) -> &'static str {
        if self.cylinder {
            "SmCylinder"
        } else {
            "SmCone"
        }
    }

    /// `IsKindOf`: the cylinder type (for an `SmCylinder`), the cone type, or a type
    /// the surface of revolution is.
    ///
    /// # Errors
    ///
    /// Those of [`SurfOfRevolution::is_kind_of`].
    pub fn is_kind_of(&self, t: i64) -> Result<bool> {
        if self.cylinder && t == CYLINDER_TYPE {
            return Ok(true);
        }
        if t == CONE_TYPE {
            return Ok(true);
        }
        self.rev.is_kind_of(t)
    }

    fn gen(&self) -> Result<&Curve> {
        self.rev
            .gen_curve
            .as_ref()
            .ok_or_else(|| SolidError::surface(OP_GEN, SurfaceFailure::SurfaceWithoutGenerator))
    }

    // ---- equality -------------------------------------------------------------------

    /// `operator==`: the same type, equal NURBs (`SmBSplineSurface::operator==`), and
    /// base radii and semi-angles equal to the scaled zero, equal inside-out flags.
    #[must_use]
    pub fn approx_eq(&self, other: &Self) -> bool {
        // low work
        if core::ptr::eq(self, other) {
            return true;
        }

        // first check the base (SmSurface: the types; SmBSplineSurface: the NURBs)
        if self.type_code() != other.type_code() || !self.rev.base.approx_eq(&other.rev.base) {
            return false;
        }

        // check equivalence of these objects
        is_zero(self.base_radius - other.base_radius)
            && is_zero(self.semi_angle_deg - other.semi_angle_deg)
            && self.inside_out == other.inside_out
    }

    // ---- domains --------------------------------------------------------------------

    /// Sets the STEP domain (`AdjustSTEPUVDomain`), unless a new height end would lie
    /// past the apex (a radius below `-SM_EFF_ZERO`).
    ///
    /// # Errors
    ///
    /// `SM_ERR_INVALID_INPUT` past the apex; otherwise [`SolidError::Unported`]
    /// (`SmSurfOfRevolution::AdjustSTEPUVDomain`, unit `surface.surf_of_revolution_p2`).
    pub fn adjust_step_uv_domain(
        &mut self,
        k: &Kernel,
        new_step_uv_domain: &Extent2d,
    ) -> Result<()> {
        // Method: just call the parent's version,
        // unless the new domain would result in going past the apex.
        let v_domain = new_step_uv_domain.v_interval();
        if self.radius(v_domain.min()) < -EFF_ZERO || self.radius(v_domain.max()) < -EFF_ZERO {
            return Err(SolidError::surface(
                OP_ADJUST,
                SurfaceFailure::DomainPastApex,
            ));
        }

        // the parent's version, with this cone's iso curves for the polar converter
        let inside_out = self.inside_out;
        self.rev
            .adjust_step_uv_domain_using(k, new_step_uv_domain, &|s, k, p, t| {
                Ok(cone_iso_curve(s, inside_out, k, p, t, None, false)?.curve)
            })
    }

    /// The apex (`GetApex`): for a cylinder (a semi-angle zero to the scaled zero) the
    /// origin with parameter `0`; otherwise the point at height `-base_radius /
    /// tan(semi_angle)` on the axis and its generator STEP parameter.
    ///
    /// # Errors
    ///
    /// Those of the generator's `STEPInversion`.
    pub fn apex(&self, k: &Kernel) -> Result<Apex> {
        let is_cylinder = is_zero(self.semi_angle_deg);
        if is_cylinder {
            return Ok(Apex {
                is_cylinder,
                point: self.rev.position.origin(),
                param: 0.0,
            });
        }
        let height = -self.base_radius / det::tan(self.semi_angle_deg * PI / 180.0);
        let point = self.rev.position.origin() + height * self.rev.position.z_axis();
        // Not upstream (#3386): a generator line that starts in the base plane with an
        // axial speed of 1 has the height along the axis as its STEP parameter (a cone
        // builds it so, and `transform` keeps it so), and the apex's is its height;
        // upstream inverts the apex point on the line, whose world coordinates round with
        // the distance the cone was moved (1e-12 inside the domain at 1e4). Both tests
        // allow the rounding of those coordinates (`EFF_ZERO` of the distance from the
        // world origin), within which the two answers differ only by that rounding. Any
        // other generator is inverted as upstream does.
        let gen = self.gen()?;
        let origin = self.rev.position.origin();
        let z_axis = self.rev.position.z_axis();
        let on_height = match gen.kind() {
            CurveKind::Line(line) => {
                let c = line.canonical();
                let rounding = EFF_ZERO * (1.0 + origin.length() + c.point.length());
                (c.point - origin).dot(z_axis).abs() <= rounding
                    && are_same_to_tol(c.vector.dot(z_axis), 1.0, rounding)
            }
            _ => false,
        };
        let param = if on_height {
            height
        } else {
            gen.step_inversion(k, point)?
        };
        Ok(Apex {
            is_cylinder,
            point,
            param,
        })
    }

    /// Not upstream (tangency-labs/solidcraft#32271): the conic in which the plane through
    /// `point` square to the unit `normal` cuts this cone. `None` for a cylinder and for a plane
    /// through the apex, whose section is no conic but lines.
    ///
    /// # Errors
    ///
    /// Those of [`Self::apex`].
    pub fn section(&self, k: &Kernel, point: Point3, normal: Vec3) -> Result<Option<ConeSection>> {
        let apex = self.apex(k)?;
        if apex.is_cylinder {
            return Ok(None);
        }
        let away = (apex.point - point).dot(normal).abs();
        // (the difference rounds with the coordinates it is taken from)
        let rounding = EFF_ZERO * (1.0 + apex.point.length() + point.length());
        let tan = self.tan_semi_angle().abs();
        Ok((away > rounding)
            .then(|| ConeSection::new(apex.point, self.rev.position.z_axis(), tan, normal, away)))
    }

    /// The height (`GetHeight`): the STEP domain's height span without NURB, else the
    /// height difference along the axis of the points at the NURB domain's top and
    /// bottom corners (swapped when inside out).
    ///
    /// # Errors
    ///
    /// [`SolidError::Unported`] from evaluation. Other evaluation failures retain
    /// the default [`Vec3::UNDEF`] point, as upstream's ignored statuses do.
    pub fn height(&self, k: &Kernel) -> Result<f64> {
        if self.rev.base.gw_nurb().is_none() {
            return Ok(self.rev.anal_uv_domain.max().y - self.rev.anal_uv_domain.min().y);
        }
        let nurb_domain = self.rev.base.natural_uv_domain();
        let (top_uv, bot_uv) = if self.inside_out {
            (nurb_domain.min(), nurb_domain.max())
        } else {
            (nurb_domain.max(), nurb_domain.min())
        };
        let top = ignored(self.evaluate_point(k, top_uv))?.unwrap_or(Vec3::UNDEF);
        let bot = ignored(self.evaluate_point(k, bot_uv))?.unwrap_or(Vec3::UNDEF);
        Ok((top - bot).dot(self.rev.position.z_axis()))
    }

    /// The STEP height interval and its STEP direction, always v
    /// (`GetSTEPLinearParamExtent`).
    #[must_use]
    pub fn step_linear_param_extent(&self) -> (Extent1d, SurfParamType) {
        (self.rev.anal_uv_domain.v_interval(), SurfParamType::V)
    }

    /// The largest analytic domain (`GetMaxAnalyticDomain`): `[0, 360]` by the
    /// generator's maximum domain, limited at the apex when that is not inside the
    /// current height interval (to `SM_EFF_ZERO`); an `SmCylinder` is never limited.
    ///
    /// # Errors
    ///
    /// Those of the generator's domain and of [`Self::apex`].
    pub fn max_analytic_domain(&self, k: &Kernel) -> Result<Extent2d> {
        if self.cylinder {
            // The v-domain is the domain of the generator curve, which is a line.
            let v_dom = gen_max_analytic_domain(k, self.gen()?)?;
            return Ok(Extent2d::from_bounds(0.0, v_dom.min(), 360.0, v_dom.max()));
        }

        // The v-domain is the domain of the generator curve, limited to our apex.
        let (mut v_dom, _) = self.step_linear_param_extent();

        // Get the apex parameter (status ignored).
        let apex = self.apex(k)?;

        let v_dom_big = gen_max_analytic_domain(k, self.gen()?)?;
        if apex.is_cylinder {
            v_dom = v_dom_big;
        } else if apex.param <= v_dom.min() + EFF_ZERO {
            let _ = v_dom.set_min_max(apex.param, v_dom_big.max());
        } else if apex.param >= v_dom.max() - EFF_ZERO {
            let _ = v_dom.set_min_max(v_dom_big.min(), apex.param);
        }

        // u-domain is 0 to 360.
        Ok(Extent2d::from_bounds(0.0, v_dom.min(), 360.0, v_dom.max()))
    }

    // ---- iso curves -----------------------------------------------------------------

    /// The iso-parametric curve at the NURB parameter `iso_parameter` in `surf_param`'s
    /// direction (`CreateIsoParametricCurve`): the B-spline extraction of the base
    /// surface ([`crate::nurbs::b_spline_surface::BSplineSurface::create_iso_parametric_curve`], trimmed to `domain`,
    /// with its UV line when `uv_iso_curve`), kept when degenerate, else replaced by
    /// the circle (sweep direction) or line (linear direction) with that NURB. The
    /// circle's centre and radius average the curve's start, middle and end points; its
    /// angular domain is the STEP sweep, or with `domain` the angles of its end points.
    /// The line's height domain is the STEP one, or with `domain` the heights of its
    /// end points; its NURB keeps the curve's interval.
    ///
    /// # Errors
    ///
    /// `SM_ERR_INVALID_INPUT` for a line shorter than the scaled zero; those of the
    /// extraction, the point evaluations and the circle.
    pub fn create_iso_parametric_curve(
        &self,
        k: &Kernel,
        surf_param: SurfParamType,
        iso_parameter: f64,
        domain: Option<&Extent2d>,
        uv_iso_curve: bool,
    ) -> Result<RevolutionIsoCurve> {
        cone_iso_curve(
            &self.rev,
            self.inside_out,
            k,
            surf_param,
            iso_parameter,
            domain,
            uv_iso_curve,
        )
    }

    /// The sweep iso circle through the height of `reference_point`
    /// (`CreateIsoCircleFromPoint`): `None` when the point's projection onto the axis
    /// is not within `tol_3d` of the height interval; otherwise the iso curve (circle,
    /// or degenerate B-spline at the apex) at that height clamped to the interval.
    ///
    /// The circle's STEP point is the sweep start and the point's projection onto the
    /// axis, clamped to the height interval (the cone's STEP v is its height along the
    /// axis), with no inversion, and a failed NURB conversion is returned (WR-704; the
    /// SolidCraft fork's tangency-labs/smlib 1279539, with the `SER` of 672a437). A point
    /// within `tol_3d` past either end gives that end's circle. Upstream inverts the point
    /// moved onto the cone at that height; past the apex end of a cone with its apex at an
    /// end, that point is on the far nappe, the inversion mirrors it through the apex and
    /// succeeds with a height outside the interval, and the iso curve there fails with
    /// `SM_ERR`.
    ///
    /// # Errors
    ///
    /// Those of [`Self::convert_uv_from_step_to_nurbs`] (status ignored upstream) and
    /// [`Self::create_iso_parametric_curve`].
    pub fn create_iso_circle_from_point(
        &self,
        k: &Kernel,
        reference_point: Point3,
        tol_3d: f64,
    ) -> Result<Option<Curve>> {
        // project Point to RevolutionAxis
        let origin = self.rev.position.origin();
        let z_axis = self.rev.position.z_axis();
        let height_step_ivl = self.rev.anal_uv_domain.v_interval();
        let param = line_closest_point(origin, z_axis, reference_point);

        // skip points not within the height bounds of the cone
        if !height_step_ivl.contains_value(param, tol_3d) {
            return Ok(None);
        }

        // the circle's StepV is its height (the cone's v is the distance along its axis,
        // see GetRadius): a point within d3DTolerance beyond an end is on that end's
        // circle (WR-704; tangency-labs/smlib 1279539)
        let step_uv = Point2::new(
            self.rev.anal_uv_domain.min().x,
            height_step_ivl.clamp_value(param),
        );

        // map StepUV to NurbUV (upstream ignores the status and reads what a failed polar
        // conversion wrote; the status is passed on, as the fork's SER does,
        // tangency-labs/smlib 672a437)
        let nurb_uv = self.convert_uv_from_step_to_nurbs(k, step_uv)?;
        let (param_type, iso) = if self.rev.swap_uv {
            (SurfParamType::U, nurb_uv.x)
        } else {
            (SurfParamType::V, nurb_uv.y)
        };

        // build and return the isoParametercurve
        Ok(Some(
            self.create_iso_parametric_curve(k, param_type, iso, None, false)?
                .curve,
        ))
    }

    // ---- parameter conversion -------------------------------------------------------

    /// The NURB parameters of the STEP parameters `step_uv` (`ConvertUVFromSTEPToNURBS`):
    /// the sweep through the polar converter, the height mapped linearly onto the
    /// NURB's linear interval (reversed when inside out) for a bounded cone and an
    /// inside-out unbounded one (WR-713; negated only where that is the same map, an
    /// interval symmetric about 0), else equal; swapped with `swap_uv`.
    ///
    /// # Errors
    ///
    /// `InvalidInput` without polar curve (upstream dereferences `NULL`); those of the
    /// polar conversion.
    pub fn convert_uv_from_step_to_nurbs(&self, k: &Kernel, step_uv: Point2) -> Result<Point2> {
        // convert sweep coordinate
        let circle = self.rev.polar_curve().ok_or(SolidError::invalid_input(
            OP_TO_NURBS,
            "polar converter has no curve",
        ))?;
        let (x, _exact) = self
            .rev
            .polar
            .convert_to_nurbs_parameter(k, circle, step_uv.x, 0.0)?;
        let mut nurbs_uv = Point2::new(x, 0.0);

        // get current STEP and NURB intervals switching on m_bSwapUV as needed
        let step_ivl = self.rev.anal_uv_domain.v_interval();
        let nurb_domain = self.rev.base.natural_uv_domain();
        let nurb_ivl = if self.rev.swap_uv {
            nurb_domain.u_interval()
        } else {
            nurb_domain.v_interval()
        };

        // convert linear coordinate
        // (WR-713: see `unbounded_maps_linearly`)
        nurbs_uv.y = if self.rev.is_bounded()?
            || unbounded_maps_linearly(self.inside_out, &step_ivl, &nurb_ivl)
        {
            if self.inside_out {
                nurb_ivl.max()
                    + ((step_uv.y - step_ivl.min()) / step_ivl.length() * -nurb_ivl.length())
            } else {
                nurb_ivl.min()
                    + ((step_uv.y - step_ivl.min()) / step_ivl.length() * nurb_ivl.length())
            }
        } else if self.inside_out {
            -step_uv.y
        } else {
            step_uv.y
        };

        // m_bSwapUV - switch Nurb point coordinates when needed
        if self.rev.swap_uv {
            nurbs_uv = Point2::new(nurbs_uv.y, nurbs_uv.x);
        }
        Ok(nurbs_uv)
    }

    /// The STEP parameters of the NURB parameters `nurbs_uv`
    /// (`ConvertUVFromNURBSToSTEP`): the inverse of
    /// [`Self::convert_uv_from_step_to_nurbs`].
    ///
    /// # Errors
    ///
    /// `SM_ERR_NULL_POINTER` without polar curve; those of the polar conversion.
    pub fn convert_uv_from_nurbs_to_step(&self, k: &Kernel, nurbs_uv: Point2) -> Result<Point2> {
        cone_convert_uv_from_nurbs_to_step(&self.rev, self.inside_out, k, nurbs_uv)
    }

    /// The STEP interval covered by a proposed trim along the generator's NURB axis.
    pub(crate) fn step_height_interval(&self, axial: &Extent1d) -> Result<Extent1d> {
        let mut step = Extent1d::new();
        step.add_value(cone_height_from_nurbs(
            &self.rev,
            self.inside_out,
            axial.min(),
        )?);
        step.add_value(cone_height_from_nurbs(
            &self.rev,
            self.inside_out,
            axial.max(),
        )?);
        Ok(step)
    }

    /// [`Self::convert_uv_from_nurbs_to_step`] with the polar converter's exactness.
    ///
    /// # Errors
    ///
    /// Those of [`Self::convert_uv_from_nurbs_to_step`].
    pub(crate) fn convert_uv_from_nurbs_to_step_exact(
        &self,
        k: &Kernel,
        nurbs_uv: Point2,
    ) -> Result<(Point2, bool)> {
        cone_convert_uv_from_nurbs_to_step_exact(&self.rev, self.inside_out, k, nurbs_uv)
    }

    // ---- evaluation -----------------------------------------------------------------

    /// The point and derivatives at the NURB parameters `uv` (`Evaluate`): the
    /// derivatives of the base NURB (when any is asked for), with the point replaced
    /// by the STEP evaluation when the parameters convert. Laid out `[D, Dv, .., Du,
    /// Duv, .., Duu, ..]` (`(hu + 1) * (hv + 1)` entries, index `i * (hv + 1) + j`).
    ///
    /// # Errors
    ///
    /// `SM_ERR` when the NURB evaluation fails.
    pub fn evaluate(
        &self,
        k: &Kernel,
        uv: Point2,
        hu: usize,
        hv: usize,
        flags: EvaluateFlags,
    ) -> Result<Vec<Vec3>> {
        Ok(self.evaluate_rows(k, uv, hu, hv, flags)?.concat())
    }

    /// [`Self::evaluate`] as `D[i][j]` rows: exactly `hu + 1` rows of `hv + 1` entries
    /// (the base evaluation's rows, zero-padded), so a caller wanting rows does not
    /// flatten and re-split them.
    ///
    /// # Errors
    ///
    /// As [`Self::evaluate`].
    pub fn evaluate_rows(
        &self,
        k: &Kernel,
        uv: Point2,
        hu: usize,
        hv: usize,
        flags: EvaluateFlags,
    ) -> Result<Vec<Vec<Vec3>>> {
        // when asked for derivatives - pass the call along to base class (which
        // rejects orders above NL_MAXDER before anything is allocated here)
        let mut d = if hu > 0 || hv > 0 {
            match self.rev.base.evaluate(uv, hu, hv, flags) {
                Ok(mut rows) => {
                    rows.truncate(hu + 1);
                    rows.resize_with(hu + 1, Vec::new);
                    for row in &mut rows {
                        row.truncate(hv + 1);
                        row.resize(hv + 1, Vec3::ZERO);
                    }
                    rows
                }
                Err(e) if e.is_unported_or_cancelled() => return Err(e),
                Err(e) => {
                    return Err(Failure::new(OP_EVAL, SurfaceFailure::NurbEvaluationFailed)
                        .caused_by(e)
                        .into_error())
                }
            }
        } else {
            vec![vec![Vec3::ZERO]]
        };

        // use the step position for tighter tolerances (statuses only select it)
        if let Some(step_uv) = ignored(self.convert_uv_from_nurbs_to_step(k, uv))? {
            if let Some(p) = ignored(self.evaluate_step_point(step_uv))? {
                if let Some(slot) = d.first_mut().and_then(|row| row.first_mut()) {
                    *slot = p;
                }
            }
        }
        Ok(d)
    }

    /// Zero-allocation upper-triangular evaluation (`D[i][j]` for `i + j <= order`,
    /// `order <= 3`, `flags.only_upper_half == true`), bit-for-bit identical to
    /// [`Cone::evaluate_rows`].
    pub(crate) fn evaluate_upper_into(
        &self,
        k: &Kernel,
        uv: Point2,
        order: usize,
        flags: EvaluateFlags,
        out: &mut [[Vec3; 4]; 4],
    ) -> Result<()> {
        if order > 0 {
            match self.rev.base.evaluate_upper_into(uv, order, flags, out) {
                Ok(()) => {}
                Err(e) if e.is_unported_or_cancelled() => return Err(e),
                Err(e) => {
                    return Err(Failure::new(OP_EVAL, SurfaceFailure::NurbEvaluationFailed)
                        .caused_by(e)
                        .into_error())
                }
            }
        } else {
            *out = [[Vec3::ZERO; 4]; 4];
        }
        if let Some(step_uv) = ignored(self.convert_uv_from_nurbs_to_step(k, uv))? {
            if let Some(p) = ignored(self.evaluate_step_point(step_uv))? {
                out[0][0] = p;
            }
        }
        Ok(())
    }

    /// The point at the NURB parameters `uv` (`EvaluatePoint`): the STEP point of the
    /// converted parameters.
    ///
    /// # Errors
    ///
    /// Those of [`Self::convert_uv_from_nurbs_to_step`].
    pub fn evaluate_point(&self, k: &Kernel, uv: Point2) -> Result<Point3> {
        // convert to STEP parameter
        let step_uv = self.convert_uv_from_nurbs_to_step(k, uv)?;

        // pass the call along
        self.evaluate_step_point(step_uv)
    }

    /// The point and triangular derivatives at the STEP parameters `uv` (degrees,
    /// height) (`EvaluateSTEP`): `uv` is clamped to the STEP domain unless
    /// out-of-bounds evaluation is enabled; the derivatives are per degree in u. The
    /// result is laid out as [`Self::evaluate`]'s; entries upstream does not write
    /// are `0`.
    ///
    /// # Errors
    ///
    /// `SM_ERR` for orders above 3.
    pub fn evaluate_step(&self, uv: Point2, hu: usize, hv: usize) -> Result<Vec<Vec3>> {
        // (an order above the limit is refused before the array is read)
        let n = if hu <= 5 && hv <= 5 {
            (hu + 1) * (hv + 1)
        } else {
            0
        };
        let mut d = vec![Vec3::ZERO; n];
        self.evaluate_step_into(uv, hu, hv, &mut d)?;
        Ok(d)
    }

    /// [`Self::evaluate_step`] into the caller's array `d` (`(hu + 1) * (hv + 1)` entries):
    /// the entries upstream does not write keep the caller's values, as upstream's
    /// `aDerivatives` does (a fresh `SmVector3d` array holds `SM_UNDEF_DOUBLE`).
    ///
    /// # Errors
    ///
    /// As [`Self::evaluate_step`]; `InvalidInput` when `d` is too short.
    pub(crate) fn evaluate_step_into(
        &self,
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
            )); // Not implemented
        }

        // locals
        let mut uv = uv;
        let r_o = self.rev.position.origin();
        let r_x = self.rev.position.x_axis();
        let r_y = self.rev.position.y_axis();
        let s_z = self.rev.position.z_axis();
        let linear_ivl = self.rev.anal_uv_domain.v_interval();
        let min_highest = hu.min(hv);

        // per SMLib practice clamp out of bounds UV points
        if !self.rev.is_out_of_bounds_enabled() && !self.rev.anal_uv_domain.contains_point(uv, 0.0)
        {
            uv = self.rev.anal_uv_domain.clamp_point(uv);
        }

        // evaluate expensive radius and trigonometric functions
        let v = uv.y;
        let r = self.radius(v);
        let rv = if hv >= 1 {
            (self.radius(linear_ivl.max()) - self.radius(linear_ivl.min())) / linear_ivl.length()
        } else {
            0.0
        };
        let cos_u = det::cos(uv.x * PI / 180.0);
        let sin_u = det::sin(uv.x * PI / 180.0);

        let n = (hu + 1) * (hv + 1);
        let d = d
            .get_mut(..n)
            .ok_or_else(|| SolidError::invalid_input(OP_EVAL_STEP, "derivative array too short"))?;
        let mut set = |i: usize, val: Vec3| {
            if let Some(slot) = d.get_mut(i) {
                *slot = val;
            }
        };

        // evaluate position
        set(0, r_o + r * (cos_u * r_x + sin_u * r_y) + v * s_z);

        // 1st U and V derivatives
        if hu >= 1 {
            set(hv + 1, r * (-sin_u * r_x + cos_u * r_y));
        }
        if hv >= 1 {
            set(1, rv * (cos_u * r_x + sin_u * r_y) + s_z);
        }

        // cross derivative dUV
        if hu >= 1 && hv >= 1 && min_highest >= 2 {
            set(hv + 2, rv * (-sin_u * r_x + cos_u * r_y));
        }

        //  cross derivative dUVV
        if hu >= 1 && hv >= 2 && min_highest >= 3 {
            set(hv + 3, Vec3::ZERO);
        }

        // 2nd U and V derivatives
        if hu >= 2 {
            set(2 * hv + 2, r * (-cos_u * r_x - sin_u * r_y));
        }
        if hv >= 2 {
            set(2, Vec3::ZERO);
        }

        // cross derivative dUUV
        if hu >= 2 && hv >= 1 && min_highest >= 3 {
            set(2 * hv + 3, rv * (-cos_u * r_x - sin_u * r_y));
        }

        // 3rd U and V derivatives
        if hu >= 3 {
            set(3 * hv + 3, r * (sin_u * r_x - cos_u * r_y));
        }
        if hv >= 3 {
            set(3, Vec3::ZERO);
        }

        // The formulas above are per radian; STEP U is in degrees.
        if hu >= 1 {
            scale_step_angular_derivatives(d, hu, hv, true, false)?;
        }
        Ok(())
    }

    /// The point at the STEP parameters `uv` (`EvaluateSTEPPoint`).
    ///
    /// # Errors
    ///
    /// None in practice (those of [`Self::evaluate_step`]).
    pub fn evaluate_step_point(&self, mut uv: Point2) -> Result<Point3> {
        if !self.rev.is_out_of_bounds_enabled() && !self.rev.anal_uv_domain.contains_point(uv, 0.0)
        {
            uv = self.rev.anal_uv_domain.clamp_point(uv);
        }
        let r_o = self.rev.position.origin();
        let r_x = self.rev.position.x_axis();
        let r_y = self.rev.position.y_axis();
        let s_z = self.rev.position.z_axis();
        let v = uv.y;
        let r = self.radius(v);
        let cos_u = det::cos(uv.x * PI / 180.0);
        let sin_u = det::sin(uv.x * PI / 180.0);
        Ok(r_o + r * (cos_u * r_x + sin_u * r_y) + v * s_z)
    }

    // ---- points ---------------------------------------------------------------------

    /// `GetPositivePoint`: a point on the far side of the apex plane (below it for a
    /// positive semi-angle, above for a negative one) reflected through the apex.
    ///
    /// # Errors
    ///
    /// Those of [`Self::apex`].
    pub fn positive_point(&self, k: &Kernel, test_point: Point3) -> Result<PositivePoint> {
        // see if point lies on far side of cone apex (status ignored)
        let apex = self.apex(k)?;
        let z_axis = self.rev.position.z_axis();
        let negate = !apex.is_cylinder
            && ((self.semi_angle_deg > 0.0 && (test_point - apex.point).dot(z_axis) < 0.0)
                || (self.semi_angle_deg < 0.0 && (test_point - apex.point).dot(z_axis) > 0.0));

        // when point is on far side of apex - reflect it through the Apex Point
        let point = if negate {
            2.0 * apex.point - test_point
        } else {
            test_point
        };
        Ok(PositivePoint {
            negated: negate,
            point,
            apex_param: apex.param,
        })
    }

    /// The STEP parameters and location of `point_on_surf` (`STEPInversion`): the point
    /// is mirrored to the positive side of the apex, inverted on the surface of
    /// revolution (rotated into the start plane for the angle, dropped onto the
    /// generator within `tol_3d` for the height), and the height mirrored back. A
    /// point on the axis is a pole, one on the seam a u seam; on a seam the guess picks
    /// the side.
    ///
    /// # Errors
    ///
    /// `SM_ERR` when the point does not drop onto the generator (upstream leaves the
    /// height unset); those of the start-plane transform and the generator solve; for a
    /// non-planar generator, those of the B-spline inversion and the conversions.
    pub fn step_inversion(
        &self,
        k: &Kernel,
        point_on_surf: Point3,
        tol_3d: f64,
        uv_guess: Option<Point2>,
    ) -> Result<ConeStepInversion> {
        // mirror points on the negative side of the apex to the positive side
        let pos = self.positive_point(k, point_on_surf)?;

        // do the conversion (over the cone's own STEP domain: the caller's crAnalDomain
        // is ignored upstream)
        let anal_domain = self.rev.anal_uv_domain;
        let mut inv = self.rev_step_inversion(k, &anal_domain, pos.point, tol_3d, uv_guess)?;

        // when point is on far side of apex - flip the Z coordinate about the apex point
        if pos.negated {
            inv.uv.y = 2.0 * pos.apex_param - inv.uv.y;
        }
        Ok(inv)
    }

    /// Not upstream (#27195): [`Self::step_inversion`]'s parameters and location for a
    /// point the caller built on this surface, without the test that it lies on it
    /// ([`SurfOfRevolution::step_parameters_built_on`], the point mirrored through the
    /// apex and back as there); `None` unless the generator is a planar line, and the
    /// caller then uses the tested inversion ([`Self::step_inversion`]).
    ///
    /// # Errors
    ///
    /// Those of the apex and of [`SurfOfRevolution::step_parameters_built_on`].
    pub fn step_parameters_built_on(
        &self,
        k: &Kernel,
        point_on_surf: Point3,
        tol_3d: f64,
    ) -> Result<Option<ConeStepInversion>> {
        let pos = self.positive_point(k, point_on_surf)?;
        let Some(r) = self.rev.step_parameters_built_on(k, pos.point, tol_3d)? else {
            return Ok(None);
        };
        let mut inv = ConeStepInversion {
            uv: r.uv,
            location: r.location,
            inside: r.inside,
        };
        if pos.negated {
            inv.uv.y = 2.0 * pos.apex_param - inv.uv.y;
        }
        Ok(Some(inv))
    }

    /// Not upstream (#2578): [`Self::step_inversion`] without the cone's domain
    /// ([`SurfOfRevolution::step_inversion_unbounded`] on the base parts, the point
    /// mirrored through the apex and back as there); a non-planar generator inverts
    /// over the cone's maximum analytic domain.
    ///
    /// # Errors
    ///
    /// Those of [`SurfOfRevolution::step_inversion_unbounded`], of the apex and, for a
    /// non-planar generator, of [`Self::step_inversion`]'s general branch.
    pub fn step_inversion_unbounded(
        &self,
        k: &Kernel,
        point_on_surf: Point3,
        tol_3d: f64,
    ) -> Result<(Point2, LocationType)> {
        let pos = self.positive_point(k, point_on_surf)?;
        let (mut uv, location) = if self.rev.planar_generator {
            self.rev.step_inversion_unbounded(k, pos.point, tol_3d)?
        } else {
            let domain = self.step_inversion_unbounded_domain(k)?;
            let r = self.rev_step_inversion(k, &domain, pos.point, tol_3d, None)?;
            (r.uv, r.location)
        };
        if pos.negated {
            uv.y = 2.0 * pos.apex_param - uv.y;
        }
        Ok((uv, location))
    }

    /// The STEP domain [`Self::step_inversion_unbounded`] searches for a non-planar
    /// generator: the cone's own [`Self::max_analytic_domain`], which stops at the apex
    /// (the point is already mirrored onto that nappe), not the base surface of
    /// revolution's, which runs on over the far one.
    fn step_inversion_unbounded_domain(&self, k: &Kernel) -> Result<Extent2d> {
        self.max_analytic_domain(k)
    }

    /// `SmSurfOfRevolution::STEPInversion` on the cone's base parts
    /// ([`SurfOfRevolution::step_inversion_with_outputs`], unit
    /// `surface.surf_of_revolution_p2`), over the cone's STEP domain. A non-planar
    /// generator (a cone record read with that flag) converts through the cone's own
    /// `ConvertUVFromSTEPToNURBS` / `ConvertUVFromNURBSToSTEP`, which upstream calls
    /// virtually.
    fn rev_step_inversion(
        &self,
        k: &Kernel,
        anal_domain: &Extent2d,
        point_on_surf: Point3,
        tol_3d: f64,
        uv_guess: Option<Point2>,
    ) -> Result<ConeStepInversion> {
        let rev = &self.rev;
        let r = if rev.planar_generator {
            rev.step_inversion_with_outputs(k, anal_domain, point_on_surf, tol_3d, uv_guess)?
        } else {
            rev.step_inversion_non_planar(
                k,
                anal_domain,
                point_on_surf,
                tol_3d,
                uv_guess,
                None,
                |uv| self.convert_uv_from_step_to_nurbs(k, uv),
                |uv| self.convert_uv_from_nurbs_to_step(k, uv),
            )?
        };
        Ok(ConeStepInversion {
            uv: r.uv,
            location: r.location,
            inside: r.inside,
        })
    }

    // ---- transform ------------------------------------------------------------------

    /// Moves the cone by `rotate_n_move` after an optional uniform scale about the
    /// origin (`Transform`): nothing for the identity; the base surface of revolution
    /// is transformed, the base radius and height domain scaled, and a generator line
    /// whose STEP span no longer matches the height span gets the semi-angle's speed
    /// and the height domain.
    ///
    /// # Errors
    ///
    /// `SM_ERR` for a non-uniform or non-positive scale; [`SolidError::Unported`]
    /// from `SmSurfOfRevolution::Transform` (whose other statuses upstream ignores).
    pub fn transform(
        &mut self,
        k: &Kernel,
        rotate_n_move: &Axis2Placement,
        opt_scale: Option<Vec3>,
    ) -> Result<()> {
        self.transform_notifying(k, rotate_n_move, opt_scale, &mut |_| Ok(()))
    }

    /// [`Cone::transform`] with the edit notifications of the base surface of revolution's NURB transform sent through
    /// `notify`.
    ///
    /// # Errors
    ///
    /// Those of [`Cone::transform`] and of `notify`.
    pub(crate) fn transform_notifying(
        &mut self,
        k: &Kernel,
        rotate_n_move: &Axis2Placement,
        opt_scale: Option<Vec3>,
        notify: &mut EditNotify<'_>,
    ) -> Result<()> {
        let identity_scale = Vec3::new(1.0, 1.0, 1.0);

        // no work - identity transform
        if rotate_n_move.is_identity(EFF_ZERO)
            && opt_scale.is_none_or(|s| s.approx_eq(identity_scale))
        {
            return Ok(());
        }

        // Check input and get scaling value - allow only uniform scaling.
        let mut scale = 1.0;
        if let Some(s) = opt_scale {
            if !are_same(s.x, s.y) || !are_same(s.x, s.z) || s.x < EFF_ZERO {
                // Unable to scale analytical surfaces non-uniformly
                return Err(SolidError::surface(
                    OP_TRANSFORM,
                    SurfaceFailure::ScaleNotUniform,
                ));
            }
            scale = s.x;
        }

        // finish the call in the parent function (status ignored upstream), whose
        // polar-converter rebuild reaches the cone's iso curves (the virtual
        // CreateIsoParametricCurve)
        let inside_out = self.inside_out;
        ignore_status(self.rev.transform_using(
            k,
            rotate_n_move,
            opt_scale,
            &|s, k, p, t| Ok(cone_iso_curve(s, inside_out, k, p, t, None, false)?.curve),
            notify,
        ))?;

        // update cone size
        self.base_radius *= scale;

        // Our analytical v-domain is a linear distance, so we have to scale it.
        if (scale - 1.0).abs() > EFF_ZERO {
            // Scale it about v==0: that's where the base is.
            let mut domain_v = self.rev.anal_uv_domain.v_interval();
            domain_v.scale(scale);
            self.rev.anal_uv_domain.set_v_interval(&domain_v);
        }

        // change the GenCurve so that it shares the same analytic domain as the
        // height domain and has a LineScale determined by the semi-angle
        let v_ivl = self.rev.anal_uv_domain.v_interval();
        let semi_angle_deg = self.semi_angle_deg;
        if let Some(CurveKind::Line(gen_line)) = self.rev.gen_curve.as_mut().map(Curve::kind_mut) {
            let mut scaled_zero = EFF_ZERO * (1.0 + v_ivl.length());
            // (WR-713: also when the transform scales: an interval whose ends are both
            // infinite parameters keeps its length (`Extent1d::scale` leaves them), so
            // upstream left the scaled line's speed, and the generator's parameter was no
            // longer the height (an unbounded cylinder, or a cone whose apex lies beyond
            // the infinite parameter: its apex parameter off by the scale))
            if (scale - 1.0).abs() > EFF_ZERO
                || !are_same_to_tol(
                    v_ivl.length(),
                    gen_line.step_interval().length(),
                    scaled_zero,
                )
            {
                let angle_rad = deg2rad(semi_angle_deg);
                let speed = 1.0 / det::cos(angle_rad);
                let line_scale = gen_line.line_scale();
                scaled_zero = EFF_ZERO * (1.0 + line_scale);
                if !are_same_to_tol(line_scale, speed, scaled_zero) {
                    // Don't call SetCanonical: that recreates m_pNurb.
                    gen_line.set_line_scale(speed);
                    gen_line.set_analytic_domain(v_ivl);
                }
            } else {
                // (Not upstream, #3386: a rigid motion rebuilt the generator's step from
                // its moved ends, which rounds by an ulp of the distance moved, so a cone
                // moved 1e5 away kept a speed 1.8e-11 off 1/cos of its half angle and
                // failed "Bad Cone Line Scale". `Line::transform` still does so for a line
                // used only between its steps 0 and 1 (tangency-labs/solidcraft#34135). A
                // speed off by more than the check's own rounding term is the semi-angle's
                // again; the domain already has the height domain's length.)
                let speed = 1.0 / det::cos(deg2rad(semi_angle_deg));
                let line_scale = gen_line.line_scale();
                if !are_same_to_tol(line_scale, speed, EFF_ZERO * (1.0 + line_scale)) {
                    gen_line.set_line_scale(speed);
                }
            }
        }
        Ok(())
    }

    // ---- database -------------------------------------------------------------------

    /// Reads a cone (or, with `cylinder`, a cylinder, which has no data of its own)
    /// (`ReadFromDB`): the base radius, semi-angle and inside-out flag, then the
    /// surface of revolution.
    ///
    /// # Errors
    ///
    /// Those of the binary reads and of the surface of revolution record
    /// ([`SurfOfRevolution::read_from_db`]).
    pub fn read_from_db(
        k: &Kernel,
        db: &mut DatabaseReader,
        version: u64,
        cylinder: bool,
    ) -> Result<Self> {
        // init output object
        let mut cone = Self::empty(cylinder);

        // file type
        if db.file_type() == FileType::Ascii {
            if let Some(v) = db
                .in_stream_mut()
                .and_then(crate::topology::database_io::InputStream::extract_double)
            {
                cone.base_radius = v;
            }
            db.go_to_next_line();
            if let Some(v) = db
                .in_stream_mut()
                .and_then(crate::topology::database_io::InputStream::extract_double)
            {
                cone.semi_angle_deg = v;
            }
            db.go_to_next_line();
            if let Some(v) = db
                .in_stream_mut()
                .and_then(crate::topology::database_io::InputStream::extract_int)
            {
                cone.inside_out = v != 0;
            }
            db.go_to_next_line();
        } else {
            cone.base_radius = db.read_double()?;
            cone.semi_angle_deg = db.read_double()?;
            cone.inside_out = db.read_boolean()? != 0;
        }

        // read the parent object
        cone.rev = SurfOfRevolution::read_from_db(k, db, version)?;

        // all done
        Ok(cone)
    }
}

// ---- sm_TotalCoincidenceChecker ------------------------------------------------------

/// Whether two lines or two circles coincide over the given domains
/// (`sm_TotalCoincidenceChecker`; `tol` is converted as upstream's `SmApproxTol3d`
/// parameter: its magnitude, `SM_USE_DEFAULT` half the zone tolerance): equal curves
/// are coincident and not reversed;
/// curves of different types are not coincident. Lines coincide when their ends match
/// within `tol` in the same or the opposite order. Circles must match at both ends
/// (closed curves: the first derivatives decide the sense) and at the middle (dropped
/// onto the other circle when reversed). `reversed` stays `UNSURE` (`None`) unless
/// coincident.
///
/// # Errors
///
/// Those of the evaluations and of the curve comparison.
pub fn total_coincidence_checker(
    k: &Kernel,
    this: &Curve,
    this_domain: &Extent1d,
    other: &Curve,
    other_domain: &Extent1d,
    tol: f64,
) -> Result<Coincidence> {
    // the `const SmApproxTol3d` parameter (callers pass a double: `fabs`, and
    // `SM_USE_DEFAULT` becomes half the zone tolerance)
    let tol = approx_tol3d(k, tol);

    // Init return flags for no coincidence.
    let none = Coincidence {
        coincident: false,
        reversed: None,
    };

    // First try equality operator.
    if this.approx_eq(k, other)? {
        return Ok(Coincidence {
            coincident: true,
            reversed: Some(false),
        });
    }

    if this.type_code() != other.type_code() {
        return Ok(none);
    }

    // Using end points, set bRev flag, and quit if not coincident (statuses ignored).
    let pt00 = this.evaluate_point(k, this_domain.min())?;
    let mut pt01 = this.evaluate_point(k, this_domain.max())?;
    let pt10 = other.evaluate_point(k, other_domain.min())?;
    let mut pt11 = other.evaluate_point(k, other_domain.max())?;

    let dist_s_s = pt00.distance(pt10);
    let dist_s_e = pt00.distance(pt11);

    if this.is_kind_of(LINE_TYPE) {
        let dist_e_e = pt01.distance(pt11);
        if dist_s_s < tol && dist_e_e < tol {
            return Ok(Coincidence {
                coincident: true,
                reversed: Some(false),
            });
        }
        let dist_e_s = pt01.distance(pt10);
        if dist_s_e < tol && dist_e_s < tol {
            return Ok(Coincidence {
                coincident: true,
                reversed: Some(true),
            });
        }
        return Ok(none);
    }

    // Not a line.  If not a circle, return no coincidence.
    if !this.is_kind_of(CIRCLE_TYPE) {
        return Ok(none);
    }

    let rev = if dist_s_s < tol && dist_s_e < tol {
        // Start pt 1 coinc with both start pt2 and end pt2: crv 2 is closed.
        let dist_e_s = pt01.distance(pt10);
        if dist_e_s > tol {
            return Ok(none);
        }

        // Both curves closed, same endpoints.  Check 1st derivs for orientation.
        let pv1 = this.evaluate(k, this_domain.min(), 1, true, true)?;
        let pv2 = other.evaluate(k, other_domain.min(), 1, true, true)?;
        let d1 = pv1.get(1).copied().unwrap_or(Vec3::ZERO);
        let d2 = pv2.get(1).copied().unwrap_or(Vec3::ZERO);
        let dot = d1.dot(d2);
        dot < -EFF_ZERO
    } else if dist_s_s < tol {
        // Start points coincident, start/end not.  Check end points.
        let dist_e_e = pt01.distance(pt11);
        if dist_e_e > tol {
            return Ok(none);
        }
        false
    } else if dist_s_e < tol {
        // Start pt 1 == end pt 2, start pt 2 distinct.
        let dist_e_s = pt01.distance(pt10);
        if dist_e_s > tol {
            return Ok(none);
        }
        true
    } else {
        // No endpoint coincidence.
        return Ok(none);
    };

    // Check interior.  For circles, one interior point is sufficient.
    pt01 = this.evaluate_point(k, this_domain.evaluate(0.5))?;

    // If reversed, parameterization could vary.
    let t2 = other_domain.evaluate(0.5);
    let dist = if rev {
        // (DropPoint's status ignored: a failure leaves bOk FALSE)
        match ignored(other.drop_point(
            k,
            other_domain,
            pt01,
            None,
            tol,
            Some(t2),
            SolverOperation::Intersect,
        ))? {
            Some(d) if d.success => d.distance,
            _ => BIG_DOUBLE,
        }
    } else {
        pt11 = other.evaluate_point(k, t2)?;
        pt01.distance(pt11)
    };

    if dist > tol {
        return Ok(none);
    }

    // All good: coincident curves.
    Ok(Coincidence {
        coincident: true,
        reversed: Some(rev),
    })
}

/// Not upstream: the content digest ([`crate::geom::content`]).
impl crate::geom::content::Content for Cone {
    fn content(&self, d: &mut crate::geom::content::Digest) -> Option<()> {
        let Self {
            rev,
            base_radius,
            semi_angle_deg,
            inside_out,
            cylinder,
        } = self;
        d.tag(0xC0E);
        rev.content(d)?;
        d.f64(*base_radius);
        d.f64(*semi_angle_deg);
        d.bool(*inside_out);
        d.bool(*cylinder);
        Some(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::curve::curve::p2::ELLIPSE_TYPE;
    use crate::error::SM_ERR;

    fn k() -> Kernel {
        Kernel::default()
    }

    fn std_placement() -> Axis2Placement {
        Axis2Placement::new(Vec3::ZERO, Vec3::X, Vec3::Y)
    }

    /// `SmCone::CreateCanonical(1, 2, 3)` (`TestSmGeneral.cpp`).
    fn cone123() -> Cone {
        Cone::create_canonical(&k(), &std_placement(), 1.0, 2.0, 3.0, false, false).unwrap()
    }

    fn close(a: Vec3, b: Vec3) -> bool {
        a.distance(b) < 1e-12
    }

    /// A leaning side is crossed where its circles say. The cone of radii 6 at z = 0 and 2 at
    /// z = 8 (radius `6 - z / 2`, its apex at z = 12): a level line at height z and `y` beside
    /// the axis crosses at `±√(R² - y²)`, a line along the axis at `x` beside it once, at
    /// `z = 12 - 2 |x|`, and one that passes over the apex or beside the side never. A line that
    /// touches the side, or runs along it, is a solve's.
    #[test]
    fn a_line_crosses_a_cone_where_its_circles_say() {
        let placement = Axis2Placement::new(Vec3::new(3.0, -2.0, 5.0), Vec3::X, Vec3::Y);
        let half = det::atan(0.5).to_degrees();
        let base = placement.origin();
        let cone = crate::primitive::api_primitives::create_cone_surface(&k(), base, 6.0, 2.0, 8.0)
            .unwrap();
        assert!((cone.semi_angle_deg().abs() - half).abs() < 1e-9);
        let near = |got: Option<Vec<f64>>, want: &[f64]| {
            let got = got.unwrap();
            assert_eq!(got.len(), want.len(), "{got:?} {want:?}");
            for (g, w) in got.iter().zip(want) {
                assert!((g - w).abs() < 1e-10, "{got:?} {want:?}");
            }
        };
        let cross = |o: Vec3, d: Vec3| cone.line_crossings(base + o, d * (1.0 / d.length()), 1e-3);
        for i in 0..=16 {
            let z = 0.5 * f64::from(i);
            let r = 6.0 - 0.5 * z;
            for y in [0.0, -0.7, 1.9] {
                let half = (r * r - y * y).sqrt();
                let o = Vec3::new(-40.0, y, z);
                near(cross(o, Vec3::X), &[40.0 - half, 40.0 + half]);
            }
            let up = Vec3::new(0.0, r, -30.0);
            near(cross(up, Vec3::Z), &[30.0 + z]);
            near(cross(up + Vec3::Z * 60.0, Vec3::Z * -1.0), &[30.0 - z]);
        }
        near(cross(Vec3::new(-40.0, 0.0, 12.1), Vec3::X), &[]);
        near(cross(Vec3::new(-40.0, 5.1, 2.0), Vec3::X), &[]);
        // past the apex only the mirrored side is there, which no face of this cone is on
        near(cross(Vec3::new(-40.0, 0.0, 20.0), Vec3::X), &[]);
        assert_eq!(cross(Vec3::new(-40.0, 5.0, 2.0), Vec3::X), None);
        assert_eq!(cross(Vec3::new(-40.0, 0.0, 12.0), Vec3::X), None);
        assert_eq!(
            cross(Vec3::new(6.0, 0.0, 0.0), Vec3::new(-0.5, 0.0, 1.0)),
            None
        );
        // beside the apex of a wide cone, where the radius is a hundred millionth of the base's
        let wide =
            crate::primitive::api_primitives::create_cone_surface(&k(), base, 5.0e4, 1.0, 99_998.0)
                .unwrap();
        let at = wide
            .line_crossings(base + Vec3::new(0.0005, 0.0, -20.0), Vec3::Z, 1e-5)
            .unwrap();
        assert!(
            at.len() == 1 && (at[0] - 100_019.999).abs() < 1e-8,
            "{at:?}"
        );
        // slanted lines: on the side at every crossing, and the sign of `ρ - R` changes nowhere
        // else
        let mut counts = [0; 3];
        for i in -12..=12 {
            for j in -8..=8 {
                let o = Vec3::new(-17.0, 4.0, 1.5 * f64::from(j));
                let to = Vec3::new(1.0, 0.61 * f64::from(i), 4.0);
                let d = (to - o) * (1.0 / (to - o).length());
                let Some(at) = cross(o, d) else {
                    continue;
                };
                let past = |t: f64| {
                    let p = o + d * t;
                    (p.x * p.x + p.y * p.y).sqrt() - (6.0 - 0.5 * p.z)
                };
                for &t in &at {
                    assert!(past(t).abs() < 1e-10, "{o:?} {d:?}: {at:?}");
                }
                let changes = (-20_000..20_000)
                    .map(|n| 0.01 * f64::from(n))
                    .filter(|&t| (past(t) < 0.0) != (past(t + 0.01) < 0.0))
                    .count();
                let within = at.iter().filter(|t| t.abs() < 200.0).count();
                assert_eq!(changes, within, "{o:?} {d:?}: {at:?}");
                counts[at.len()] += 1;
            }
        }
        assert!(counts[0] > 5 && counts[2] > 50, "{counts:?}");
    }

    /// The smallest radius of a cone's plane sections against each conic's own form, for a cone
    /// of half angle 45 degrees with its apex at the origin (x² + y² = z²): square to the axis at
    /// a height `c`, a circle of radius `c`; along the axis, `c` beside it, the hyperbola
    /// z² = x² + c², of radius `c` at its vertex; along a generator, z = y + c, the parabola
    /// x² = 2 c y + c², whose own plane stretches y by √2, so of radius c / √2; and leaning by 1
    /// in 2, z = y / 2 + c, an ellipse of half axes (4 c / 3) √(5) / 2 and 2 c / √3, its square
    /// over the other 2 c / √5. Through the apex there is no conic.
    #[test]
    fn a_plane_section_of_a_cone_turns_no_tighter_than_its_semi_latus_rectum() {
        let k = k();
        let cone = Cone::create_canonical(&k, &std_placement(), 1.0, 2.0, 1.0, false, false);
        let cone = cone.unwrap();
        assert!((cone.tan_semi_angle().abs() - 1.0).abs() < 1e-15);
        let apex = cone.apex(&k).unwrap().point;
        for c in [3e-5, 0.2, 40.0] {
            let root = |x: f64| x.sqrt();
            for (point, normal, radius) in [
                (Vec3::Z * c, Vec3::Z, c),
                (Vec3::X * c, Vec3::X, c),
                (Vec3::Z * c, Vec3::new(0.0, -1.0, 1.0), c / root(2.0)),
                (Vec3::Z * c, Vec3::new(0.0, -0.5, 1.0), 2.0 * c / root(5.0)),
            ] {
                let normal = normal / normal.length();
                let conic = cone.section(&k, apex + point, normal).unwrap();
                let got = conic.unwrap().least_radius();
                assert!(
                    (got - radius).abs() < 1e-11 * (1.0 + c),
                    "{got} for {radius}"
                );
            }
        }
        for normal in [Vec3::X, Vec3::Z] {
            assert_eq!(cone.section(&k, apex, normal).unwrap(), None);
        }
    }

    /// The exact radius of the same sections away from their tips, `s` to one side: a circle's
    /// own everywhere, and `r (1 + (s / r)²)^(3/2)` on a parabola of radius `r` at its vertex;
    /// on the hyperbola z² = s² + c², `(z² + s²)^(3/2) / c²`.
    #[test]
    fn a_plane_section_of_a_cone_has_its_conics_radius_at_each_point() {
        let k = k();
        let cone = Cone::create_canonical(&k, &std_placement(), 1.0, 2.0, 1.0, false, false);
        let cone = cone.unwrap();
        let apex = cone.apex(&k).unwrap().point;
        let to_three_halves = |x: f64| x * x.sqrt();
        for (c, s) in [(3e-5, 1e-3), (0.2, 0.15), (40.0, 7.0)] {
            let (r, z) = (c / 2.0_f64.sqrt(), (s * s + c * c).sqrt());
            let y = (s * s - c * c) / (2.0 * c);
            let half = Vec3::new(0.6 * c, 0.8 * c, c);
            for (on, normal, radius) in [
                (half, Vec3::Z, c),
                (
                    Vec3::new(c, s, z),
                    Vec3::X,
                    to_three_halves(z * z + s * s) / (c * c),
                ),
                (
                    Vec3::new(s, y, y + c),
                    Vec3::new(0.0, -1.0, 1.0),
                    r * to_three_halves(1.0 + (s / r) * (s / r)),
                ),
            ] {
                let normal = normal / normal.length();
                let conic = cone.section(&k, apex + on, normal).unwrap().unwrap();
                let got = conic.radius_at(apex + on);
                assert!((got / radius - 1.0).abs() < 1e-7, "{got} for {radius}");
            }
        }
    }

    /// Cylinders of radius 3 about the z axis, their form 10 or 1000 high, against written ones
    /// off by hand-picked amounts either side of 1e-12: an axis tilted by 5e-14 is 5e-13 away at
    /// a height of 10 and 5e-11 at 1000. The same amounts count 100 m from the origin, where a
    /// coordinate's last digit is 1.5e-11.
    #[test]
    fn a_cylinder_is_the_written_one_to_the_kernels_zero_over_its_form() {
        let along = |origin: Vec3, z: Vec3| Axis2Placement::new(origin, Vec3::X, z.cross(Vec3::X));
        let tilted_at = |origin: Vec3, by: f64| {
            let x = Vec3::new(1.0, 0.0, -by);
            Axis2Placement::new(origin, x, Vec3::Y)
        };
        let tilted = |by: f64| tilted_at(Vec3::ZERO, by);
        let up = along(Vec3::ZERO, Vec3::Z);
        let raised = along(Vec3::new(0.0, 0.0, 7.0), Vec3::Z);
        let moved = along(Vec3::new(2e-12, 0.0, 0.0), Vec3::Z);
        let far = Vec3::new(100_000.0, -200_000.0, 50_000.0);
        let up_far = along(far, Vec3::Z);
        for (height, own, written, radius, same) in [
            (10.0, up, up, 3.0, true),
            (10.0, up, along(Vec3::ZERO, -Vec3::Z), 3.0, true),
            (10.0, up, raised, 3.0, true),
            (10.0, up, up, 3.0 + 5e-13, true),
            (10.0, up, up, 3.0 + 2e-12, false),
            (10.0, up, moved, 3.0, false),
            (10.0, up, tilted(5e-14), 3.0, true),
            (1000.0, up, tilted(5e-14), 3.0, false),
            (10.0, up_far, up_far, 3.0, true),
            (10.0, up_far, tilted_at(far, 5e-14), 3.0, true),
            (10.0, up_far, tilted_at(far, 2e-13), 3.0, false),
        ] {
            let made = Cone::create_canonical_bounded_cylinder(&k(), &own, 3.0, 0.0, 360.0, height)
                .unwrap();
            let form = made.rev().base();
            let got = made.is_cylinder_over(&written, radius, form);
            assert_eq!(
                got, same,
                "height {height}, radius {radius}, {own:?}, {written:?}"
            );
        }
        assert!(!cone123().is_cylinder_over(&up, 1.0, cone123().rev().base()));
    }

    #[test]
    fn canonical_cone_shape() {
        let c = cone123();
        assert!(!c.is_cylinder());
        assert!((c.semi_angle_deg() - det::atan2(1.0f64, 3.0).to_degrees()).abs() < 1e-12);
        assert!((c.bot_radius() - 1.0).abs() < 1e-12);
        assert!((c.top_radius() - 2.0).abs() < 1e-12);
        assert_eq!(c.type_code(), CONE_TYPE);
        assert_eq!(c.type_string(), "SmCone_TYPE");
        assert_eq!(c.class_string(), "SmCone");
        assert!(c.is_kind_of(CONE_TYPE).unwrap());
        assert!(!c.is_kind_of(CYLINDER_TYPE).unwrap());
        assert!(c.rev().have_polar_conversion());
        let p = c.evaluate_step_point(Point2::new(0.0, 1.5)).unwrap();
        assert!(close(p, Vec3::new(1.5, 0.0, 1.5)));
        let p = c.evaluate_step_point(Point2::new(90.0, 3.0)).unwrap();
        assert!(close(p, Vec3::new(0.0, 2.0, 3.0)));
        assert!((c.height(&k()).unwrap() - 3.0).abs() < 1e-12);
        let apex = c.apex(&k()).unwrap();
        assert!(!apex.is_cylinder);
        assert!((apex.param + 3.0).abs() < 1e-12);
    }

    /// The distance lower bound is at most the distance to every point of the cone carried on
    /// past its domain (sampled densely, both nappes), zero up to rounding on the cone, and the
    /// closed form on the axis: for cones, a cylinder and a tilted, moved frame.
    #[test]
    fn the_distance_lower_bound_is_below_every_point_of_the_unbounded_cone() {
        let tilted = Axis2Placement::new(
            Vec3::new(10.0, -4.0, 7.5),
            Vec3::new(0.6, 0.8, 0.0),
            Vec3::new(-0.8, 0.6, 0.0),
        );
        let cones = [
            cone123(),
            Cone::create_canonical(&k(), &tilted, 2.0, 0.5, 4.0, false, true).unwrap(),
            Cone::create_canonical_cylinder(&k(), &tilted, 3.0).unwrap(),
        ];
        for mut c in cones {
            c.set_out_of_bounds_enabled(true);
            let on = |u: f64, v: f64| c.evaluate_step_point(Point2::new(u, v)).unwrap();
            for (i, p) in [
                Vec3::new(0.3, 0.2, 0.1),
                Vec3::new(5.0, -3.0, 2.0),
                Vec3::new(-1.0, 4.0, -6.0),
                Vec3::new(12.0, -2.0, 9.0),
                Vec3::new(10.0, -4.0, 7.5),
            ]
            .into_iter()
            .enumerate()
            {
                let bound = c.distance_lower_bound(p).unwrap();
                let mut least = f64::INFINITY;
                for a in 0..720 {
                    for b in 0..=800 {
                        let q = on(f64::from(a) * 0.5, -20.0 + f64::from(b) * 0.05);
                        least = least.min(p.distance(q));
                    }
                }
                assert!(bound <= least + 1e-12, "{i}: bound {bound} past {least}");
                assert!(bound >= 0.0);
            }
            for (u, v) in [(0.0, 0.0), (33.0, 1.7), (271.0, -8.0)] {
                let q = on(u, v);
                assert!(c.distance_lower_bound(q).unwrap() < 1e-12);
                assert!(!c.misses_by(q, 1e-7));
            }
        }
        // on the axis at the frame's origin: |R(0)| cos α from the cone through (1, 0, 0)
        // and (2, 0, 3)
        let c = cone123();
        let cos = 3.0 / 10.0_f64.sqrt();
        assert!((c.distance_lower_bound(Point3::ZERO).unwrap() - cos).abs() < 1e-12);
        assert!(c.misses_by(Point3::ZERO, 0.9 * cos));
        assert!(!c.misses_by(Point3::ZERO, cos));
    }

    /// Two cones that lean alike keep the distance of their lines, whichever way each axis points;
    /// others are nearest at an end of the heights. Nothing is told of two axes, or through an apex.
    #[test]
    fn cones_about_one_axis_keep_the_distance_of_their_lines() {
        let frame = |origin: Vec3, up: f64| {
            Axis2Placement::new(origin, Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, up, 0.0))
        };
        let cone = |origin: Vec3, up: f64, bottom: f64, top: f64, height: f64| {
            let frame = frame(origin, up);
            Cone::create_canonical(&k(), &frame, bottom, top, height, false, false).unwrap()
        };
        let at = |x: f64, z: f64| Vec3::new(x, 0.0, z);
        let own = cone(at(0.0, 0.0), 1.0, 20.0, 40.0, 20.0);
        // its inset by 6: the same line, 6 sqrt(2) nearer to the axis
        let inner = 20.0 - 6.0 * 2.0_f64.sqrt();
        let whole = (0.0, 20.0);
        for inset in [
            cone(at(0.0, 0.0), 1.0, inner, inner + 20.0, 20.0),
            cone(at(0.0, 20.0), -1.0, inner + 20.0, inner, 20.0),
        ] {
            assert!(own.clears_about_its_axis(&inset, whole, 5.999_999));
            assert!(!own.clears_about_its_axis(&inset, whole, 6.0));
            assert!(inset.clears_about_its_axis(&own, whole, 5.999_999));
            // down to its apex, and past it, where the far side comes nearer
            assert!(own.clears_about_its_axis(&inset, (0.1 - inner, 20.0), 5.999_999));
            assert!(!own.clears_about_its_axis(&inset, (-0.1 - inner, 20.0), 1.0));
        }
        // a cylinder of radius 16 beside it is nearest at the bottom, by 4 cos 45
        let round = cone(at(0.0, 0.0), 1.0, 16.0, 16.0, 20.0);
        assert!(own.clears_about_its_axis(&round, whole, 2.828));
        assert!(!own.clears_about_its_axis(&round, whole, 2.829));
        // one of radius 30 crosses it halfway up
        let across = cone(at(0.0, 0.0), 1.0, 30.0, 30.0, 20.0);
        assert!(!own.clears_about_its_axis(&across, whole, 0.0));
        assert!(own.clears_about_its_axis(&across, (0.0, 9.0), 0.7));
        // a thousandth beside the axis, and none told for a height that is not a number
        let beside = cone(at(1e-3, 0.0), 1.0, inner, inner + 20.0, 20.0);
        assert!(!own.clears_about_its_axis(&beside, whole, 1.0));
        assert!(!own.clears_about_its_axis(&round, (f64::NAN, 20.0), 1.0));
    }

    #[test]
    fn step_nurbs_round_trip_and_points() {
        for (swap, inside) in [(false, false), (true, false), (false, true), (true, true)] {
            let c = Cone::create_canonical(&k(), &std_placement(), 1.0, 2.0, 3.0, swap, inside)
                .unwrap();
            for step in [Point2::new(37.0, 0.5), Point2::new(250.0, 2.5)] {
                let nurb = c.convert_uv_from_step_to_nurbs(&k(), step).unwrap();
                let back = c.convert_uv_from_nurbs_to_step(&k(), nurb).unwrap();
                assert!((back - step).length() < 1e-9, "{swap} {inside}");
                let p = c.evaluate_point(&k(), nurb).unwrap();
                let q = c.evaluate_step_point(step).unwrap();
                assert!(p.distance(q) < 1e-9);
            }
        }
    }

    #[test]
    fn iso_curves_are_circles_and_lines() {
        let c = cone123();
        let dom = c.rev().base().natural_uv_domain();
        let circle = c
            .create_iso_parametric_curve(
                &k(),
                SurfParamType::V,
                dom.v_interval().mid(),
                None,
                false,
            )
            .unwrap();
        assert!(circle.curve.is_kind_of(CIRCLE_TYPE));
        let line = c
            .create_iso_parametric_curve(&k(), SurfParamType::U, dom.u_interval().mid(), None, true)
            .unwrap();
        assert!(line.curve.is_kind_of(LINE_TYPE));
        assert!(line.uv_iso_curve.is_some());
        assert!(!line.curve.is_kind_of(ELLIPSE_TYPE));
    }

    /// A reference point beyond a cone's end but within the tolerance (#1067, UB-87): the
    /// inversion of the point finds no solution, and upstream builds the circle at a height it
    /// never set. The circle is at the end instead. Inside the end, or beyond the tolerance, it
    /// is as upstream.
    #[test]
    fn iso_circle_beyond_the_end_within_tolerance_is_at_the_end() {
        for (swap_uv, inside_out) in [(false, false), (true, false), (false, true), (true, true)] {
            let c = Cone::create_canonical_with_semi_angle(
                &k(),
                &std_placement(),
                0.5,
                70.0,
                Some(1.0),
                swap_uv,
                inside_out,
            )
            .unwrap();
            let tol = 1e-3;
            let height_of = |z: f64| {
                let circle = c
                    .create_iso_circle_from_point(&k(), Vec3::new(c.radius(z), 0.0, z), tol)
                    .unwrap_or_else(|e| panic!("z = {z}: {e:?}"))?;
                let start = circle
                    .evaluate_point(&k(), circle.natural_interval().min())
                    .unwrap();
                // the circle lies on the cone: its radius is the cone's at its height
                let radius = (start.x * start.x + start.y * start.y).sqrt();
                assert!(
                    (radius - c.radius(start.z)).abs() < 1e-9,
                    "z = {z}: circle at {start:?}"
                );
                Some(start.z)
            };
            for (z, want) in [
                (0.9995, 0.9995),
                (1.0, 1.0),
                (1.0005, 1.0),
                (1.000684, 1.0),
                (1.0009, 1.0),
            ] {
                let got = height_of(z).unwrap_or_else(|| panic!("z = {z}: no circle"));
                assert!((got - want).abs() < 1e-9, "z = {z}: circle at height {got}");
            }
            assert!(height_of(1.002).is_none());
        }
    }

    #[test]
    fn iso_circle_from_point() {
        let c = cone123();
        let circle = c
            .create_iso_circle_from_point(&k(), Vec3::new(5.0, 0.0, 1.5), 1e-9)
            .unwrap()
            .unwrap();
        assert!(circle.is_kind_of(CIRCLE_TYPE));
        // above the cone: no circle
        assert!(c
            .create_iso_circle_from_point(&k(), Vec3::new(5.0, 0.0, 4.0), 1e-9)
            .unwrap()
            .is_none());
    }

    #[test]
    fn step_inversion_and_positive_point() {
        let c = cone123();
        let p = c.evaluate_step_point(Point2::new(120.0, 1.25)).unwrap();
        let inv = c.step_inversion(&k(), p, 1e-9, None).unwrap();
        assert!(inv.inside);
        assert_eq!(inv.location, LocationType::Interior);
        assert!((inv.uv - Point2::new(120.0, 1.25)).length() < 1e-9);

        // the far side of the apex of an infinite 45 degree cone
        let c45 = Cone::create_canonical_with_semi_angle(
            &k(),
            &std_placement(),
            0.0,
            45.0,
            None,
            false,
            false,
        )
        .unwrap();
        let pp = c45.positive_point(&k(), Vec3::new(1.0, 0.0, -1.0)).unwrap();
        assert!(pp.negated);
        assert!(close(pp.point, Vec3::new(-1.0, 0.0, 1.0)));
        let inv = c45
            .step_inversion(&k(), Vec3::new(1.0, 0.0, -1.0), 1e-9, None)
            .unwrap();
        assert!((inv.uv.y + 1.0).abs() < 1e-9);
    }

    #[test]
    fn a_written_cylinder_uses_one_scale_for_both_radial_axes() {
        let center = Vec3::new(0.0, 0.0, 40.0);
        let x = Vec3::new(0.8178681931579773, 0.5754056122601737, 0.0);
        let y = Vec3::new(-0.5754056122601736, 0.8178681931579772, 0.0);
        let placement = Axis2Placement::from_stored(center, x, y);
        let ordinary = Cone::create_canonical_cylinder(&k(), &placement, 5.0).unwrap();
        assert_ne!(ordinary.canonical().origin.y_axis(), Vec3::Z.cross(x));

        let cylinder =
            Cone::create_canonical_cylinder_from_written_frame(&k(), &placement, 5.0).unwrap();
        let frame = cylinder.canonical().origin;
        assert_eq!(frame.origin(), center);
        assert_eq!(frame.x_axis(), x);
        assert_eq!(frame.y_axis(), Vec3::Z.cross(x));
        assert_eq!(cylinder.canonical().radius, 5.0);

        let tilted = Axis2Placement::new(center, Vec3::Y, Vec3::new(1.0, 0.0, 1.0));
        let ordinary = Cone::create_canonical_cylinder(&k(), &tilted, 5.0).unwrap();
        let written =
            Cone::create_canonical_cylinder_from_written_frame(&k(), &tilted, 5.0).unwrap();
        assert_eq!(written.canonical(), ordinary.canonical());
    }

    #[test]
    fn cylinders() {
        let e = Cone::create_canonical_cylinder(&k(), &std_placement(), 0.0).unwrap_err();
        assert_eq!(e.upstream_status(), Some(SM_ERR));
        assert_eq!(
            e.surface_failure(),
            Some(&SurfaceFailure::RadiusNotPositive)
        );
        assert_eq!(e.kind(), crate::error::ErrorKind::InvalidInput);
        let c = Cone::create_canonical_cylinder(&k(), &std_placement(), 2.0).unwrap();
        assert!(c.is_cylinder() && c.is_cylinder_class());
        assert_eq!(c.type_code(), CYLINDER_TYPE);
        assert_eq!(c.type_string(), "SmCylinder_TYPE");
        assert_eq!(c.class_string(), "SmCylinder");
        assert!(c.is_kind_of(CONE_TYPE).unwrap());
        assert!(c.apex(&k()).unwrap().is_cylinder);
        let d = c.max_analytic_domain(&k()).unwrap();
        // the generator line's maximum domain, not limited at an apex
        assert_eq!(d.min().y, -d.max().y);
        assert!(d.max().y > 0.0);
        // a cone of the same shape is not equal to the cylinder (types differ)
        let cone = Cone::new_bounded(
            Vec3::ZERO,
            Vec3::X,
            Vec3::Y,
            2.0,
            2.0,
            0.0,
            360.0,
            3.0,
            false,
            false,
            false,
        );
        let cyl = Cone::new_cylinder_bounded(
            Vec3::ZERO,
            Vec3::X,
            Vec3::Y,
            2.0,
            0.0,
            360.0,
            3.0,
            false,
            false,
            false,
        );
        assert!(!cone.approx_eq(&cyl));
        assert!(cone.approx_eq(&cone.clone()));
    }

    #[test]
    fn negative_radius_cylinder_has_no_polar_curve() {
        // MakeNurb ignores the polar converter rebuild's failure (a negative radius)
        let mut c = Cone::new_cylinder_bounded(
            Vec3::ZERO,
            Vec3::X,
            Vec3::Y,
            -1.8,
            0.0,
            360.0,
            4.3,
            false,
            false,
            false,
        );
        c.make_nurb(&k()).unwrap();
        assert!(c.rev().polar_curve().is_none());
        assert_eq!(c.height(&k()).unwrap(), 0.0);
        assert!(c
            .convert_uv_from_step_to_nurbs(&k(), Point2::new(10.0, 1.0))
            .is_err());
        let e = c
            .convert_uv_from_nurbs_to_step(&k(), Point2::new(0.5, 0.5))
            .unwrap_err();
        assert_eq!(e.upstream_status(), Some(SM_ERR_NULL_POINTER));
        assert_eq!(e.operation(), OP_TO_STEP);
        // the degenerate sweep iso curve left no polar converter after a successful make
        assert_eq!(e.surface_failure(), Some(&SurfaceFailure::NoPolarConverter));
        assert_eq!(e.kind(), crate::error::ErrorKind::Unsupported);
    }

    #[test]
    fn unbounded_cone_domain_starts_at_apex() {
        let c = Cone::create_canonical_with_semi_angle(
            &k(),
            &std_placement(),
            1.0,
            45.0,
            None,
            false,
            false,
        )
        .unwrap();
        let d = c.rev().step_uv_domain();
        assert!((d.min().y + 1.0).abs() < 1e-12);
        assert_eq!(d.max().y, INFINITE_PARAMETER);
        assert!(c.rev().base().gw_nurb().is_some());
    }

    /// A bounded cylinder's analytic points lie on its radius within its height, its NURB is made,
    /// and a zero height is refused.
    #[test]
    fn bounded_cylinder_shape_and_refusal() {
        let kern = k();
        let c =
            Cone::create_canonical_bounded_cylinder(&kern, &std_placement(), 2.0, 0.0, 90.0, 5.0)
                .unwrap();
        assert!(c.rev().base().gw_nurb().is_some());
        let d = c.rev().step_uv_domain();
        for i in 0..=4 {
            for j in 0..=4 {
                let uv = Point2::new(
                    d.min().x + (d.max().x - d.min().x) * f64::from(i) / 4.0,
                    d.min().y + (d.max().y - d.min().y) * f64::from(j) / 4.0,
                );
                let p = c.evaluate_step_point(uv).unwrap();
                assert!(((p.x * p.x + p.y * p.y).sqrt() - 2.0).abs() < 1e-9);
                assert!(p.z > -1e-9 && p.z < 5.0 + 1e-9);
            }
        }
        assert!(Cone::create_canonical_bounded_cylinder(
            &kern,
            &std_placement(),
            2.0,
            0.0,
            90.0,
            0.0
        )
        .is_err());
    }

    #[test]
    fn statuses_and_unported() {
        let mut c = cone123();
        let e = c
            .adjust_step_uv_domain(&k(), &Extent2d::from_bounds(0.0, -4.0, 360.0, 3.0))
            .unwrap_err();
        assert_eq!(
            e.upstream_status(),
            Some(crate::error::SM_ERR_INVALID_INPUT)
        );
        assert_eq!(e.operation(), OP_ADJUST);
        assert_eq!(e.surface_failure(), Some(&SurfaceFailure::DomainPastApex));
        // the parent's AdjustSTEPUVDomain is ported (surf_of_revolution_p2)
        assert!(c
            .adjust_step_uv_domain(&k(), &Extent2d::from_bounds(0.0, 0.0, 360.0, 1.0))
            .is_ok());
        assert!(c.transform(&k(), &Axis2Placement::IDENTITY, None).is_ok());
        let e = c
            .transform(
                &k(),
                &Axis2Placement::IDENTITY,
                Some(Vec3::new(1.0, 2.0, 1.0)),
            )
            .unwrap_err();
        assert_eq!(e.upstream_status(), Some(SM_ERR));
        assert_eq!(e.operation(), OP_TRANSFORM);
        assert_eq!(e.surface_failure(), Some(&SurfaceFailure::ScaleNotUniform));
        assert_eq!(e.kind(), crate::error::ErrorKind::InvalidInput);
        assert!(c
            .transform(
                &k(),
                &Axis2Placement::IDENTITY,
                Some(Vec3::new(2.0, 2.0, 2.0))
            )
            .is_ok());
        // huge orders fail cleanly
        assert!(c
            .evaluate_step(Point2::new(0.0, 1.0), usize::MAX, 1)
            .is_err());
        assert!(c
            .evaluate(
                &k(),
                Point2::new(0.5, 0.5),
                usize::MAX,
                usize::MAX,
                EvaluateFlags::default()
            )
            .is_err());
    }

    #[test]
    fn read_from_db() {
        let mut db = DatabaseReader::new();
        db.open_for_read(vec![0u8; 5], FileType::Binary);
        let e = Cone::read_from_db(&k(), &mut db, 30, false).unwrap_err();
        assert!(!e.is_unported());
        let mut db = DatabaseReader::new();
        db.open_for_read(b"1.5\n30\n1\n".to_vec(), FileType::Ascii);
        // the surface of revolution record is missing
        assert!(!Cone::read_from_db(&k(), &mut db, 30, true)
            .unwrap_err()
            .is_unported());
    }

    #[test]
    fn coincidence() {
        let k = k();
        let line = |a: Vec3, b: Vec3| {
            let mut l = Line::from_points(a, b, 3);
            l.make_nurb().unwrap();
            Curve::from(l)
        };
        let a = line(Vec3::ZERO, Vec3::new(1.0, 2.0, 3.0));
        let unit = Extent1d::from_min_max(0.0, 1.0);
        let same = total_coincidence_checker(&k, &a, &unit, &a.clone(), &unit, 1e-6).unwrap();
        assert_eq!(
            same,
            Coincidence {
                coincident: true,
                reversed: Some(false)
            }
        );
        let rev = line(Vec3::new(1.0, 2.0, 3.0), Vec3::ZERO);
        assert_eq!(
            total_coincidence_checker(&k, &a, &unit, &rev, &unit, 1e-6).unwrap(),
            Coincidence {
                coincident: true,
                reversed: Some(true)
            }
        );
        let apart = line(Vec3::new(5.0, 0.0, 0.0), Vec3::new(6.0, 0.0, 0.0));
        assert_eq!(
            total_coincidence_checker(&k, &a, &unit, &apart, &unit, 1e-6).unwrap(),
            Coincidence {
                coincident: false,
                reversed: None
            }
        );
        let circle = |y: Vec3| {
            Curve::from(
                Ellipse::new_circle(
                    &k,
                    Vec3::ZERO,
                    Vec3::X,
                    y,
                    Extent1d::from_min_max(0.0, 360.0),
                    1.0,
                    &EllipseOptions::default(),
                )
                .unwrap(),
            )
        };
        let full = Extent1d::from_min_max(0.0, 360.0);
        let r =
            total_coincidence_checker(&k, &circle(Vec3::Y), &full, &circle(-Vec3::Y), &full, 1e-6)
                .unwrap();
        assert!(r.coincident);
        assert_eq!(r.reversed, Some(true));
    }

    /// A cone record read with its generator flagged non-planar takes the inherited
    /// general-solver branch of `STEPInversion`, converting through the cone's own
    /// parameter conversions: it finds the parameters the analytic branch finds.
    #[test]
    fn non_planar_flag_step_inversion_converts_through_the_cone() {
        let k = k();
        for swap in [false, true] {
            for inside in [false, true] {
                let planar =
                    Cone::create_canonical(&k, &std_placement(), 1.0, 2.0, 3.0, swap, inside)
                        .unwrap();
                let mut non_planar = planar.clone();
                non_planar.rev.planar_generator = false;
                let dom = planar.rev.anal_uv_domain;
                let (u, v) = (dom.u_interval(), dom.v_interval());
                for (fu, fv) in [(0.3, 0.4), (0.7, 0.15), (0.55, 0.8)] {
                    let step = Point2::new(
                        u.min() + fu * (u.max() - u.min()),
                        v.min() + fv * (v.max() - v.min()),
                    );
                    let p = planar.evaluate_step_point(step).unwrap();
                    let a = planar.step_inversion(&k, p, 1e-7, None).unwrap();
                    let b = non_planar.step_inversion(&k, p, 1e-7, None).unwrap();
                    assert!((a.uv - step).length() < 1e-6, "{:?} {step:?}", a.uv);
                    assert!((a.uv - b.uv).length() < 1e-6, "{:?} {:?}", a.uv, b.uv);
                    assert_eq!(a.location, b.location);
                    assert!(b.inside);
                }
            }
        }
    }

    /// tangency-labs/solidcore#2628 item 5: the unbounded inversion of a cone read with
    /// its generator flagged non-planar searches the cone's own maximum analytic
    /// domain ([`Cone::max_analytic_domain`]: the nappe of the current domain, from the
    /// apex), not the base surface of revolution's, which runs on past the apex over
    /// the far nappe that `positive_point` has already mirrored the point away from.
    /// `cone123` (radius 1 at height 0, 2 at height 3) has its apex at height
    /// `-1 * 3 / (2 - 1) = -3`: the domain is `[0, 360]` by `[-3, 1000]` (1000 the
    /// line's maximum analytic extent), not `[-1000, 1000]`. The parameters found are
    /// those of the planar branch, here at heights 1.5, 10 (past the current domain)
    /// and -6 (the far nappe, mirrored).
    #[test]
    fn non_planar_unbounded_inversion_searches_the_cones_own_domain() {
        let k = k();
        let planar = cone123();
        let mut non_planar = planar.clone();
        non_planar.rev.planar_generator = false;
        let d = non_planar.step_inversion_unbounded_domain(&k).unwrap();
        assert_eq!(d, non_planar.max_analytic_domain(&k).unwrap());
        assert!((d.v_min() + 3.0).abs() <= 1e-12, "{d:?}");
        assert_eq!((d.u_min(), d.u_max(), d.v_max()), (0.0, 360.0, 1000.0));
        for (u, v) in [(30.0_f64, 1.5), (200.0, 10.0), (120.0, -6.0)] {
            // radius 1 + v / 3, negative past the apex (the point turned by 180 degrees)
            let r = 1.0 + v / 3.0;
            let p = Vec3::new(
                r * det::cos(u.to_radians()),
                r * det::sin(u.to_radians()),
                v,
            );
            let (uv, _) = non_planar.step_inversion_unbounded(&k, p, 1e-9).unwrap();
            assert!(
                (uv - Point2::new(u, v)).length() < 1e-9,
                "({u}, {v}) -> {uv:?}"
            );
        }
    }

    /// `WR-63`, the record's trigger: `SmCone::CreateCanonical(O, 1, 30, &h, cone, FALSE,
    /// TRUE)` keeps `inside_out`, where upstream passes `FALSE` as `bInsideOut` and the
    /// caller's `bInsideOut` as `bMakeNurbGenCurve` (`SmCone.cpp:341-348`).
    ///
    /// The proof is by construction: the canonical data (placement and axis, base radius,
    /// signed semi-angle, `swap_uv`, `inside_out`) and the STEP heights are asserted
    /// exactly equal to the two-radius overload's inside-out frustum, and exactly equal
    /// to the outward cone's except for `inside_out`, which reverses the NURB's linear
    /// direction and so the normal. Nothing is sampled; the domain-start and midpoint
    /// evaluations below are spot checks of what `inside_out` means.
    #[test]
    fn wr63_semi_angle_with_height_keeps_inside_out() {
        let k = k();

        let bot = 1.0;
        let semi_deg = 30.0;
        let h = 2.0;
        let expected_top = bot + det::tan(deg2rad(semi_deg)) * h;

        for swap_uv in [false, true] {
            let def_cone = Cone::create_canonical_with_semi_angle(
                &k,
                &std_placement(),
                bot,
                semi_deg,
                Some(h),
                swap_uv,
                false,
            )
            .unwrap();
            let opt_cone = Cone::create_canonical_with_semi_angle(
                &k,
                &std_placement(),
                bot,
                semi_deg,
                Some(h),
                swap_uv,
                true,
            )
            .unwrap();
            let two_radii =
                Cone::create_canonical(&k, &std_placement(), bot, expected_top, h, swap_uv, true)
                    .unwrap();

            // Certificate: exact canonical data. The axis is the placement's +Z, the base
            // radius is `bot`, and the semi-angle is the two-radius constructor's
            // `atan2(top - bot, h)`, positive (the cone opens toward +Z).
            let want = ConeCanonical {
                origin: std_placement(),
                radius: bot,
                semi_angle_deg: det::atan2(expected_top - bot, h) * 180.0 / PI,
                swap_uv,
                inside_out: true,
            };
            assert_eq!(want.origin.z_axis(), Vec3::Z);
            assert!(want.semi_angle_deg > 0.0 && want.radius > 0.0);
            assert_eq!(opt_cone.canonical(), want, "swap_uv = {swap_uv}");
            assert_eq!(two_radii.canonical(), want, "swap_uv = {swap_uv}");
            assert_eq!(
                def_cone.canonical(),
                ConeCanonical {
                    inside_out: false,
                    ..want
                },
                "swap_uv = {swap_uv}"
            );
            for cone in [&opt_cone, &two_radii, &def_cone] {
                assert_eq!((cone.bot_height(), cone.top_height()), (0.0, h));
                assert!(!cone.rev().make_nurb_gen_curve(), "swap_uv = {swap_uv}");
            }

            // The outward cone (`inside_out == false`) has a line generator too.
            assert!(!def_cone.inside_out(), "swap_uv = {swap_uv}");
            assert!(!def_cone.canonical().inside_out, "swap_uv = {swap_uv}");
            assert!(!def_cone.rev().make_nurb_gen_curve(), "swap_uv = {swap_uv}");
            let CurveKind::Line(def_gen) = def_cone.gen().unwrap().kind() else {
                panic!("expected line generator");
            };
            assert!(!def_gen.inside_out(), "swap_uv = {swap_uv}");
            assert!(!def_cone.approx_eq(&two_radii), "swap_uv = {swap_uv}");

            // The inside-out request is kept and matches the bounded two-radius frustum.
            assert!(opt_cone.inside_out(), "swap_uv = {swap_uv}");
            assert!(opt_cone.canonical().inside_out, "swap_uv = {swap_uv}");
            assert!(!opt_cone.rev().make_nurb_gen_curve(), "swap_uv = {swap_uv}");
            let CurveKind::Line(opt_gen) = opt_cone.gen().unwrap().kind() else {
                panic!("expected line generator");
            };
            assert!(opt_gen.inside_out(), "swap_uv = {swap_uv}");
            assert!(opt_cone.approx_eq(&two_radii), "swap_uv = {swap_uv}");

            // NURBS domain start lies on the bottom circle for the outward cone and on the
            // top circle for the inside-out one.
            let def_dom = def_cone.rev().base().natural_uv_domain();
            let opt_dom = opt_cone.rev().base().natural_uv_domain();
            let def_start = def_cone.evaluate_point(&k, def_dom.min()).unwrap();
            let opt_start = opt_cone.evaluate_point(&k, opt_dom.min()).unwrap();
            assert!(
                close(def_start, Vec3::new(bot, 0.0, 0.0)),
                "swap_uv = {swap_uv}: {def_start:?}"
            );
            assert!(
                close(opt_start, Vec3::new(expected_top, 0.0, h)),
                "swap_uv = {swap_uv}: {opt_start:?}"
            );

            // Spot check (the certificate is the canonical data above): at the midpoint of
            // the NURBS domain, both cones evaluate to the same 3D point with opposite
            // unit surface normals.
            let def_mid = Point2::new(def_dom.u_interval().mid(), def_dom.v_interval().mid());
            let opt_mid = Point2::new(opt_dom.u_interval().mid(), opt_dom.v_interval().mid());
            let def_rows = def_cone
                .evaluate_rows(&k, def_mid, 1, 1, EvaluateFlags::default())
                .unwrap();
            let opt_rows = opt_cone
                .evaluate_rows(&k, opt_mid, 1, 1, EvaluateFlags::default())
                .unwrap();
            assert!(
                close(def_rows[0][0], opt_rows[0][0]),
                "swap_uv = {swap_uv}: {:?} vs {:?}",
                def_rows[0][0],
                opt_rows[0][0]
            );
            let def_n = def_rows[1][0].cross(def_rows[0][1]).unitize().unwrap();
            let opt_n = opt_rows[1][0].cross(opt_rows[0][1]).unitize().unwrap();
            assert!(
                (def_n + opt_n).length() < 1e-12,
                "swap_uv = {swap_uv}: {def_n:?} vs {opt_n:?}"
            );

            // STEP <-> NURBS parameter conversions and evaluations remain consistent.
            for step in [Point2::new(42.0, 0.4), Point2::new(215.0, 1.6)] {
                let nurb = opt_cone.convert_uv_from_step_to_nurbs(&k, step).unwrap();
                let back = opt_cone.convert_uv_from_nurbs_to_step(&k, nurb).unwrap();
                assert!((back - step).length() < 1e-9, "swap_uv = {swap_uv}");
                let p_nurb = opt_cone.evaluate_point(&k, nurb).unwrap();
                let p_step = opt_cone.evaluate_step_point(step).unwrap();
                assert!(p_nurb.distance(p_step) < 1e-9, "swap_uv = {swap_uv}");
            }
        }
    }

    /// `WR-63`: `SmCone::CreateCanonical` with two radii and a height not above 0 builds
    /// the infinite cone (the header's "0 = make infinite cone"), `top_radius` being its
    /// semi-angle in degrees as upstream's call documents (`SmCone.cpp:392-400`); it is
    /// never refused. By construction it is the semi-angle overload's infinite cone: the
    /// canonical data (placement, base radius `1`, semi-angle exactly `top_radius`,
    /// `swap_uv`, `inside_out`) are asserted exactly equal. For a positive semi-angle `a`,
    /// three points are spot-checked against the closed form `(r cos u, r sin u, v)` at
    /// STEP `(u, v)` with `r = 1 + v tan(a)`.
    #[test]
    fn wr63_two_radii_non_positive_height_builds_the_infinite_cone() {
        let k_def = k();

        for (height, top_radius) in [(0.0, 30.0), (-0.0, 30.0), (-5.0, 30.0), (-1.0, -20.0)] {
            for swap_uv in [false, true] {
                for inside_out in [false, true] {
                    // As pinned C++ (`canonical_height_zero_top_is_semi` and
                    // `canonical_height_negative_top_is_semi`).
                    let def_cone = Cone::create_canonical(
                        &k_def,
                        &std_placement(),
                        1.0,
                        top_radius,
                        height,
                        swap_uv,
                        inside_out,
                    )
                    .unwrap();
                    // The unbounded nappe through radius 1 at height 0 has its apex
                    // at -1/tan(semi); WR-713: a positive semi-angle runs from the apex
                    // up to +infinity, a negative one from -infinity up to the apex.
                    let apex = -1.0 / det::tan(top_radius.to_radians());
                    if top_radius > 0.0 {
                        assert!((def_cone.bot_height() - apex).abs() < 1e-12);
                        assert_eq!(def_cone.top_height(), INFINITE_PARAMETER);
                    } else {
                        assert_eq!(def_cone.bot_height(), -INFINITE_PARAMETER);
                        assert!((def_cone.top_height() - apex).abs() < 1e-12);
                    }
                    assert!((def_cone.semi_angle_deg() - top_radius).abs() < 1e-12);
                    assert_eq!(def_cone.inside_out(), inside_out);

                    let semi = Cone::create_canonical_with_semi_angle(
                        &k_def,
                        &std_placement(),
                        1.0,
                        top_radius,
                        None,
                        swap_uv,
                        inside_out,
                    )
                    .unwrap();
                    assert!(def_cone.approx_eq(&semi), "height = {height}");
                    let want = ConeCanonical {
                        origin: std_placement(),
                        radius: 1.0,
                        semi_angle_deg: top_radius,
                        swap_uv,
                        inside_out,
                    };
                    assert_eq!(def_cone.canonical(), want, "height = {height}");
                    assert_eq!(semi.canonical(), want, "height = {height}");

                    if top_radius > 0.0 {
                        let t = det::tan(deg2rad(top_radius));
                        for (u, v) in [(0.0_f64, 0.0), (75.0, 2.5), (290.0, 40.0)] {
                            let p = def_cone.evaluate_step_point(Point2::new(u, v)).unwrap();
                            let r = 1.0 + v * t;
                            let want =
                                Vec3::new(r * det::cos(deg2rad(u)), r * det::sin(deg2rad(u)), v);
                            assert!(
                                p.distance(want) <= 1e-12 * (1.0 + want.length()),
                                "height = {height}, ({u}, {v}): {p:?} vs {want:?}"
                            );
                        }
                    }
                }
            }
        }
    }

    /// `WR-63`: with a height, the semi-angle overload builds the two-radius overload's
    /// frustum for either `inside_out` (a line generator); without one it keeps
    /// `inside_out`; two-radius cones of any positive height (a tiny `1e-9` included)
    /// keep it too.
    #[test]
    fn wr63_semi_angle_and_two_radii_overloads_agree() {
        let k_def = k();

        for swap_uv in [false, true] {
            for inside_out in [false, true] {
                let bounded = Cone::create_canonical_with_semi_angle(
                    &k_def,
                    &std_placement(),
                    1.5,
                    25.0,
                    Some(3.0),
                    swap_uv,
                    inside_out,
                )
                .unwrap();
                let frustum = Cone::create_canonical(
                    &k_def,
                    &std_placement(),
                    1.5,
                    1.5 + det::tan(deg2rad(25.0)) * 3.0,
                    3.0,
                    swap_uv,
                    inside_out,
                )
                .unwrap();
                assert!(bounded.approx_eq(&frustum), "inside_out = {inside_out}");
                assert_eq!(bounded.inside_out(), inside_out);
                assert!(!bounded.rev().make_nurb_gen_curve());

                let unbounded = Cone::create_canonical_with_semi_angle(
                    &k_def,
                    &std_placement(),
                    1.5,
                    25.0,
                    None,
                    swap_uv,
                    inside_out,
                )
                .unwrap();
                assert_eq!(unbounded.inside_out(), inside_out);

                for height in [3.0, 1e-9] {
                    let frustum = Cone::create_canonical(
                        &k_def,
                        &std_placement(),
                        1.0,
                        2.0,
                        height,
                        swap_uv,
                        inside_out,
                    )
                    .unwrap();
                    assert_eq!(frustum.inside_out(), inside_out);
                }
            }
        }
    }

    /// A cone without generator (an empty one, whose data was never read) is the caller's,
    /// with upstream's `SM_ERR_NULL_POINTER`.
    #[test]
    fn a_cone_without_generator_is_the_callers() {
        let e = Cone::empty(true).max_analytic_domain(&k()).unwrap_err();
        assert_eq!(e.sm_status(), Some(SM_ERR_NULL_POINTER));
        assert_eq!(
            e.surface_failure(),
            Some(&SurfaceFailure::SurfaceWithoutGenerator)
        );
        assert_eq!(e.kind(), crate::error::ErrorKind::InvalidInput);
    }

    /// A STEP evaluation past order 3 is the caller's argument, refused by name with
    /// upstream's `SM_ERR`.
    #[test]
    fn a_derivative_past_order_3_is_the_callers() {
        let e = cone123()
            .evaluate_step(Point2::new(10.0, 1.0), 4, 0)
            .unwrap_err();
        assert_eq!(e.sm_status(), Some(SM_ERR));
        assert_eq!(
            e.surface_failure(),
            Some(&SurfaceFailure::DerivativeOrderTooHigh { max: 3 })
        );
        assert_eq!(e.kind(), crate::error::ErrorKind::InvalidInput);
    }

    /// The cone's failures keep the operation, status and entity of the bare `Upstream`
    /// statuses they replace (a sample); their class is the cause's.
    #[test]
    fn typed_surface_failures_keep_their_upstream_answers() {
        use crate::error::surface::SurfaceFailure;
        use crate::error::ErrorKind;
        let samples: [(&'static str, SurfaceFailure, i32, ErrorKind); 3] = [
            (
                OP_GEN,
                SurfaceFailure::SurfaceWithoutGenerator,
                SM_ERR_NULL_POINTER,
                ErrorKind::InvalidInput,
            ),
            (
                OP_ISO,
                SurfaceFailure::DegenerateIsoCurve,
                crate::error::SM_ERR_INVALID_INPUT,
                ErrorKind::InvalidInput,
            ),
            (
                OP_EVAL_STEP,
                SurfaceFailure::DerivativeOrderTooHigh { max: 3 },
                SM_ERR,
                ErrorKind::InvalidInput,
            ),
        ];
        for (operation, failure, code, kind) in samples {
            let typed = SolidError::surface(operation, failure);
            let before = SolidError::Upstream {
                operation,
                code,
                entity: None,
            };
            assert_eq!(typed.sm_status(), before.sm_status(), "{typed:?}");
            assert_eq!(typed.upstream_status(), Some(code), "{typed:?}");
            assert_eq!(typed.kind(), kind, "{typed:?}");
            assert_eq!(typed.operation(), before.operation(), "{typed:?}");
            assert_eq!(typed.entity(), None, "{typed:?}");
            assert_eq!(typed.is_port_failure(), before.is_port_failure());
            assert_eq!(typed.is_status_answer(), before.is_status_answer());
            assert_eq!(typed.surface_failure(), Some(&failure));
        }
    }

    /// tangency-labs/solidcore#3689: `new_bounded` keeps its semi-angle in degrees, and a top
    /// radius of 0 on a nearly flat cone came out below zero (a radius of 100 falling over
    /// 0.1: about -7e-12, past the cone check's -1e-12). The top is not below zero now, and
    /// within the module's end-radius tolerance of 0. Where no double angle gives the
    /// requested top (a radius of 1e6 falling to 1e-6 over 1e-6, one step of the angle
    /// moving the top by hundreds), the angle stays as `atan2` gives it, whether the
    /// stepped top lands above or below the requested one.
    #[test]
    fn issue_3689_a_top_on_the_axis_is_not_below_zero_and_an_unreachable_top_keeps_its_angle() {
        let o = Point3::new(0.0, 0.0, 0.0);
        let (x, y) = (Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0));
        let cone = |bot: f64, top: f64, h: f64| {
            Cone::new_bounded(o, x, y, bot, top, 0.0, 360.0, h, false, false, false)
        };
        for h in [0.1, 1.0] {
            let top = cone(100.0, 0.0, h).top_radius();
            assert!(
                (0.0..=EFF_ZERO_SQRT * 101.0).contains(&top),
                "height {h}: top radius {top}"
            );
        }
        // The stepped top is refused on either side of the requested one: above it for
        // 1e6 falling to 1e-6 over 1e-6, below it for 1e6 falling to 57569.84... over
        // 2.0e-9 (one step from a top below zero lands near 20011).
        for (bot, top, h) in [
            (1e6, 1e-6, 1e-6),
            (1e6, 57_569.841_370_447_29, 2.018_417_581_734_393e-9),
        ] {
            let atan2 = det::atan2(top - bot, h) * 180.0 / PI;
            let kept = cone(bot, top, h).semi_angle_deg();
            assert_eq!(kept.to_bits(), atan2.to_bits(), "{bot} to {top} over {h}");
        }
    }

    #[test]
    fn evaluate_upper_into_and_step_point_match_evaluate_rows_bit_for_bit() {
        use crate::geom::geom_utility::p1::directional_derivs;
        use crate::geom::vector2d::Vec2;
        use crate::nurbs::knots::Side;
        use crate::surface::surface::p1::{
            evaluate_1st_derivatives, evaluate_2nd_derivatives, evaluate_directional_derivs,
        };
        use crate::surface::surface::Surface;

        let k = k();
        let bits3 = |v: Vec3| [v.x.to_bits(), v.y.to_bits(), v.z.to_bits()];
        for (bot, top) in [(2.0, 2.0), (2.0, 0.0), (0.5, 3.0)] {
            for (a0, a1) in [(0.0, 360.0), (30.0, 210.0)] {
                for swap in [false, true] {
                    for inside_out in [false, true] {
                        let mut c = Cone::new_bounded(
                            Point3::new(12.5, -7.25, 3.0),
                            Vec3::X,
                            Vec3::Y,
                            bot,
                            top,
                            a0,
                            a1,
                            4.0,
                            swap,
                            inside_out,
                            true,
                        );
                        c.make_nurb(&k).unwrap();
                        let s = Surface::from(c.clone());
                        let dom = c.rev.base.natural_uv_domain();
                        let samples = [
                            Point2::new(dom.min().x, dom.min().y),
                            Point2::new(dom.max().x, dom.max().y),
                            dom.evaluate(0.25, 0.5),
                            dom.evaluate(0.73, 0.19),
                            // Also out-of-bounds clamping and near-seam points.
                            Point2::new(dom.min().x - 0.1, dom.max().y + 0.2),
                            Point2::new(dom.max().x - 1.0e-13, dom.evaluate(0.5, 0.5).y),
                        ];
                        for uv in samples {
                            let step_pt = c.evaluate_step_point(uv).unwrap();
                            let step_ref = c.evaluate_step(uv, 0, 0).unwrap()[0];
                            assert_eq!(bits3(step_pt), bits3(step_ref));
                            for order in 0..=3 {
                                for nzt in [false, true] {
                                    let flags = EvaluateFlags {
                                        u_side: Side::Left,
                                        v_side: Side::Left,
                                        only_upper_half: true,
                                        non_zero_tangents: nzt,
                                    };
                                    let rows = c.evaluate_rows(&k, uv, order, order, flags);
                                    let mut out = [[Vec3::ZERO; 4]; 4];
                                    let fast =
                                        c.evaluate_upper_into(&k, uv, order, flags, &mut out);
                                    assert_eq!(rows.is_ok(), fast.is_ok());
                                    if let Ok(rows) = rows {
                                        for i in 0..=order {
                                            for j in 0..=(order - i) {
                                                assert_eq!(bits3(out[i][j]), bits3(rows[i][j]));
                                            }
                                        }
                                    }
                                }
                            }
                            if let Ok((p, du, dv)) =
                                evaluate_1st_derivatives(&k, &s, uv, Side::Left, Side::Left)
                            {
                                let rows = s
                                    .evaluate(
                                        &k,
                                        uv,
                                        1,
                                        1,
                                        EvaluateFlags {
                                            u_side: Side::Left,
                                            v_side: Side::Left,
                                            only_upper_half: true,
                                            non_zero_tangents: true,
                                        },
                                    )
                                    .unwrap();
                                assert_eq!(bits3(p), bits3(rows[0][0]));
                                assert_eq!(bits3(du), bits3(rows[1][0]));
                                assert_eq!(bits3(dv), bits3(rows[0][1]));
                            }
                            if let Ok(d2) =
                                evaluate_2nd_derivatives(&k, &s, uv, Side::Left, Side::Left)
                            {
                                let rows = s
                                    .evaluate(
                                        &k,
                                        uv,
                                        2,
                                        2,
                                        EvaluateFlags {
                                            u_side: Side::Left,
                                            v_side: Side::Left,
                                            only_upper_half: true,
                                            non_zero_tangents: true,
                                        },
                                    )
                                    .unwrap();
                                assert_eq!(bits3(d2.point), bits3(rows[0][0]));
                                assert_eq!(bits3(d2.du), bits3(rows[1][0]));
                                assert_eq!(bits3(d2.dv), bits3(rows[0][1]));
                                assert_eq!(bits3(d2.duv), bits3(rows[1][1]));
                                assert_eq!(bits3(d2.duu), bits3(rows[2][0]));
                                assert_eq!(bits3(d2.dvv), bits3(rows[0][2]));
                            }
                            let dir = Vec2::new(0.6, -0.8);
                            for order in 0..=3 {
                                let got = evaluate_directional_derivs(
                                    &k,
                                    &s,
                                    uv,
                                    dir,
                                    order,
                                    Side::Left,
                                    Side::Left,
                                )
                                .unwrap();
                                let rows = s
                                    .evaluate(
                                        &k,
                                        uv,
                                        order,
                                        order,
                                        EvaluateFlags {
                                            u_side: Side::Left,
                                            v_side: Side::Left,
                                            only_upper_half: true,
                                            non_zero_tangents: false,
                                        },
                                    )
                                    .unwrap();
                                let flat: Vec<Vec3> = rows.into_iter().flatten().collect();
                                let expected =
                                    directional_derivs(dir, order, order, &flat).unwrap();
                                assert_eq!(got.len(), expected.len());
                                for (a, b) in got.iter().zip(&expected) {
                                    assert_eq!(bits3(*a), bits3(*b));
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn radius_preserves_signed_zero_semi_angle() {
        let k = Kernel::default();
        let neg_zero =
            Cone::new_unbounded(&k, Point3::ZERO, Vec3::X, Vec3::Y, -0.0, -0.0, false, false)
                .unwrap();
        assert_eq!(neg_zero.radius(1.0).to_bits(), (-0.0_f64).to_bits());
        let pos_zero =
            Cone::new_unbounded(&k, Point3::ZERO, Vec3::X, Vec3::Y, 0.0, 0.0, false, false)
                .unwrap();
        assert_eq!(pos_zero.radius(1.0).to_bits(), 0.0_f64.to_bits());
    }
}
