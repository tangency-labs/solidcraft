//! Tori (`SmTorus`): a surface of revolution sweeping a minor circle about the axis of
//! its placement, with the STEP evaluation `S(u, v) = O + (R + r cos v)(cos u X +
//! sin u Y) + r sin v Z` (angles in degrees), the conversions between the STEP and
//! NURB parameters, the circular iso curves, the offset torus and the rebuild of the
//! analytic data from the NURB.
//!
//! Upstream: `source/SMLib/src/SmTorus.cpp`, `source/SMLib/inc/SmTorus.h`.
//!
//! | Rust                                         | Upstream                                     |
//! |----------------------------------------------|----------------------------------------------|
//! | [`Torus`], [`Torus::new`], [`TorusOptions`]  | `SmTorus`, `SmTorus(crOrigin, crXAxis, crYAxis, crAnalUVDomain, ..)` |
//! | [`Torus::empty`]                             | `SmTorus()`                                  |
//! | `Clone`, [`Torus::copy`]                     | `SmTorus(const SmTorus&)`, `Copy`            |
//! | `Drop` (implicit)                            | `~SmTorus`                                   |
//! | [`Torus::approx_eq`]                         | `operator==`                                 |
//! | [`Torus::create_canonical`]                  | `CreateCanonical`                            |
//! | [`Torus::make_nurb`]                         | `SmSurfOfRevolution::MakeNurb` on a torus (virtual iso curves) |
//! | [`Torus::reparameterize`], [`Torus::adjust_step_uv_domain`] | `SmSurfOfRevolution::Reparameterize`, `AdjustSTEPUVDomain` on a torus (virtual iso curves) |
//! | [`Torus::trim_with_domain`]                 | `SmSurfOfRevolution::TrimWithDomain` on a torus (virtual conversion and iso curves) |
//! | [`Torus::intersect_with_plane`]             | `SmSurfOfRevolution::IntersectWithPlane` on a torus (virtual iso curves) |
//! | [`Torus::create_offset_surface`]             | `CreateOffsetSurface`                        |
//! | [`Torus::convert_uv_from_step_to_nurbs`]     | `ConvertUVFromSTEPToNURBS`                   |
//! | [`Torus::convert_uv_from_nurbs_to_step`]     | `ConvertUVFromNURBSToSTEP`                   |
//! | [`Torus::evaluate_step`], [`Torus::evaluate_step_point`] | `EvaluateSTEP`, `EvaluateSTEPPoint` |
//! | [`Torus::create_iso_parametric_curve`]       | `CreateIsoParametricCurve`                   |
//! | [`Torus::is_nurb_surface_torus`]             | `IsNurbSurfaceTorus`                         |
//! | [`Torus::rebuild_step_from_nurb_parameters`] | `RebuildSTEPFromNURBParameters`              |
//! | [`Torus::transform`]                         | `Transform`                                  |
//! | [`Torus::read_from_db`]                      | `ReadFromDB`                                 |
//! | [`Torus::max_analytic_domain`]               | `GetMaxAnalyticDomain`                       |
//! | [`Torus::is_kind_of`], [`Torus::TYPE`], [`Torus::type_code`], [`Torus::type_string`], [`Torus::class_string`] | `IsKindOf`, `GetType`, `GetTypeString`, `GetClassString` (`SM_COMMON`) |
//! | [`Torus::inside_out`], [`Torus::major_radius`], [`Torus::minor_radius`] | `GetInsideOut`, `GetMajorRadius`, `GetMinorRadius` (inline) |
//!
//! Deviations:
//! - **Offset orientation.** UV swapping and an inside-out generator each reverse
//!   the NURB normal. Both reversals apply to the offset radius and its collapse
//!   test; upstream's offset sign omits the inside-out reversal (#17091).
//! - **Horn torus rebuild.** (WR-697, the fork's tangency-labs/smlib af7a4d9)
//!   [`Torus::rebuild_step_from_nurb_parameters`] takes radii
//!   within its scaled zero as one (a horn torus) and the generator angles' start
//!   directions from the generator circles' centres (`smgu_CircleFrom3Points`).
//! - **Derived class.** `SmTorus` derives from `SmSurfOfRevolution`; the base object is
//!   the [`Torus::base`] field ([`SurfOfRevolution`]). A
//!   [`crate::surface::surface::Surface`] holds it as
//!   [`crate::surface::surface::SurfaceKind::Torus`], whose dispatch runs the torus's
//!   overrides and the inherited `SmSurfOfRevolution` / `SmBSplineSurface` bodies on
//!   its base. Upstream's virtual `CreateIsoParametricCurve`, called by the base
//!   class's NURB and polar-converter rebuilds, reaches the torus override through
//!   [`Torus::make_nurb`], [`Torus::reparameterize`], [`Torus::adjust_step_uv_domain`]
//!   and the private `rebuild_polar_converter`. [`Torus::trim_with_domain`] also takes
//!   the torus's `ConvertUVFromNURBSToSTEP`, and returns a failed corner conversion
//!   (upstream ignores it and reads the corner it may not have written).
//!   [`Torus::intersect_with_plane`] runs the inherited `IntersectWithPlane` with the
//!   torus's iso circles. A minor iso circle whose start lies on the axis takes its
//!   direction from its midpoint, not the start point again, and a failed midpoint
//!   evaluation is returned (WR-504, #1514, the fork's tangency-labs/smlib@672a437ee;
//!   upstream reuses the zero start vector and gives the circle no direction).
//! - **Iso endpoint angles.** Correct upstream's explicit-domain endpoint vectors
//!   to be relative to the iso circle's center, not the torus origin (#774).
//!   Extraction, periodic wrapping and interval-length policy remain unchanged.
//! - **Inside out (WR-500, #1490).** The constructor sets [`Torus::inside_out`] from
//!   its generator's bit (`bInsideOut` for the circle it makes, the given curve's own
//!   for `pOptCircleNurb`), and `Clone` (and [`Torus::copy`]) copies it, so the surface and
//!   its generating circle always agree (`SmSurfOfRevolution` Test #11 compares them).
//!   Upstream's constructor only orients the minor circle with `bInsideOut`, leaving
//!   `m_bInsideOut` `FALSE`, and its copy constructor resets it; a torus that forgot it
//!   was written to STEP with the wrong `same_sense`.
//! - **Arguments.** Out-params become return values; `SmContext` arguments and the
//!   arguments upstream marks `NotUsed` (`EvaluateSTEP`'s side flags,
//!   `CreateIsoParametricCurve`'s approximation tolerance, `ReadFromDB`'s type) are
//!   dropped. `CreateIsoParametricCurve`'s optional UV iso line is forwarded to the
//!   B-spline surface. `EvaluateSTEP` entries it does not write are
//!   `0`. `CreateOffsetSurface` returns `None` where upstream succeeds without a surface
//!   (a new minor radius below the approximation tolerance).
//! - **Statuses.** Calls whose status upstream ignores keep upstream's values, except
//!   that [`SolidError::Unported`] always propagates and a failure whose output
//!   upstream would read uninitialised (a failed iso-curve extraction or evaluation, a
//!   missing generator, NURB or iso-circle output) is returned. A generator that is not
//!   an ellipse, which upstream casts to `SmCircle`, is `InvalidInput`.
//!   `RebuildSTEPFromNURBParameters` returns `FALSE` (`SM_SUCCESS`) when the
//!   constant-u iso curves are not circles; that is `Ok(())` with nothing changed.
//! - **Recognition.** [`Torus::is_nurb_surface_torus`] returns `Some` where upstream
//!   returns `TRUE` with a torus and an error where a `SER` call returns its status
//!   (a truthy result without torus). `Notify(SM_NO_COPY)` (attribute copying) has no
//!   equivalent. Always: the torus keeps the tested NURB (WR-493, the fork's
//!   tangency-labs/smlib@7ea6a96; upstream keeps the NURB made from the fitted
//!   circles, ~1e-11 off the tested one).
//!   Always: the generator interval is measured signed in it and in
//!   [`Torus::rebuild_step_from_nurb_parameters`] (WR-408; upstream's unsigned
//!   `AngleBetween` mirrors an interval below the equator; the zero tolerance is
//!   `SM_EFF_ZERO_DEG`, #1471; a failed angle is not a torus in the recogniser and an
//!   error in the rebuild, where upstream reads it as 0); and the major
//!   radius is measured from the torus origin (WR-501; upstream measures it from the
//!   first sweep circle's centre, off the equator when the tube does not start there,
//!   #1470).
//! - **A support on its form.** Not upstream: `Torus::of_support` puts a stored support's
//!   own numbers on its NURBS form with the form's conventions read about the support's
//!   axis (which way the sweep runs, the end meridians' frame, which way round the tube
//!   runs), and fits nothing. A tube that shows a short arc does not fix the circles
//!   [`Torus::is_nurb_surface_torus`] fits, so a support could not stand on what
//!   recognition found there; where recognition finds the torus, the surface is the same
//!   to the last bit.
//! - **Generator interval.** Recognition, rebuilding and support installation use
//!   the finalized generator interval for the surface's analytic V bounds. The
//!   provisional seam-snapped angles only seed generator reconstruction (#19083).
//! - **Parent calls.** `Transform` finishes in `SmSurfOfRevolution::Transform`
//!   (status ignored), its polar-converter rebuild given the torus's iso circles as
//!   upstream's virtual call does; `ReadFromDB` reads the parent record with
//!   [`SurfOfRevolution::read_from_db`] into the torus's base.

use crate::math::det;
use core::ops::Div;

use crate::curve::curve::{Curve, CurveKind};
use crate::curve::ellipse::{Ellipse, EllipseOptions};
use crate::error::surface::{AnalyticCheck, SurfaceFailure};
use crate::error::{
    ignore_status, ignored, Failure, Result, SolidError, SM_ERR, SM_ERR_NULL_POINTER,
};
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::geom::geom_utility::p1::{circle_from_3_points, point_project_to_plane};
use crate::geom::tol::are_same;
use crate::geom::vector2d::Point2;
use crate::geom::vector3d::{Point3, Vec3};
use crate::kernel::Kernel;
use crate::math::{max2, min2, EFF_ZERO, EFF_ZERO_DEG, EFF_ZERO_SQRT, PI, UNDEF_DOUBLE};
use crate::nurbs::b_spline_surface::p2::EditNotify;
use crate::nurbs::b_spline_surface::{
    BSplineSurface, BSplineSurfaceForm, IsoCurveOptions, SurfParamType,
};
use crate::nurbs::nurbs_crv::to_euclid;
use crate::nurbs::nurbs_srf::copy_nurb_surface;
use crate::surface::plane::p2::PlaneOwner;
use crate::surface::plane::Plane;
use crate::surface::surf_of_revolution::{
    iso_circles_both_ways, test_for_iso_circles, RevolutionIsoCurve, Revolved, SurfOfRevolution,
};
use crate::surface::surface::p1::convert_domain_from_nurbs_to_step_with;
use crate::surface::surface::p2::{
    scale_step_angular_derivatives, SurfaceIntersection, TORUS_TYPE,
};
use crate::topology::database_io::{DatabaseReader, FileType, InputStream};

const OP_NEW: &str = "surface::torus::Torus::new";
const OP_CANONICAL: &str = "surface::torus::Torus::create_canonical";
const OP_OFFSET: &str = "surface::torus::Torus::create_offset_surface";
const OP_CONVERT: &str = "surface::torus::Torus::convert_uv";
const OP_EVAL_STEP: &str = "surface::torus::Torus::evaluate_step";
const OP_REBUILD: &str = "surface::torus::Torus::rebuild_step_from_nurb_parameters";
const OP_TRANSFORM: &str = "surface::torus::Torus::transform";
const OP_NURB_TORUS: &str = "surface::torus::Torus::is_nurb_surface_torus";

/// `ANALYTIC_TOL_SCALE` (`SmConfig.h`).
const ANALYTIC_TOL_SCALE: f64 = 100.0;

/// The optional constructor arguments of [`Torus::new`] and
/// [`Torus::create_canonical`].
#[derive(Debug, Clone, Default)]
pub struct TorusOptions {
    /// `bSwapUV`: the NURB's v is the sweep (major circle) direction.
    pub swap_uv: bool,
    /// `bInsideOut`: the minor circle's NURB runs against its STEP angle.
    pub inside_out: bool,
    /// `pOptCircleNurb`: the generator (minor circle) to use instead of making one;
    /// a curve derived from `SmBSplineCurve`, a circle for the conversions and the
    /// offset.
    pub circle_nurb: Option<Curve>,
}

/// The torus's own data, captured for the iso curves the base class makes.
#[derive(Debug, Clone, Copy)]
struct Shape {
    major_radius: f64,
    minor_radius: f64,
    inside_out: bool,
}

/// What [`Torus::of_support`] reads off a form about a support's axis
/// (`Torus::conventions_on`).
#[derive(Debug, Clone, Copy)]
pub(crate) struct Conventions {
    /// The form's v is the sweep direction.
    pub(crate) swap_uv: bool,
    /// The tube runs against the frame.
    pub(crate) inside_out: bool,
    /// The first meridian's direction square to the axis.
    pub(crate) x: Vec3,
    /// The axis crossed with `x`.
    pub(crate) y: Vec3,
    /// The sweep's interval from `x`, in degrees.
    pub(crate) sweep: Extent1d,
}

/// A torus (`SmTorus`): the surface of revolution of a minor circle of radius
/// [`Torus::minor_radius`] centred on the major circle of radius
/// [`Torus::major_radius`] about the Z axis of the placement. STEP parameters are the
/// major angle `u` (from the X axis about Z) and the minor angle `v`, both in degrees.
#[derive(Debug)]
pub struct Torus {
    /// The `SmSurfOfRevolution` base object.
    pub base: SurfOfRevolution,
    /// `m_dMajorRadius`.
    pub(crate) major_radius: f64,
    /// `m_dMinorRadius`.
    pub(crate) minor_radius: f64,
    /// `m_bInsideOut`.
    pub(crate) inside_out: bool,
}

/// The copy constructor: copies the surface of revolution, the radii and the inside-out
/// flag (WR-500: upstream's resets the flag).
impl Clone for Torus {
    fn clone(&self) -> Self {
        Self {
            base: self.base.clone(),
            major_radius: self.major_radius,
            minor_radius: self.minor_radius,
            inside_out: self.inside_out,
        }
    }
}

/// `is >> value` of a double: stores the extracted value unless the stream's sentry
/// fails.
fn extract(s: &mut InputStream, slot: &mut f64) {
    if let Some(v) = s.extract_double() {
        *slot = v;
    }
}

/// The generator as the `SmCircle` upstream casts it to.
fn gen_circle<'a>(gen: Option<&'a Curve>, op: &'static str) -> Result<&'a Ellipse> {
    match gen.map(Curve::kind) {
        Some(CurveKind::Ellipse(e)) => Ok(e),
        Some(_) => Err(SolidError::invalid_input(op, "generator is not a circle")),
        None => Err(SolidError::surface(
            op,
            SurfaceFailure::SurfaceWithoutGenerator,
        )),
    }
}

impl Torus {
    /// `SmTorus_TYPE` (`SURF_BASE_TYPE + 15`).
    pub const TYPE: i64 = TORUS_TYPE;

    // ---- construction ---------------------------------------------------------------

    /// The empty torus `ReadFromDB` fills (`SmTorus()`): the empty surface of
    /// revolution and undefined radii.
    #[must_use]
    pub fn empty() -> Self {
        Self {
            base: SurfOfRevolution::empty(),
            major_radius: UNDEF_DOUBLE,
            minor_radius: UNDEF_DOUBLE,
            inside_out: false,
        }
    }

    /// The torus centred at `origin` with major circle start `x_axis` and 90 degree
    /// direction `y_axis` over `anal_uv_domain` (major by minor angles in degrees),
    /// without NURB (constructor). Without `opts.circle_nurb` the generator is the
    /// minor circle at `origin + major_radius x_axis` in the plane of `x_axis` and
    /// `x_axis x y_axis` over the domain's V interval, inside out with
    /// `opts.inside_out` (`SmCircle::CreateCanonical`); the generator is then not
    /// tested for planarity (it is marked planar). The surface's own inside-out flag is
    /// its generator's (WR-500; upstream leaves it `false`): `opts.inside_out` for the
    /// circle made here, the given curve's own for `opts.circle_nurb`.
    ///
    /// # Errors
    ///
    /// Those of the circle (a minor radius not above `SM_EFF_ZERO`, where upstream
    /// dereferences the null circle) and of [`SurfOfRevolution::new`] for a given
    /// generator.
    pub fn new(
        k: &Kernel,
        origin: Point3,
        x_axis: Vec3,
        y_axis: Vec3,
        anal_uv_domain: Extent2d,
        major_radius: f64,
        minor_radius: f64,
        opts: TorusOptions,
    ) -> Result<Self> {
        let base = if let Some(gen) = opts.circle_nurb {
            SurfOfRevolution::new(k, gen, origin, x_axis, y_axis, anal_uv_domain, opts.swap_uv)?
        } else {
            // (the base constructor without generator)
            let mut base = SurfOfRevolution::empty();
            base.planar_generator = true;
            base.position = Axis2Placement::new(origin, x_axis, y_axis);
            base.anal_uv_domain = anal_uv_domain;
            base.swap_uv = opts.swap_uv;
            base.base
                .set_b_spline_surface_form(BSplineSurfaceForm::SurfOfRevolution);

            // Domain limits
            let gen_ivl = anal_uv_domain.v_interval();

            // when not given a GenCurve to use: get minor circle parameters
            let circle_center = origin + major_radius * x_axis;
            let circle = Ellipse::create_canonical_circle(
                k,
                &Axis2Placement::new(circle_center, x_axis, x_axis.cross(y_axis)),
                minor_radius,
                Some(&gen_ivl),
                Some(opts.inside_out),
            )
            .map_err(|e| {
                if e.is_unported_or_cancelled() {
                    e
                } else {
                    Failure::new(OP_NEW, SurfaceFailure::GeneratorNotMade)
                        .caused_by(e)
                        .into_error()
                }
            })?;
            base.gen_curve = Some(Curve::from(circle));
            base
        };

        // (the self-intersection test of a major radius below the minor radius only
        // warns upstream); not upstream (WR-500): the surface is inside out with its
        // generator, the circle made inside out with `opts.inside_out` or the one given
        let inside_out = base.gen_curve.as_ref().is_some_and(Curve::inside_out_bit);
        Ok(Self {
            base,
            major_radius,
            minor_radius,
            inside_out,
        })
    }

    /// The torus of `origin` (centre, sweep start and 90 degree directions) and the two
    /// radii over `anal_uv_domain` (default `[0, 360] x [0, 360]`) with its NURB made
    /// (`CreateCanonical`).
    ///
    /// # Errors
    ///
    /// `SM_ERR` for a radius not above `SM_EFF_ZERO` (or NaN) and when the NURB could
    /// not be made; those of [`Self::new`].
    pub fn create_canonical(
        k: &Kernel,
        origin: &Axis2Placement,
        major_radius: f64,
        minor_radius: f64,
        opts: TorusOptions,
        anal_uv_domain: Option<&Extent2d>,
    ) -> Result<Self> {
        // non-positive minor or major -> genuinely degenerate (no valid NURB)
        if minor_radius.is_nan()
            || minor_radius <= EFF_ZERO
            || major_radius.is_nan()
            || major_radius <= EFF_ZERO
        {
            return Err(SolidError::surface(
                OP_CANONICAL,
                SurfaceFailure::RadiusNotPositive,
            ));
        }

        // In the future, allow user to specify angles
        let domain = anal_uv_domain
            .copied()
            .unwrap_or(Extent2d::from_bounds(0.0, 0.0, 360.0, 360.0));

        let mut torus = Self::new(
            k,
            origin.origin(),
            origin.x_axis(),
            origin.y_axis(),
            domain,
            major_radius,
            minor_radius,
            opts,
        )?;

        // Build NURB; fail cleanly rather than leak a null-NURB object.
        match torus.make_nurb(k) {
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Err(e) => {
                return Err(SolidError::surface_nurb_not_made(
                    OP_CANONICAL,
                    SM_ERR,
                    Err(e),
                ))
            }
            Ok(()) => {}
        }
        if torus.base.base.gw_nurb().is_none() {
            return Err(SolidError::surface(
                OP_CANONICAL,
                SurfaceFailure::Defect {
                    why: "the torus's make_nurb returned success yet left no NURB, though on \
                          success it sets the NURB of the revolution it builds",
                },
            ));
        }
        Ok(torus)
    }

    /// Makes the NURB (`SmSurfOfRevolution::MakeNurb`), the polar converter rebuilt
    /// from the torus's iso circles.
    ///
    /// # Errors
    ///
    /// Those of [`SurfOfRevolution::make_nurb`].
    pub fn make_nurb(&mut self, k: &Kernel) -> Result<()> {
        let shape = self.shape();
        self.base
            .make_nurb_with_sweep_params_using(k, None, &|s, k, p, t| {
                Ok(iso_curve(s, shape, k, p, t, None, false)?.curve)
            })
    }

    /// Maps the NURB domain onto `trim_domain` without changing the shape
    /// (`SmSurfOfRevolution::Reparameterize`, the NURB made first when missing with
    /// the torus's iso circles) and rebuilds the generator and the polar converter.
    ///
    /// # Errors
    ///
    /// Those of [`SurfOfRevolution::reparameterize`].
    pub fn reparameterize(&mut self, k: &Kernel, trim_domain: &Extent2d) -> Result<()> {
        // (GetOrCreateGwNurbPointer: the virtual MakeNurb when missing, status ignored)
        if self.base.base.gw_nurb().is_none() {
            ignore_status(self.make_nurb(k))?;
        }
        let shape = self.shape();
        self.base
            .reparameterize_using(k, trim_domain, &|s, k, p, t| {
                Ok(iso_curve(s, shape, k, p, t, None, false)?.curve)
            })
    }

    /// Sets the STEP domain and rebuilds the NURB and the polar converter
    /// (`SmSurfOfRevolution::AdjustSTEPUVDomain` on a torus: its virtual `MakeNurb`
    /// and `Reparameterize` make the torus's iso circles).
    ///
    /// # Errors
    ///
    /// Those of [`SurfOfRevolution::adjust_step_uv_domain`].
    pub fn adjust_step_uv_domain(
        &mut self,
        k: &Kernel,
        new_step_uv_domain: &Extent2d,
    ) -> Result<()> {
        let shape = self.shape();
        self.base
            .adjust_step_uv_domain_using(k, new_step_uv_domain, &|s, k, p, t| {
                Ok(iso_curve(s, shape, k, p, t, None, false)?.curve)
            })
    }

    /// The `SmSurfOfRevolution` base object, mutable.
    pub fn base_mut(&mut self) -> &mut SurfOfRevolution {
        &mut self.base
    }

    /// The special-case intersection with `plane` and whether the general intersector
    /// is still needed (`SmSurfOfRevolution::IntersectWithPlane` on a torus): the
    /// inherited body, its sweep iso circles (a plane normal to the axis) made by the
    /// torus's `CreateIsoParametricCurve` override. The plane is taken as without
    /// owner, as for [`SurfOfRevolution::intersect_with_plane`].
    ///
    /// # Errors
    ///
    /// Those of [`SurfOfRevolution::intersect_with_plane`] and of the torus's iso
    /// circles.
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

    /// [`Torus::intersect_with_plane`] with the plane's owner: its box is expanded by
    /// the tolerance of the plane's face (`GetFace()->GetTolerance()`).
    ///
    /// # Errors
    ///
    /// Those of [`Torus::intersect_with_plane`]; [`SolidError::Unported`]
    /// (`SmFace::GetTolerance`) for a plane with a face whose tolerance is not cached.
    pub(crate) fn intersect_with_plane_owned(
        &self,
        k: &Kernel,
        plane: &Plane,
        plane_owner: PlaneOwner,
        other_uv_domain: &Extent2d,
        approx_tol_3d: Option<f64>,
    ) -> Result<(bool, SurfaceIntersection)> {
        let shape = self.shape();
        self.base.intersect_with_plane_owned_using(
            k,
            plane,
            plane_owner,
            other_uv_domain,
            approx_tol_3d,
            &|s, k, p, t| Ok(iso_curve(s, shape, k, p, t, None, false)?.curve),
        )
    }

    /// [`Torus::intersect_with_plane_owned`] into `out` (reset first). On an error `out`
    /// keeps what was appended before it, as upstream leaves its output arrays.
    pub(crate) fn intersect_with_plane_owned_into(
        &self,
        k: &Kernel,
        plane: &Plane,
        plane_owner: PlaneOwner,
        other_uv_domain: &Extent2d,
        approx_tol_3d: Option<f64>,
        out: &mut SurfaceIntersection,
    ) -> Result<bool> {
        let shape = self.shape();
        self.base.intersect_with_plane_owned_using_into(
            k,
            plane,
            plane_owner,
            other_uv_domain,
            approx_tol_3d,
            &|s, k, p, t| Ok(iso_curve(s, shape, k, p, t, None, false)?.curve),
            0.0,
            out,
        )
    }

    /// Trims to the NURB domain `new_nurb_uv_domain` (`SmSurfOfRevolution::TrimWithDomain`
    /// on a torus): the inherited body with the torus's `ConvertUVFromNURBSToSTEP` and iso
    /// circles as its virtual calls.
    ///
    /// # Errors
    ///
    /// Those of [`SurfOfRevolution::trim_with_domain`] and of
    /// [`Self::convert_uv_from_nurbs_to_step`] (upstream ignores that status and
    /// reads the corner it may not have written).
    pub fn trim_with_domain(&mut self, k: &Kernel, new_nurb_uv_domain: &Extent2d) -> Result<()> {
        let shape = self.shape();
        self.base.trim_with_domain_using(
            k,
            new_nurb_uv_domain,
            &|s, k, uv| convert_uv_from_nurbs_to_step(s, k, uv),
            &|s, k, p, t| Ok(iso_curve(s, shape, k, p, t, None, false)?.curve),
        )
    }

    /// Not upstream: the torus of a support's own numbers (its placement and two radii) on its
    /// NURBS form `form`, parametrised as the form is, with nothing fitted to the form.
    ///
    /// The support says where the axis and the tube are. What is left to read off the form is
    /// its conventions, and the form's control points and its first meridian give them about
    /// that axis ([`Self::conventions_on`]); [`Self::on_support`] then carries the numbers on
    /// them. The recogniser ([`Self::is_nurb_surface_torus`]) is not asked: it finds a torus
    /// only where it can fit one within its tolerance, from circles through three points of
    /// each iso curve, and a tube that shows a short arc does not fix its circle (the centre
    /// is good to about the points' rounding over the square of the arc, so the meridians'
    /// fitted planes no longer meet in one line: a tube of radius 13.7 that shows 0.1 degrees
    /// is found nowhere). Where it does find the torus, its conventions are the ones read
    /// here, so the surface made is the same to the last bit.
    ///
    /// The result is not proved here: the caller proves that the form lies on it and that it
    /// evaluates as the form (`AnalyticSupport::build`). `None` where the form gives no
    /// reading (it is not rational of degree 2 both ways, an end meridian lies on the axis, or
    /// a call the reading makes fails).
    ///
    /// # Errors
    ///
    /// [`SolidError::Unported`], cancellation and a spent work budget from the reading; those
    /// of [`Self::on_support`].
    pub(crate) fn of_support(
        k: &Kernel,
        placement: Axis2Placement,
        major: f64,
        minor: f64,
        form: &BSplineSurface,
    ) -> Result<Option<Self>> {
        let read = match Self::conventions_on(k, &placement, major, minor, form) {
            Ok(Some(read)) => read,
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Ok(None) | Err(_) => return Ok(None),
        };
        // the frame and sweep the form's end meridians have about the support's axis, as a
        // recognised torus carries them: `on_support` reads only their sides from them
        let mut base = SurfOfRevolution::empty();
        base.planar_generator = true;
        base.position = Axis2Placement::new(placement.origin(), read.x, read.y);
        base.anal_uv_domain = Extent2d::from_bounds(read.sweep.min(), 0.0, read.sweep.max(), 360.0);
        base.swap_uv = read.swap_uv;
        let mut torus = Self {
            base,
            major_radius: major,
            minor_radius: minor,
            inside_out: read.inside_out,
        };
        torus.on_support(k, placement, major, minor, form.copy())?;
        Ok(Some(torus))
    }

    /// Not upstream: what [`Self::of_support`] reads off `form` about a support's axis (the
    /// `placement`'s origin and z) and its tube (of radius `minor`, its centres at `major`
    /// from the axis).
    ///
    /// - **Which way the sweep runs.** Of the net's two directions, the meridians run along
    ///   the one whose columns stay nearer planes through the axis. Every column of a
    ///   revolved net lies in one (the meridians' own and those of the sweep's middle control
    ///   points alike), and a row along the sweep turns about the axis by the sweep's angle.
    ///   Each direction is measured by the column that stands farthest out of the plane
    ///   through the axis and its own farthest point, and the two are compared, with no
    ///   tolerance; a form that is not this torus fails the caller's proof whichever is
    ///   taken. All the columns are read, not the end ones alone: a horn torus's tube can
    ///   start and end on the axis, and then both end rows are points. Equal, the sweep is
    ///   along u, as the recogniser takes it.
    /// - **The sweep's frame and interval**, from the form's end meridians ([`sweep_frame`]),
    ///   both read in one row of the net: at the first meridian's control point farthest from
    ///   the axis, and at the last meridian's point of that row, which is the same point of
    ///   the tube turned by the sweep, so the two are read on the same side of the tube.
    /// - **Which way round the tube runs.** The first meridian turns about its tube's centre
    ///   from its start to 0.45 of its range; the tube is inside out where that turn is
    ///   against the frame. This is the recogniser's test with the support's centre in place
    ///   of the fitted one. The turn is well fixed on any arc: the two points are a tube's
    ///   radius from the centre and at least 0.45 of the arc apart.
    /// - **The side of the axis that centre is on.** A spindle torus's tube crosses the axis,
    ///   and the part of a meridian past the axis lies on the far side from its centre. With
    ///   `ρ` a point's distance from the axis toward the tube's centre and `h` its height,
    ///   `(ρ - R)² + h² = r²` gives `ρ² + h² = r² - R² + 2Rρ`: a point of the torus is on its
    ///   tube centre's side exactly where its distance from the torus's centre, squared, is
    ///   above `r² - R²`. Every point of a ring torus is. It is read at the meridian's point
    ///   farthest from the axis (of its start, its end and its point at 0.45).
    ///
    /// A sphere is read as the torus of `major` 0 ([`super::sphere::Sphere::of_support`]): its
    /// meridian's centre is on the axis, and the meridian never crosses to the far side of it.
    ///
    /// `None` where the form is not rational of degree 2 both ways, has no net, or an end
    /// meridian has no point off the axis.
    ///
    /// # Errors
    ///
    /// Those of the form's control net, its first meridian's extraction and evaluation.
    pub(crate) fn conventions_on(
        k: &Kernel,
        placement: &Axis2Placement,
        major: f64,
        minor: f64,
        form: &BSplineSurface,
    ) -> Result<Option<Conventions>> {
        if form.degree(SurfParamType::U) != 2
            || form.degree(SurfParamType::V) != 2
            || !form.is_rational()
        {
            return Ok(None);
        }
        let (origin, z) = (placement.origin(), placement.z_axis());
        let radial = |p: &Point3| {
            let s = *p - origin;
            s - s.dot(z) * z
        };
        let Some(net) = form.gw_nurb() else {
            return Ok(None);
        };
        let (n, m) = (net.n(), net.m());
        // the net's columns across the sweep, their control points Euclidean, were the sweep
        // along u (`swap_uv` false: a column for each i) or along v (one for each j)
        let columns = |swap_uv: bool| -> Result<Vec<Vec<Point3>>> {
            let (across, along) = if swap_uv { (m, n) } else { (n, m) };
            (0..=across)
                .map(|a| {
                    (0..=along)
                        .map(|b| -> Result<Point3> {
                            let (i, j) = if swap_uv { (b, a) } else { (a, b) };
                            Ok(net.cpt(i, j)?.to_euclid())
                        })
                        .collect()
                })
                .collect()
        };
        // a column's side of the axis: the direction of its point farthest from it (none for
        // a column on the axis, a horn torus's row where its tube touches the axis)
        let side = |column: &[Point3]| -> Option<Vec3> {
            column
                .iter()
                .map(radial)
                .max_by(|a, b| a.length().total_cmp(&b.length()))?
                .unitize()
                .ok()
        };
        // how far a column stands out of the plane through the axis and its farthest point
        let out_of_plane = |column: &[Point3]| -> f64 {
            let Some(side) = side(column) else {
                return 0.0;
            };
            let across = z.cross(side);
            column
                .iter()
                .map(|p| radial(p).dot(across).abs())
                .fold(0.0_f64, f64::max)
        };
        let mut read: Option<(f64, bool, Vec<Vec<Point3>>)> = None;
        for swap_uv in [false, true] {
            let all = columns(swap_uv)?;
            let out = all
                .iter()
                .map(|column| out_of_plane(column.as_slice()))
                .fold(0.0_f64, f64::max);
            if read.as_ref().is_none_or(|(least, ..)| out < *least) {
                read = Some((out, swap_uv, all));
            }
        }
        let Some((_, swap_uv, all)) = read else {
            return Ok(None);
        };
        let (Some(first), Some(last)) = (all.first(), all.last()) else {
            return Ok(None);
        };
        // the end meridians' sides, both in the row of the first meridian's farthest point
        let Some((row, _)) = first
            .iter()
            .map(radial)
            .enumerate()
            .max_by(|(_, a), (_, b)| a.length().total_cmp(&b.length()))
        else {
            return Ok(None);
        };
        let side_in_row = |column: &[Point3]| -> Option<Vec3> {
            column
                .get(row)
                .map(radial)
                .and_then(|out| out.unitize().ok())
        };
        let (Some(first_side), Some(last_side)) = (side_in_row(first), side_in_row(last)) else {
            return Ok(None);
        };
        let Some((x, y, sweep)) = sweep_frame(
            origin,
            z,
            [first_side, last_side],
            [first.clone(), last.clone()],
        ) else {
            return Ok(None);
        };
        let domain = form.natural_uv_domain();
        let generator = form
            .create_iso_parametric_curve(
                k,
                if swap_uv {
                    SurfParamType::V
                } else {
                    SurfParamType::U
                },
                if swap_uv {
                    domain.v_min()
                } else {
                    domain.u_min()
                },
                IsoCurveOptions::default(),
            )?
            .curve;
        let interval = generator.natural_interval();
        let start = generator.evaluate_point(interval.min())?;
        let on = generator.evaluate_point(interval.evaluate(0.45))?;
        let end = generator.evaluate_point(interval.max())?;
        // the side of the axis the first meridian's tube centre is on: that of the meridian's
        // point farthest from the axis where that point is on its tube centre's side, the far
        // side where it lies past the axis (a spindle torus)
        let Some(far) = [start, on, end]
            .into_iter()
            .max_by(|a, b| radial(a).length().total_cmp(&radial(b).length()))
        else {
            return Ok(None);
        };
        let Ok(out) = radial(&far).unitize() else {
            return Ok(None);
        };
        let reach = far - origin;
        let toward = if major == 0.0 || reach.dot(reach) + major * major - minor * minor > 0.0 {
            out
        } else {
            out * -1.0
        };
        let centre = origin + toward * major;
        let inside_out = z.dot((start - centre).cross(on - centre).cross(toward)) < 0.0;
        Ok(Some(Conventions {
            swap_uv,
            inside_out,
            x,
            y,
            sweep,
        }))
    }

    /// Carry a stored support on this torus's parametrisation (the one [`Self::of_support`]
    /// read off the form, or a recognised one). Both converters must use the support's
    /// circle, not the independently fitted circle recognition found.
    pub(crate) fn on_support(
        &mut self,
        k: &Kernel,
        placement: Axis2Placement,
        major: f64,
        minor: f64,
        form: BSplineSurface,
    ) -> Result<()> {
        let domain = form.natural_uv_domain();
        let generator = form
            .create_iso_parametric_curve(
                k,
                if self.base.swap_uv {
                    SurfParamType::V
                } else {
                    SurfParamType::U
                },
                if self.base.swap_uv {
                    domain.v_min()
                } else {
                    domain.u_min()
                },
                IsoCurveOptions::default(),
            )?
            .curve;
        let interval = generator.natural_interval();
        let x = placement.x_axis();
        let z = placement.z_axis();
        let centre = placement.origin() + x * major;
        let (v0, v1) = torus_gen_curve_interval(
            [x, generator.evaluate_point(interval.min())? - centre],
            [x, generator.evaluate_point(interval.max())? - centre],
            z,
            self.inside_out,
            EFF_ZERO_DEG,
        )?;
        // The fitted sweep interval carries the fitted axis's error too. Its ends
        // must come from the form's meridians about the installed support's axis.
        let d = self.base.anal_uv_domain;
        let (_, _, sweep) = sweep_frame(
            placement.origin(),
            z,
            fitted_sides(&self.base.position, d.u_interval()),
            meridians(&form, self.base.swap_uv)?,
        )
        .ok_or_else(|| {
            SolidError::surface(
                OP_REBUILD,
                SurfaceFailure::NurbNotAnalytic {
                    check: AnalyticCheck::MeridianOnAxis,
                },
            )
        })?;
        let circle = Ellipse::new_circle(
            k,
            centre,
            x,
            z,
            Extent1d::from_min_max(v0, v1),
            minor,
            &EllipseOptions {
                dim: 3,
                nurb: Some(&generator),
                inside_out: self.inside_out,
            },
        )?;
        let tube = circle.step_interval();
        self.base.anal_uv_domain =
            Extent2d::from_bounds(sweep.min(), tube.min(), sweep.max(), tube.max());
        self.base.gen_curve = Some(Curve::from(circle));
        self.base.position = placement;
        self.major_radius = major;
        self.minor_radius = minor;
        self.base.base = form;
        self.rebuild_polar_converter(k)
    }

    /// `RebuildPolarConverter` with the torus's iso circles.
    pub(crate) fn rebuild_polar_converter(&mut self, k: &Kernel) -> Result<()> {
        let shape = self.shape();
        self.base.rebuild_polar_converter(k, &|s, k, p, t| {
            Ok(iso_curve(s, shape, k, p, t, None, false)?.curve)
        })
    }

    const fn shape(&self) -> Shape {
        Shape {
            major_radius: self.major_radius,
            minor_radius: self.minor_radius,
            inside_out: self.inside_out,
        }
    }

    /// A copy (`Copy`: the copy constructor, see `Clone`).
    #[must_use]
    pub fn copy(&self) -> Self {
        self.clone()
    }

    // ---- access ---------------------------------------------------------------------

    /// The `SmSurfOfRevolution` base object.
    #[must_use]
    pub const fn base(&self) -> &SurfOfRevolution {
        &self.base
    }

    /// The major radius (`GetMajorRadius`).
    #[must_use]
    pub const fn major_radius(&self) -> f64 {
        self.major_radius
    }

    /// The minor radius (`GetMinorRadius`).
    #[must_use]
    pub const fn minor_radius(&self) -> f64 {
        self.minor_radius
    }

    /// Not upstream: [`torus_line_crossings`] of this torus, whatever its domain.
    #[must_use]
    pub(crate) fn line_crossings(
        &self,
        origin: Point3,
        direction: Vec3,
        reach: f64,
    ) -> Option<Vec<f64>> {
        let position = self.base.position();
        torus_line_crossings(
            (position.origin(), position.z_axis()),
            (self.major_radius, self.minor_radius),
            (origin, direction),
            reach,
        )
    }

    /// Whether the generator's NURB runs against the minor angle (`GetInsideOut`).
    #[must_use]
    pub const fn inside_out(&self) -> bool {
        self.inside_out
    }

    /// `[0, 360] x [0, 360]` (`GetMaxAnalyticDomain`).
    #[must_use]
    pub const fn max_analytic_domain(&self) -> Extent2d {
        Extent2d::from_bounds(0.0, 0.0, 360.0, 360.0)
    }

    /// `SmTorus_TYPE` (`GetType`).
    #[must_use]
    pub const fn type_code(&self) -> i64 {
        Self::TYPE
    }

    /// `"SmTorus"` (`GetTypeString`).
    #[must_use]
    pub const fn type_string(&self) -> &'static str {
        "SmTorus"
    }

    /// `"SmTorus"` (`GetClassString`).
    #[must_use]
    pub const fn class_string(&self) -> &'static str {
        "SmTorus"
    }

    /// `SmTorus_TYPE` or a type the surface of revolution is (`IsKindOf`).
    ///
    /// # Errors
    ///
    /// Those of [`SurfOfRevolution::is_kind_of`].
    pub fn is_kind_of(&self, t: i64) -> Result<bool> {
        if t == Self::TYPE {
            return Ok(true);
        }
        self.base.is_kind_of(t)
    }

    // ---- equality -------------------------------------------------------------------

    /// `operator==`: equal B-spline surfaces (`SmBSplineSurface::operator==`), radii
    /// equal within `SM_EFF_ZERO` and the same inside-out flag.
    #[must_use]
    pub fn approx_eq(&self, other: &Self) -> bool {
        // low work
        if core::ptr::eq(self, other) {
            return true;
        }

        // first check the base
        if !self.base.base.approx_eq(&other.base.base) {
            return false;
        }

        // check equivalence of these objects
        crate::geom::tol::is_zero(self.major_radius - other.major_radius)
            && crate::geom::tol::is_zero(self.minor_radius - other.minor_radius)
            && self.inside_out == other.inside_out
    }

    // ---- offset ---------------------------------------------------------------------

    /// Not upstream (`SmSurface::OffsetCollapses`, WR-464): whether the offset minor
    /// radius is below `tol`, where [`Self::create_offset_surface`] gives no surface.
    #[must_use]
    pub fn offset_collapses(&self, signed_offset_distance: f64, tol: f64) -> bool {
        self.minor_radius + self.offset_sign() * signed_offset_distance < tol
    }

    /// Each reversal changes the sign of Su × Sv relative to the tube's outward normal.
    fn offset_sign(&self) -> f64 {
        if self.base.swap_uv == self.inside_out {
            1.0
        } else {
            -1.0
        }
    }

    /// The torus offset by `signed_offset_distance` along the NURB normal
    /// (`CreateOffsetSurface`): a copy with the minor radius changed by the distance
    /// (negated by each of [`SurfOfRevolution::swap_uv`] and [`Self::inside_out`]),
    /// the generator scaled about its centre and every NURB control point scaled from
    /// the torus origin and moved back towards the axis to keep the major radius.
    /// `None` when the new minor radius is
    /// below `approx_tol_3d`.
    ///
    /// # Errors
    ///
    /// `SM_ERR_NULL_POINTER` without NURB; `InvalidInput` for a generator that is not
    /// a circle (upstream casts it); those of the control points.
    pub fn create_offset_surface(
        &self,
        k: &Kernel,
        signed_offset_distance: f64,
        approx_tol_3d: f64,
    ) -> Result<Option<Self>> {
        // get new radius
        let old_min_radius = self.minor_radius;
        let new_min_radius = self.minor_radius + self.offset_sign() * signed_offset_distance;

        // skip building degenerate or negative radius minor circles
        if new_min_radius < approx_tol_3d {
            return Ok(None);
        }

        // copy the current torus
        let mut off = self.clone();

        // change the minor radius
        off.minor_radius = new_min_radius;

        // scale the NewTorus->GenCurve about circle center
        if off.base.gen_curve.is_some() {
            let circle_origin = gen_circle(off.base.gen_curve.as_ref(), OP_OFFSET)?
                .position
                .origin();
            let scale = new_min_radius / old_min_radius;
            let move_vec = (1.0 - scale) * circle_origin;
            let scale_vec = Vec3::new(scale, scale, scale);
            let mut mv = Axis2Placement::IDENTITY;
            mv.translate(move_vec);
            if let Some(gen) = off.base.gen_curve.as_mut() {
                ignore_status(gen.transform(k, &mv, Some(scale_vec)))?;
            }
        }

        // rebuild the underlying Nurb Surface: just move the Nurb Points
        let origin = self.base.position.origin();
        let z_axis = self.base.position.z_axis();
        let mut first_vec_p_size = 0.0;

        // offset the nurb by combining a scale and a translate
        let scale = new_min_radius / old_min_radius;
        let trans = (1.0 - scale) * self.major_radius;

        let swap_uv = self.base.swap_uv;
        let off_nurb = off
            .base
            .base
            .nurb
            .as_mut()
            .ok_or_else(|| SolidError::surface(OP_OFFSET, SurfaceFailure::NoNurb))?;
        let ix = off_nurb.indices();

        // For every m_pNurb ControlPoint - make inner iteration the Sweep direction
        let (i_cnt, j_cnt) = if swap_uv { (ix.n, ix.m) } else { (ix.m, ix.n) };
        for ii in 0..=i_cnt {
            // move every control point on this sweep curve row
            for jj in 0..=j_cnt {
                // get Control Point Euclidean position
                let (a, b) = if swap_uv { (ii, jj) } else { (jj, ii) };
                let cp = off_nurb.cpt_mut(a, b)?;
                let euclid = to_euclid(*cp);

                // get scale and move directions for this ControlPoint
                let vec = Vec3::new(
                    euclid.x - origin.x,
                    euclid.y - origin.y,
                    euclid.z - origin.z,
                );
                let mut vec_p = vec - vec.dot(z_axis) * z_axis;

                // scale VecP so that the translates are larger in the corners
                if jj == 0 {
                    first_vec_p_size = vec_p.length();
                }
                // (upstream's operator/, not the guarded operator/=)
                vec_p = Div::div(vec_p, first_vec_p_size);

                // move the ControlPoint
                cp.x = (origin.x + vec.x * scale + vec_p.x * trans) * cp.w;
                cp.y = (origin.y + vec.y * scale + vec_p.y * trans) * cp.w;
                cp.z = (origin.z + vec.z * scale + vec_p.z * trans) * cp.w;
            }
        }
        Ok(Some(off))
    }

    // ---- parameter conversion -------------------------------------------------------

    /// The NURB parameters of the STEP parameters `step_uv` (`ConvertUVFromSTEPToNURBS`):
    /// the major angle through the polar converter, the minor angle through the
    /// generator circle's conversion, swapped with [`SurfOfRevolution::swap_uv`].
    ///
    /// # Errors
    ///
    /// `InvalidInput` without converter circle (upstream dereferences it) or for a
    /// generator that is not a circle; those of the conversions.
    pub fn convert_uv_from_step_to_nurbs(&self, k: &Kernel, step_uv: Point2) -> Result<Point2> {
        // convert sweep coordinate
        let polar_curve = self.base.polar_curve().ok_or(SolidError::invalid_input(
            OP_CONVERT,
            "polar converter has no curve",
        ))?;
        let (mut nurbs_x, _exact) =
            self.base
                .polar
                .convert_to_nurbs_parameter(k, polar_curve, step_uv.x, 0.0)?;

        // (Torus GenCurves are centred on 0: the PolarParam is the StepParam)
        let polar_param = step_uv.y;

        // convert GenCurve PolarParam to NurbsParam
        let circle = gen_circle(self.base.gen_curve.as_ref(), OP_CONVERT)?;
        let mut nurbs_y = circle.convert_t_from_step_to_nurbs(k, polar_param)?;

        // m_bSwapUV - Nurb and STEP parameters are swapped
        if self.base.swap_uv {
            core::mem::swap(&mut nurbs_x, &mut nurbs_y);
        }
        Ok(Point2::new(nurbs_x, nurbs_y))
    }

    /// The STEP parameters of the NURB parameters `nurbs_uv` (`ConvertUVFromNURBSToSTEP`):
    /// the sweep parameter through the polar converter, the generator parameter
    /// through the generator circle's conversion.
    ///
    /// # Errors
    ///
    /// `InvalidInput` without converter circle or for a generator that is not a
    /// circle; those of the conversions.
    pub fn convert_uv_from_nurbs_to_step(&self, k: &Kernel, nurbs_uv: Point2) -> Result<Point2> {
        convert_uv_from_nurbs_to_step(&self.base, k, nurbs_uv)
    }

    /// [`Self::convert_uv_from_nurbs_to_step`] with the polar converters' exactness.
    ///
    /// # Errors
    ///
    /// Those of [`Self::convert_uv_from_nurbs_to_step`].
    pub(crate) fn convert_uv_from_nurbs_to_step_exact(
        &self,
        k: &Kernel,
        nurbs_uv: Point2,
    ) -> Result<(Point2, bool)> {
        convert_uv_from_nurbs_to_step_exact(&self.base, k, nurbs_uv)
    }

    // ---- STEP evaluation ------------------------------------------------------------

    /// The point and triangular derivatives at the STEP parameters `uv` (degrees),
    /// clamped to the STEP domain (`EvaluateSTEP`); derivatives are per degree. The
    /// result is laid out `[D, Dv, .., Du, Duv, .., Duu, ..]` (`(hu + 1) * (hv + 1)`
    /// entries, index `i * (hv + 1) + j`); mixed derivatives above the lower order
    /// are `0`.
    ///
    /// # Errors
    ///
    /// `SM_ERR` for orders above 3; `InvalidInput` for unequal orders (upstream asserts
    /// and then indexes as if they were equal).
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
            ));
        }
        if hu != hv {
            return Err(SolidError::invalid_input(
                OP_EVAL_STEP,
                "derivative orders must be equal",
            ));
        }

        // locals
        let mut uv = uv;
        let r_o = self.base.position.origin();
        let r_x = self.base.position.x_axis();
        let r_y = self.base.position.y_axis();
        let s_z = self.base.position.z_axis();
        let maj_r = self.major_radius;
        let min_r = self.minor_radius;
        let min_highest = hu.min(hv);

        // per SMLib practice clamp out of bounds UV points
        if !self.base.anal_uv_domain.contains_point(uv, 0.0) {
            uv = self.base.anal_uv_domain.clamp_point(uv);
        }

        // evaluate expensive trigonometric functions
        let cos_u = det::cos(uv.x * PI / 180.0);
        let sin_u = det::sin(uv.x * PI / 180.0);
        let cos_v = det::cos(uv.y * PI / 180.0);
        let sin_v = det::sin(uv.y * PI / 180.0);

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
            r_o + (maj_r + min_r * cos_v) * (cos_u * r_x + sin_u * r_y) + (min_r * sin_v * s_z),
        );

        // 1st U and V derivatives
        if hu >= 1 {
            set(
                hv + 1,
                (maj_r + min_r * cos_v) * (-sin_u * r_x + cos_u * r_y),
            );
        }
        if hv >= 1 {
            set(
                1,
                (min_r * -sin_v) * (cos_u * r_x + sin_u * r_y) + (min_r * cos_v * s_z),
            );
        }

        // cross derivative dUV
        if hu >= 1 && hv >= 1 && min_highest >= 2 {
            set(hv + 2, (min_r * -sin_v) * (-sin_u * r_x + cos_u * r_y));
        }

        //  cross derivative dUVV
        if hu >= 1 && hv >= 2 && min_highest >= 3 {
            set(hv + 3, (min_r * -cos_v) * (-sin_u * r_x + cos_u * r_y));
        }

        // 2nd U and V derivatives
        if hu >= 2 {
            set(
                2 * hv + 2,
                (maj_r + min_r * cos_v) * (-cos_u * r_x - sin_u * r_y),
            );
        }
        if hv >= 2 {
            set(
                2,
                (min_r * -cos_v) * (cos_u * r_x + sin_u * r_y) - (min_r * sin_v * s_z),
            );
        }

        // cross derivative dUUV
        if hu >= 2 && hv >= 1 && min_highest >= 3 {
            set(2 * hv + 3, (min_r * -sin_v) * (-cos_u * r_x - sin_u * r_y));
        }

        // 3rd U and V derivatives
        if hu >= 3 {
            set(
                3 * hv + 3,
                (maj_r + min_r * cos_v) * (sin_u * r_x - cos_u * r_y),
            );
        }
        if hv >= 3 {
            set(
                3,
                (min_r * sin_v) * (cos_u * r_x + sin_u * r_y) - (min_r * cos_v * s_z),
            );
        }

        // The formulas above are per radian; STEP parameters are in degrees.
        scale_step_angular_derivatives(d, hu, hv, true, true)?;
        Ok(())
    }

    /// The point at the STEP parameters `uv` (`EvaluateSTEPPoint`:
    /// [`Self::evaluate_step`] without derivatives).
    ///
    /// # Errors
    ///
    /// Those of [`Self::evaluate_step`].
    pub fn evaluate_step_point(&self, uv: Point2) -> Result<Point3> {
        self.evaluate_step(uv, 0, 0)?
            .first()
            .copied()
            .ok_or(SolidError::invalid_input(OP_EVAL_STEP, "empty evaluation"))
    }

    // ---- iso curves -----------------------------------------------------------------

    /// The iso-parametric curve at the NURB parameter `iso_parameter` in `surf_param`'s
    /// direction (`CreateIsoParametricCurve`): the B-spline extraction of the NURB
    /// (trimmed to `domain`) as a circle (`SmCircle`) with that NURB, a minor circle
    /// for constant STEP u and a circle about the axis otherwise, over the STEP
    /// interval or, with `domain`, the angles of the curve's ends. A degenerate
    /// extraction is returned as the B-spline.
    ///
    /// A minor circle whose start lies on the axis takes its direction from its midpoint,
    /// as upstream's fallback intends (WR-504; upstream reuses the start vector).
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
        want_uv_iso_curve: bool,
    ) -> Result<RevolutionIsoCurve> {
        iso_curve(
            &self.base,
            self.shape(),
            k,
            surf_param,
            iso_parameter,
            domain,
            want_uv_iso_curve,
        )
    }

    // ---- recognition ----------------------------------------------------------------

    /// The torus with the parameterisation of `test` when `test` is one
    /// (`IsNurbSurfaceTorus`): a rational surface of degree 2 both ways whose
    /// constant-u and constant-v iso curves are circles ([`test_for_iso_circles`] at
    /// `tolerance_scale * ANALYTIC_TOL_SCALE * SM_EFF_ZERO * (1 + |corner points|)` and
    /// the angle tolerance `SM_EFF_ZERO_SQRT * tolerance_scale`), those in one direction
    /// on parallel planes (not one plane) and those in the other on planes through a
    /// common line (the axis); both radii above `SM_EFF_ZERO`. The torus is built from
    /// the circles found, its generator the minor circle over the NURB's first iso
    /// curve, and takes the NURB domain of `test` (through [`Self::reparameterize`]).
    /// `None` when `test` is not a torus (upstream default scale `1`).
    ///
    /// The torus then keeps a copy of `test`'s NURB and rebuilds its analytic data from
    /// it (`SetFromGwNurb`; WR-493: upstream keeps the NURB made from the fitted
    /// circles), except where that rebuild's horn snap would move its radii off the NURB
    /// by more than the test's tolerance: there it keeps the NURB made from the fitted
    /// circles, as upstream (#18195). The generator's interval is measured signed (WR-408;
    /// a failed angle is not a torus), and the major radius is measured from the torus
    /// origin (WR-501).
    ///
    /// # Errors
    ///
    /// Upstream's `SER` statuses (returned as a `TRUE` result without torus): those of
    /// the evaluations, the iso-circle tests, the iso curve and the circle, and of the
    /// constructor; `InvalidInput` when an iso-circle output upstream would read is
    /// missing.
    pub fn is_nurb_surface_torus(
        k: &Kernel,
        test: &BSplineSurface,
        tolerance_scale: f64,
    ) -> Result<Option<Self>> {
        // no work - not a degree 2 rational surface in both directions
        if test.degree(SurfParamType::U) != 2
            || test.degree(SurfParamType::V) != 2
            || !test.is_rational()
        {
            return Ok(None);
        }

        // evaluate Nurb min/max domain points
        let nurb_uv_domain = test.natural_uv_domain();
        let nurb_min_point = test.evaluate_point(nurb_uv_domain.min())?;
        let nurb_max_point = test.evaluate_point(nurb_uv_domain.max())?;

        // scale zero value
        let scaled_zero = tolerance_scale
            * ANALYTIC_TOL_SCALE
            * EFF_ZERO
            * (1.0 + nurb_min_point.max_dimension() + nurb_max_point.max_dimension());
        let ang_tol = EFF_ZERO_SQRT * tolerance_scale;

        // test the sequences of V Direction (U Constant) and U Direction (V Constant)
        // isoCurves for circularity and parallelism; quit when not a torus (not upstream:
        // the direction with fewer knots first, #25640)
        let Some((iso_u, iso_v)) = iso_circles_both_ways(k, test, scaled_zero, ang_tol)? else {
            return Ok(None);
        };

        // see if we have a U or a V oriented torus
        let is_torus_with_swap_uv = iso_u.parallel_planes && !iso_u.same_plane && iso_v.common_axis;
        let is_torus_no_swap_uv = iso_v.parallel_planes && !iso_v.same_plane && iso_u.common_axis;

        // quit when not a properly oriented torus
        if !is_torus_with_swap_uv && !is_torus_no_swap_uv {
            return Ok(None);
        }

        // locals
        let min_uv = nurb_uv_domain.evaluate(0.0, 0.0);
        let missing = || SolidError::invalid_input(OP_NURB_TORUS, "iso circle output not written");

        // Get torus position and parameters: the frame where all circles are parallel,
        // and the one where all circle planes intersect on a common line
        let (swap_uv, ref_iso, other_iso) = if is_torus_no_swap_uv {
            (false, &iso_v, &iso_u)
        } else {
            (true, &iso_u, &iso_v)
        };
        let ref_frame = ref_iso.reference_frame.ok_or_else(missing)?;
        let other_frame = other_iso.reference_frame.ok_or_else(missing)?;
        let min_rad = other_iso.radius.ok_or_else(missing)?;
        let common_point = other_iso.common_line_point.ok_or_else(missing)?;
        let common_vec = other_iso.common_line_vec.ok_or_else(missing)?;

        // get torus origin = MinorCircleCenter projected onto common line
        let torus_origin =
            common_point + common_vec.dot(other_frame.origin() - common_point) * common_vec;

        // not upstream (#3199): the x axis and the sweep interval from the form's own first
        // sweep row's ends about the axis (`sweep_frame`), not from `is_arc`'s fit of it
        let Some((torus_x_axis, torus_y_axis, sweep_ivl)) = sweep_frame(
            torus_origin,
            ref_frame.z_axis(),
            fitted_sides(&ref_frame, ref_iso.angles.ok_or_else(missing)?),
            meridians(test, swap_uv)?,
        ) else {
            return Ok(None);
        };

        // get torus orientation and size
        // not upstream (WR-501, #1470; tangency-labs/smlib@6136a04): the major radius runs
        // from the torus origin, not from the first sweep circle's centre, which lies off
        // the equator when the tube does not start there
        let major_vec = other_frame.origin() - torus_origin;
        let maj_rad = major_vec.length();
        let torus_z_axis = ref_frame.z_axis(); // the frame where all circles are parallel

        // torus must have positive radii
        if min_rad <= EFF_ZERO || maj_rad <= EFF_ZERO {
            return Ok(None);
        }

        // Check GenCurve minor circle rotation direction, its y axis is either +/-
        // sweepCircle z
        let minor_orientation = other_frame.z_axis().cross(major_vec);
        let inside_out = torus_z_axis.dot(minor_orientation) < 0.0;

        // project Nurb Min/Max Point to Torus XY plane to get vec to Center of each
        // GenCurve
        let min_plane_point = point_project_to_plane(nurb_min_point, torus_origin, torus_z_axis);
        let max_plane_point = point_project_to_plane(nurb_max_point, torus_origin, torus_z_axis);
        let start_for_min_angle = (min_plane_point - torus_origin).unitize_or_z();
        let start_for_max_angle = (max_plane_point - torus_origin).unitize_or_z();
        let min_origin = torus_origin + maj_rad * start_for_min_angle;
        let max_origin = torus_origin + maj_rad * start_for_max_angle;

        // Get Vec from Nurb Min/Max points to each genCurve origin
        let vec_min = nurb_min_point - min_origin;
        let vec_max = nurb_max_point - max_origin;

        // get GenCurve min and max angles measured from each GenCurve's origin and start
        // vector
        // not upstream (WR-408, tangency-labs/solidcore#1112): signed angles; a failed
        // angle is not a torus, as the fork. Zero is SM_EFF_ZERO_DEG
        // (tangency-labs/smlib@40344bf, #1471): the ends carry the rounding of their
        // coordinates, so a closed tube's ends differ by ~1e-12 degrees
        let (gen_angle_min, gen_angle_max) = match torus_gen_curve_interval(
            [start_for_min_angle, vec_min],
            [start_for_max_angle, vec_max],
            torus_z_axis,
            inside_out,
            tube_ends_zero_deg(scaled_zero, min_rad),
        ) {
            Ok(ivl) => ivl,
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Err(_) => return Ok(None),
        };

        // Get GenCurve Isoparameter Curve
        let gen_curve_iso = test.create_iso_parametric_curve(
            k,
            if swap_uv {
                SurfParamType::V
            } else {
                SurfParamType::U
            },
            if swap_uv { min_uv.y } else { min_uv.x },
            IsoCurveOptions::default(),
        )?;
        let circle = Ellipse::new_circle(
            k,
            min_origin,
            start_for_min_angle,
            torus_z_axis,
            Extent1d::from_min_max(gen_angle_min, gen_angle_max),
            min_rad,
            &EllipseOptions {
                dim: 3,
                nurb: Some(&gen_curve_iso.curve),
                inside_out,
            },
        )?;

        // The ellipse finalizes its angles against the retained NURB. The surface
        // must use that same interval, rather than the provisional seam-snapped ends.
        let tube = circle.step_interval();
        let anal_uv_domain =
            Extent2d::from_bounds(sweep_ivl.min(), tube.min(), sweep_ivl.max(), tube.max());

        // build a new torus with given GenCurve to force parameterization compatibility
        //    constant U Curve orientations,
        //    constant V Curve centers and radius,
        //    and computed domain
        let fitted = || -> Result<Self> {
            let mut torus = Self::new(
                k,
                torus_origin,
                torus_x_axis,
                torus_y_axis,
                anal_uv_domain,
                maj_rad,
                min_rad,
                TorusOptions {
                    swap_uv,
                    inside_out,
                    circle_nurb: Some(Curve::from(circle.clone())),
                },
            )?;
            // (error recovery: the constructor always stores the given generator)

            // reparameterize the NURB so that AnalyticSurface->NurbDomain ==
            // InputSurface->NurbDomain (status ignored)
            ignore_status(torus.reparameterize(k, &test.natural_uv_domain()))?;
            Ok(torus)
        };
        let mut torus = fitted()?;

        // not upstream (WR-493; the SolidCraft fork's tangency-labs/smlib@7ea6a96): the
        // torus keeps the NURB tested (SetFromGwNurb, whose rebuild's status is ignored).
        // (`test` has a NURB: without one its degrees are 0 and the degree test above
        // returned `None`; the error is kept for a NURB-less surface all the same.)
        let nurb = test.gw_nurb().ok_or_else(|| {
            Failure::new(
                OP_NURB_TORUS,
                SurfaceFailure::Defect {
                    why: "the tested surface has no NURB after the torus was fitted to it, \
                              though without one its degrees are 0 and the fit's degree test \
                              returns no torus",
                },
            )
            .with_status(SM_ERR_NULL_POINTER)
            .into_error()
        })?;
        torus.base.base.nurb = Some(copy_nurb_surface(nurb)).into();
        torus.base.base.nurb_is_borrowed = false;
        ignore_status(torus.rebuild_step_from_nurb_parameters(k))?;

        // not upstream (#18195): the rebuild's horn-torus snap (the fork's af7a4d9) merges
        // radii within its own tolerance, a thousand times the one the circles were found
        // at here (2e-2 a hundred thousand units from the origin). A torus whose radii the
        // rebuild moved by more than this test's tolerance no longer lies on the NURB it
        // keeps. It keeps the NURB made from its fitted circles instead, as upstream does:
        // that torus lies on its own NURB, and the circles were found on `test` within this
        // test's tolerance. A ring torus whose tube comes within a rounding of its axis (a
        // fillet whose writer kept the major radius a hair above the minor) stays a torus.
        if (torus.major_radius() - maj_rad).abs() > scaled_zero
            || (torus.minor_radius() - min_rad).abs() > scaled_zero
        {
            torus = fitted()?;
        }

        // (Notify(SM_NO_COPY) copies the test surface's attributes: not modelled)
        Ok(Some(torus))
    }

    // ---- analytic data from the NURB ------------------------------------------------

    /// Rebuilds the generator, radii, inside-out flag, placement, swap flag, STEP
    /// domain and polar converter from the NURB (`RebuildSTEPFromNURBParameters`): the
    /// NURB must be rational of degree 2 both ways with circular iso curves, those in
    /// one direction on parallel planes and those in the other on planes through a
    /// common line (the axis). Nothing changes when the constant-u iso curves are not
    /// circles.
    ///
    /// # Errors
    ///
    /// `SM_ERR` for another degree or a non-rational NURB, iso circles without the
    /// torus orientation or a degenerate generator; `InvalidInput` when an iso-circle
    /// output upstream would read is missing; those of the iso-circle tests, the
    /// evaluations, the generator extraction and the circle.
    pub fn rebuild_step_from_nurb_parameters(&mut self, k: &Kernel) -> Result<()> {
        let srf = &self.base.base;

        // check m_pNurb - a degree 2 rational surface in at least 1 direction
        if srf.degree(SurfParamType::U) != 2
            || srf.degree(SurfParamType::V) != 2
            || !srf.is_rational()
        {
            return Err(SolidError::surface(
                OP_REBUILD,
                SurfaceFailure::NurbNotAnalytic {
                    check: AnalyticCheck::DegreeAndRationality,
                },
            ));
        }

        // evaluate min/max domain points
        let nurb_uv_domain = srf.natural_uv_domain();
        let nurb_min_point = srf.evaluate_point(nurb_uv_domain.min())?;
        let nurb_max_point = srf.evaluate_point(nurb_uv_domain.max())?;

        // scaled zero value
        let tolerance_scale = 1000.0; // loose because surf is already labeled analytic
        let scaled_zero = tolerance_scale
            * ANALYTIC_TOL_SCALE
            * EFF_ZERO
            * (1.0 + nurb_min_point.max_dimension() + nurb_max_point.max_dimension());
        let ang_tol = EFF_ZERO_SQRT * tolerance_scale;

        // test sequence of V Direction (U Constant) isoCurves for circularity and
        // parallelism
        let iso_u = test_for_iso_circles(k, srf, SurfParamType::U, scaled_zero, ang_tol)?;

        // quit when not a torus (upstream returns FALSE, i.e. SM_SUCCESS)
        if !iso_u.found_circles {
            return Ok(());
        }

        // test sequence of U Direction (V Constant) isoCurves
        let iso_v = test_for_iso_circles(k, srf, SurfParamType::V, scaled_zero, ang_tol)?;

        // see if we have a U or a V oriented torus
        let is_torus_with_swap_uv = iso_u.parallel_planes && iso_v.common_axis;
        let is_torus_no_swap_uv = iso_v.parallel_planes && iso_u.common_axis;

        // quit when not a properly oriented torus
        if !is_torus_with_swap_uv && !is_torus_no_swap_uv {
            return Err(SolidError::surface(
                OP_REBUILD,
                SurfaceFailure::NurbNotAnalytic {
                    check: AnalyticCheck::IsoCirclesNotOfKind,
                },
            ));
        }

        // locals
        let min_uv = nurb_uv_domain.evaluate(0.0, 0.0);
        let missing = || SolidError::invalid_input(OP_REBUILD, "iso circle output not written");

        // Get torus position and parameters
        let (swap_uv, ref_iso, other_iso) = if is_torus_no_swap_uv {
            // frame where all circles are parallel / where all circle planes intersect
            // on a common line
            (false, &iso_v, &iso_u)
        } else {
            (true, &iso_u, &iso_v)
        };
        let mut ref_frame = ref_iso.reference_frame.ok_or_else(missing)?;
        let other_frame = other_iso.reference_frame.ok_or_else(missing)?;
        let min_rad = other_iso.radius.ok_or_else(missing)?;
        let common_point = other_iso.common_line_point.ok_or_else(missing)?;
        let common_vec = other_iso.common_line_vec.ok_or_else(missing)?;

        // get torus origin = MinorCircleCenter projected onto common line
        let torus_origin =
            common_point + common_vec.dot(other_frame.origin() - common_point) * common_vec;

        // not upstream (#3199): the x axis and the sweep interval from the form's own first
        // sweep row's ends about the axis (`sweep_frame`), not from `is_arc`'s fit of it
        let (x_axis, y_axis, sweep_ivl) = sweep_frame(
            torus_origin,
            ref_frame.z_axis(),
            fitted_sides(&ref_frame, ref_iso.angles.ok_or_else(missing)?),
            meridians(srf, swap_uv)?,
        )
        .ok_or_else(|| {
            SolidError::surface(
                OP_REBUILD,
                SurfaceFailure::NurbNotAnalytic {
                    check: AnalyticCheck::MeridianOnAxis,
                },
            )
        })?;

        // Install the origin into pRefFrame.  // [B328]
        let _ = ref_frame.set_canonical(torus_origin, x_axis, y_axis);

        // get torus orientation and size
        let major_vec = other_frame.origin() - ref_frame.origin();
        let mut maj_rad = major_vec.length();

        // not upstream (the fork's tangency-labs/smlib af7a4d9, WR-697): a torus whose
        // generator circles reach the axis is a horn torus (major radius = minor radius),
        // as a revolved circle that reaches the axis is. The two radii, fitted to
        // different iso-circles, differ in their last bits, and a spindle torus's tube
        // would cross the axis there.
        if (maj_rad - min_rad).abs() <= scaled_zero {
            maj_rad = min_rad;
        }

        // Check GenCurve minor circle rotation direction, its y axis is either +/-
        // sweepCircle z
        let torus_z_axis = ref_frame.z_axis();
        let minor_orientation = other_frame.z_axis().cross(major_vec);
        let inside_out = torus_z_axis.dot(minor_orientation) < 0.0;

        let (start_for_min_angle, start_for_max_angle) = {
            // not upstream (the fork's af7a4d9, WR-697): the vec to the Center of the
            // GenCurve at the Nurb Min/Max sweep parameter is the vec to that GenCurve's
            // own center, the circle through three of its points. The Nurb Min/Max Point
            // projected to the Torus XY plane is, on a horn torus whose domain ends where
            // its generators touch the axis, the axis itself: no direction.
            let mut starts = [Vec3::default(); 2];
            for (end, start) in [0.0, 1.0].into_iter().zip(starts.iter_mut()) {
                let sweep = if swap_uv {
                    nurb_uv_domain.evaluate(0.0, end).y
                } else {
                    nurb_uv_domain.evaluate(end, 0.0).x
                };
                let mut on_gen = [Point3::default(); 3];
                for (at, on) in [0.0, 1.0, 2.0].into_iter().zip(on_gen.iter_mut()) {
                    let gen = if swap_uv {
                        nurb_uv_domain.evaluate(at / 3.0, 0.0).x
                    } else {
                        nurb_uv_domain.evaluate(0.0, at / 3.0).y
                    };
                    *on = srf.evaluate_point(if swap_uv {
                        Point2::new(gen, sweep)
                    } else {
                        Point2::new(sweep, gen)
                    })?;
                }
                let [p0, p1, p2] = on_gen;
                let circle = circle_from_3_points(p0, p1, p2, 3, false)?;
                let plane_point = point_project_to_plane(circle.center, torus_origin, torus_z_axis);
                // a GenCurve's center is never on the axis
                *start = (plane_point - torus_origin).unitize()?;
            }
            let [min_start, max_start] = starts;
            (min_start, max_start)
        };
        let min_origin = torus_origin + maj_rad * start_for_min_angle;
        let max_origin = torus_origin + maj_rad * start_for_max_angle;

        // Get Vec from Nurb Min/Max points to each genCurve origin
        let vec_min = nurb_min_point - min_origin;
        let vec_max = nurb_max_point - max_origin;

        // not upstream (WR-408, tangency-labs/solidcore#1112): signed angles
        let (gen_angle_min, gen_angle_max) = torus_gen_curve_interval(
            [start_for_min_angle, vec_min],
            [start_for_max_angle, vec_max],
            torus_z_axis,
            inside_out,
            tube_ends_zero_deg(scaled_zero, min_rad),
        )?;

        // Get GenCurve Isoparameter Curve
        let gen_curve_iso = srf.create_iso_parametric_curve(
            k,
            if swap_uv {
                SurfParamType::V
            } else {
                SurfParamType::U
            },
            if swap_uv { min_uv.y } else { min_uv.x },
            IsoCurveOptions::default(),
        )?;
        let circle = Ellipse::new_circle(
            k,
            min_origin,
            start_for_min_angle,
            torus_z_axis,
            Extent1d::from_min_max(gen_angle_min, gen_angle_max),
            min_rad,
            &EllipseOptions {
                dim: 3,
                nurb: Some(&gen_curve_iso.curve),
                inside_out,
            },
        )?;

        // no work - GenCurve is degenerate
        if circle.is_degenerate(scaled_zero) {
            return Err(SolidError::surface(
                OP_REBUILD,
                SurfaceFailure::NurbNotAnalytic {
                    check: AnalyticCheck::GeneratorDegenerate,
                },
            ));
        }

        // The ellipse finalizes its angles against the retained NURB. The surface
        // must use that same interval, rather than the provisional seam-snapped ends.
        let tube = circle.step_interval();
        let anal_uv_domain =
            Extent2d::from_bounds(sweep_ivl.min(), tube.min(), sweep_ivl.max(), tube.max());

        // set m_pGenCurve
        self.base.gen_curve = Some(Curve::from(circle));

        // set Analytic parameters
        self.major_radius = maj_rad;
        self.minor_radius = min_rad;
        self.inside_out = inside_out;
        self.base.planar_generator = true;
        self.base.position = ref_frame;
        self.base.swap_uv = swap_uv;
        self.base.anal_uv_domain = anal_uv_domain;

        // Set PolarConverter from Nurb midPoint rotation isoParamCurve (status ignored)
        ignore_status(self.rebuild_polar_converter(k))?;
        Ok(())
    }

    // ---- transform ------------------------------------------------------------------

    /// Scales the radii by the optional uniform `scale`, then transforms the surface of
    /// revolution (`Transform`). The identity placement with no or unit scale changes
    /// nothing.
    ///
    /// # Errors
    ///
    /// `SM_ERR` for a non-uniform scale or one below `SM_EFF_ZERO`;
    /// [`SolidError::Unported`] from `SmSurfOfRevolution::Transform` (whose other
    /// statuses upstream ignores), after the radii are scaled.
    pub fn transform(
        &mut self,
        k: &Kernel,
        rotate_n_move: &Axis2Placement,
        scale: Option<Vec3>,
    ) -> Result<()> {
        self.transform_notifying(k, rotate_n_move, scale, &mut |_| Ok(()))
    }

    /// [`Torus::transform`] with the edit notifications of the base surface of revolution's NURB transform sent through
    /// `notify`.
    ///
    /// # Errors
    ///
    /// Those of [`Torus::transform`] and of `notify`.
    pub(crate) fn transform_notifying(
        &mut self,
        k: &Kernel,
        rotate_n_move: &Axis2Placement,
        scale: Option<Vec3>,
        notify: &mut EditNotify<'_>,
    ) -> Result<()> {
        let identity_scale = Vec3::new(1.0, 1.0, 1.0);

        // no work - identity transform
        if rotate_n_move.is_identity(EFF_ZERO) && scale.is_none_or(|s| s.approx_eq(identity_scale))
        {
            return Ok(());
        }

        // check input and get scaling value - only allow uniform scaling
        let mut d_scale = 1.0;
        if let Some(s) = scale {
            if !are_same(s.x, s.y) || !are_same(s.x, s.z) || s.x < EFF_ZERO {
                return Err(SolidError::surface(
                    OP_TRANSFORM,
                    SurfaceFailure::ScaleNotUniform,
                ));
            }
            d_scale = s.x;
        }

        // update cone size
        self.major_radius *= d_scale;
        self.minor_radius *= d_scale;

        // finish the call in the parent function (status ignored upstream), whose
        // polar-converter rebuild reaches the torus's iso circles
        let shape = self.shape();
        ignore_status(self.base.transform_using(
            k,
            rotate_n_move,
            scale,
            &|s, k, p, t| Ok(iso_curve(s, shape, k, p, t, None, false)?.curve),
            notify,
        ))?;

        // all done
        Ok(())
    }

    // ---- I/O ------------------------------------------------------------------------

    /// Reads a torus record (`ReadFromDB`): the major radius, the minor radius and the
    /// inside-out flag (one per line in ASCII files), then the surface of revolution
    /// record. Unreadable ASCII values keep their defaults.
    ///
    /// # Errors
    ///
    /// A failed binary read; those of the surface of revolution record
    /// ([`SurfOfRevolution::read_from_db`]).
    pub fn read_from_db(k: &Kernel, db: &mut DatabaseReader, version: u64) -> Result<Self> {
        // init output object
        let mut torus = Self::empty();

        if db.file_type() == FileType::Ascii {
            if let Some(s) = db.in_stream_mut() {
                extract(s, &mut torus.major_radius);
            }
            db.go_to_next_line();
            if let Some(s) = db.in_stream_mut() {
                extract(s, &mut torus.minor_radius);
            }
            db.go_to_next_line();
            if let Some(v) = db.in_stream_mut().and_then(InputStream::extract_int) {
                torus.inside_out = v != 0;
            }
            db.go_to_next_line();
        } else {
            torus.major_radius = db.read_double()?;
            torus.minor_radius = db.read_double()?;
            torus.inside_out = db.read_boolean()? != 0;
        }

        // read the parent object
        torus.base = SurfOfRevolution::read_from_db(k, db, version)?;

        // all done
        Ok(torus)
    }
}

/// The torus is a surface of revolution (an operand of the inherited
/// intersections, converting its domains through its own `ConvertUVFromNURBSToSTEP`).
impl Revolved for Torus {
    fn as_surf_of_revolution(&self) -> &SurfOfRevolution {
        &self.base
    }

    fn convert_domain_from_nurbs_to_step(
        &self,
        k: &Kernel,
        nurb_domain: &Extent2d,
    ) -> Result<Extent2d> {
        convert_domain_from_nurbs_to_step_with(nurb_domain, |uv| {
            self.convert_uv_from_nurbs_to_step(k, uv)
        })
    }
}

/// Not upstream: where the line through `origin` along unit `direction` crosses the torus of ring
/// radius `major` and tube radius `minor` about `axis` (unit) through `centre`, as distances
/// along it, nearest first, on the whole torus: `Some(vec![])` when the line passes farther than
/// `reach` from it, otherwise its two or four crossings. `None` (decide by a solve) for a line
/// that comes within about `reach` of touching it without crossing it clearly, a torus whose hole
/// is closed or nearly so, and anything not finite. As [`Sphere::line_crossings`](crate::surface::sphere::Sphere::line_crossings).
///
/// The distance from the tube, `|(ρ - R, h)| - r` at height `h` along the axis and distance
/// `ρ` from it, changes along the line by no more than the way gone, so a step of that
/// distance less `reach` passes no point within `reach` of the tube. Its second derivative
/// along the line is at most the larger of `1/ρ` and `1/|(ρ - R, h)|`. So with `m` the
/// smaller of those two lengths and `s` the slope at a point, over the next `0.4 |s| m` the
/// slope keeps its sign and the distance changes by `s² m / 4` at least: a tube nearer than
/// that, ahead, is crossed there exactly once.
#[must_use]
pub(crate) fn torus_line_crossings(
    (centre, axis): (Point3, Vec3),
    (major, minor): (f64, f64),
    (origin, direction): (Point3, Vec3),
    reach: f64,
) -> Option<Vec<f64>> {
    /// Far above what a line that is not nearly touching needs.
    const STEPS: usize = 200;
    // distances from the line's point nearest the centre, so that a far origin costs no digits
    let away = origin - centre;
    let middle = -away.dot(direction);
    let from = away + direction * middle;
    let known = [major, minor, reach, from.length(), direction.length()];
    if !known.iter().all(|x| x.is_finite())
        || minor <= 2.0 * reach
        || major - minor <= 2.0 * reach
        || (axis.length() - 1.0).abs() > 1.0e-9
    {
        return None;
    }
    // at `t` along the line: the distance from the tube (negative inside it), its slope, and
    // the length `m`
    let tube = |t: f64| {
        let p = from + direction * t;
        let height = p.dot(axis);
        let out = p - axis * height;
        let rho = out.length();
        let q = det::hypot(rho - major, height);
        let slope = if rho > 0.0 && q > 0.0 {
            let outward = out.dot(direction) / rho;
            ((rho - major) * outward + height * axis.dot(direction)) / q
        } else {
            0.0
        };
        (q - minor, slope, rho.min(q))
    };
    // the stretch of the line inside the ball that holds every point within `reach`
    let ball = major + minor + reach;
    let nearest = from.length();
    if nearest > ball {
        return Some(Vec::new());
    }
    let end = det::sqrt(ball * ball - nearest * nearest);
    let mut t = -end;
    let mut crossings = Vec::new();
    for _ in 0..STEPS {
        if t >= end {
            return Some(crossings);
        }
        let (distance, slope, m) = tube(t);
        let clear = distance.abs() - reach;
        let steady = 0.4 * slope.abs() * m;
        let change = 0.25 * slope * slope * m;
        if distance * slope > 0.0 {
            // going away from the tube
            t += clear.max(steady);
        } else if distance.abs() + reach < change {
            // crossed once in the steady stretch, and left by more than `reach` at its end
            let at = crossing_within(t, t + steady, |t| {
                let (distance, slope, _) = tube(t);
                (distance, slope)
            });
            crossings.push(middle + at);
            t += steady;
        } else if clear > 0.0 {
            t += clear;
        } else {
            return None;
        }
    }
    None
}

/// The one zero between `from` and `to` of a function that keeps the sign of its slope there,
/// `value` giving it and its slope: by Newton's steps, halving where one leaves the bracket.
fn crossing_within(from: f64, to: f64, value: impl Fn(f64) -> (f64, f64)) -> f64 {
    let (mut before, mut after) = (from, to);
    let (first, _) = value(from);
    let mut t = from;
    for _ in 0..60 {
        let (distance, slope) = value(t);
        if distance == 0.0 {
            break;
        }
        if distance * first > 0.0 {
            before = t;
        } else {
            after = t;
        }
        let newton = t - distance / slope;
        let next = if newton > before && newton < after {
            newton
        } else {
            0.5 * (before + after)
        };
        let moved = (next - t).abs();
        t = next;
        if moved <= 1.0e-14 * (1.0 + t.abs()) {
            break;
        }
    }
    t
}

/// `SmTorus::CreateIsoParametricCurve` of the surface of revolution `rev` of a torus
/// of `shape` (also called from the base class's rebuilds, where it is virtual).
/// The control points, Euclidean, of the form's first and last meridians: the columns of its
/// net at the sweep's two ends (the sweep is along u, or along v with `swap_uv`). A clamped
/// end's column is that boundary curve's own control polygon, and a meridian lies in a plane
/// through the axis, so every one of its control points has the meridian's angle about the
/// axis.
fn meridians(srf: &BSplineSurface, swap_uv: bool) -> Result<[Vec<Point3>; 2]> {
    let nurb = srf.gw_nurb().ok_or_else(|| {
        Failure::new(
            OP_NURB_TORUS,
            SurfaceFailure::Defect {
                why: "the meridians' form has no NURB, though every caller first extracts an \
                          iso curve from it or tests its degrees, which fail or return without one",
            },
        )
        .with_status(SM_ERR_NULL_POINTER)
        .into_error()
    })?;
    let (n, m) = (nurb.n(), nurb.m());
    let column = |end: bool| -> Result<Vec<Point3>> {
        if swap_uv {
            let j = if end { m } else { 0 };
            (0..=n).map(|i| Ok(nurb.cpt(i, j)?.to_euclid())).collect()
        } else {
            let i = if end { n } else { 0 };
            (0..=m).map(|j| Ok(nurb.cpt(i, j)?.to_euclid())).collect()
        }
    };
    Ok([column(false)?, column(true)?])
}

/// The directions, about the axis, of the fitted first sweep row's ends (`is_arc`'s frame and
/// angles): [`sweep_frame`] reads only their sides from them.
fn fitted_sides(frame: &Axis2Placement, angles: Extent1d) -> [Vec3; 2] {
    let at = |deg: f64| {
        let a = deg * PI / 180.0;
        det::cos(a) * frame.x_axis() + det::sin(a) * frame.y_axis()
    };
    [at(angles.min()), at(angles.max())]
}

/// Not upstream (#3199): a recognised torus's x axis, y axis and sweep interval (degrees) from
/// its form's first and last meridians (`meridians`: their control points, exact data), about
/// the axis through `origin` along the unit `z`. A meridian lies in a plane through the axis,
/// so its control points share its angle on the side the tube's centre is on, and the
/// opposite angle past the axis (a spindle torus's tube crosses it); `sides` (the fitted
/// row's end directions, [`fitted_sides`]) says which side that is, and nothing else. Each
/// meridian's angle is read at its control point farthest from the axis on that side: x is
/// the first meridian's direction square to the axis (so the interval starts at 0), y `z x
/// x`, and the interval's end the last meridian's angle from x about z (`atan2` in that
/// frame), a closed sweep (within `SM_EFF_ZERO_SQRT` of 0) at 360, as `is_arc` maps its end.
/// `is_arc` fitted the first sweep row's circle through three samples, so on a short arc its
/// centre, and with it the x axis and the end angle, was off the axis by its conditioning
/// (1e-14 rad on #3185's grooves); the converter centres the sweep circle on the axis, so its
/// ends and its inside now agree to rounding. `None` when a meridian has no control point off
/// the axis on its side.
fn sweep_frame(
    origin: Point3,
    z: Vec3,
    sides: [Vec3; 2],
    [first, last]: [Vec<Point3>; 2],
) -> Option<(Vec3, Vec3, Extent1d)> {
    let radial = |p: &Point3| {
        let s = *p - origin;
        s - s.dot(z) * z
    };
    let farthest = |ps: &[Point3], side: Vec3| {
        ps.iter()
            .map(radial)
            .filter(|r| r.dot(side) > 0.0)
            .max_by(|a, b| a.length().total_cmp(&b.length()))
    };
    let [first_side, last_side] = sides;
    let x = farthest(&first, first_side)?.unitize().ok()?;
    let y = z.cross(x);
    let e = farthest(&last, last_side)?;
    let mut end_deg = det::atan2(e.dot(y), e.dot(x)) * 180.0 / PI;
    if end_deg.abs() < EFF_ZERO_SQRT {
        end_deg = 360.0;
    } else if end_deg < 0.0 {
        end_deg += 360.0;
    }
    Some((x, y, Extent1d::from_min_max(0.0, end_deg)))
}

fn iso_curve(
    rev: &SurfOfRevolution,
    shape: Shape,
    k: &Kernel,
    surf_param: SurfParamType,
    iso_parameter: f64,
    domain: Option<&Extent2d>,
    want_uv_iso_curve: bool,
) -> Result<RevolutionIsoCurve> {
    // get the BSplineCurve (status ignored upstream, which then reads the curve)
    let iso = rev.base.create_iso_parametric_curve(
        k,
        surf_param,
        iso_parameter,
        IsoCurveOptions {
            domain: domain.copied(),
            uv_iso_curve: want_uv_iso_curve,
        },
    )?;

    // low work - when curve is degenerate don't bother making a circle
    if iso.curve.is_degenerate(k, EFF_ZERO, None)? {
        return Ok(RevolutionIsoCurve {
            curve: Curve::from(iso.curve),
            max_gap_3d: iso.max_gap_3d,
            uv_iso_curve: iso.uv_iso_curve,
        });
    }

    // locals
    let step_param = if rev.swap_uv {
        if surf_param == SurfParamType::U {
            SurfParamType::V
        } else {
            SurfParamType::U
        }
    } else {
        surf_param
    };
    let torus_origin = rev.position.origin();
    let torus_x_axis = rev.position.x_axis();
    let torus_y_axis = rev.position.y_axis();
    let torus_z_axis = rev.position.z_axis();

    // Get IsoCurve Nurb endPoints (statuses ignored upstream)
    let nurb_ivl = iso.curve.natural_interval();
    let nurb_min_point = iso.curve.evaluate_point(nurb_ivl.min())?;
    let nurb_max_point = iso.curve.evaluate_point(nurb_ivl.max())?;
    let nurb_min_vec = nurb_min_point - torus_origin;

    // get iso circle parameters
    let (circle_center, x_axis, y_axis, radius, inside_out, anal_domain) = if step_param
        == SurfParamType::U
    {
        // return minor isoCurve circle
        let mut x_axis = torus_z_axis.cross(nurb_min_vec.cross(torus_z_axis));
        let mut length = x_axis.length();
        // the tube point that fixes the meridian plane: the start, or the mid point when
        // the start is on the axis
        let mut probe = nurb_min_point;
        if length < EFF_ZERO_SQRT {
            // not upstream (WR-504, #1514): the direction comes from the mid point, as the
            // fallback intends (upstream uses the start vector again, which is zero on the
            // axis); it is read now, so a failed evaluation propagates (the fork's SER,
            // smlib@672a437ee; v1.0.1 ignores it)
            let mid_point = iso.curve.evaluate_point(nurb_ivl.evaluate(0.5))?;
            let mid_vec = mid_point - torus_origin;
            x_axis = torus_z_axis.cross(mid_vec.cross(torus_z_axis));
            length = x_axis.length();
            probe = mid_point;
        }
        // not upstream: the probe point fixes the meridian plane but not the side. On a
        // spindle torus the tube can lie past the axis, where a point's radial direction
        // points away from the minor circle's centre (R 1, r 2: v 120..240 starts on the
        // axis with its mid at -X; v 150..210 starts at -X), while the centre is at +X R.
        // Upstream takes the radial direction as is and centres the circle on the wrong
        // side. Take the side whose centre puts the probe on the minor circle. A
        // three-point circle would fail for a full tube, whose start and end coincide.
        // Off the folded part the probe's own side is the nearer one, as upstream.
        if length >= EFF_ZERO_SQRT {
            let off_circle = |side: f64| {
                let centre = torus_origin + (side * shape.major_radius / length) * x_axis;
                ((probe - centre).length() - shape.minor_radius).abs()
            };
            if off_circle(-1.0) < off_circle(1.0) {
                x_axis = -x_axis;
            }
        }
        x_axis = Div::div(x_axis, length);
        (
            rev.position.origin() + shape.major_radius * x_axis,
            x_axis,
            torus_z_axis,
            shape.minor_radius,
            shape.inside_out,
            rev.anal_uv_domain.v_interval(),
        )
    } else {
        // return sweep isoCurve circle
        let circle_center = rev.position.origin() + nurb_min_vec.dot(torus_z_axis) * torus_z_axis;
        (
            circle_center,
            torus_x_axis,
            torus_y_axis,
            (nurb_min_point - circle_center).length(),
            false,
            rev.anal_uv_domain.u_interval(),
        )
    };

    // get isoParamCurve domain
    let circle_anal_domain = if domain.is_none() {
        // when using the current domain
        anal_domain
    } else {
        // get angles to min/max points inside periodic interval (statuses ignored
        // upstream; a failed angle is 0)
        let circle_z_axis = x_axis.cross(y_axis);
        let circle_min_vec = nurb_min_point - circle_center;
        let circle_max_vec = nurb_max_point - circle_center;
        let min_ang_rad =
            ignored(circle_z_axis.ccw_angle_between(x_axis, circle_min_vec))?.unwrap_or(0.0);
        let max_ang_rad =
            ignored(circle_z_axis.ccw_angle_between(x_axis, circle_max_vec))?.unwrap_or(0.0);
        let min_ang_deg = anal_domain
            .contains_periodic_value(min_ang_rad * 180.0 / PI, 360.0, -1.0)
            .periodic_value;
        let mut max_ang_deg = anal_domain
            .contains_periodic_value(max_ang_rad * 180.0 / PI, 360.0, -1.0)
            .periodic_value;

        // when both values are on a closed interval seam
        if anal_domain.is_closed(360.0)
            && anal_domain
                .is_value_on_periodic_boundary(min_ang_deg, 360.0, EFF_ZERO)
                .0
            && anal_domain
                .is_value_on_periodic_boundary(max_ang_deg, 360.0, EFF_ZERO)
                .0
        {
            // set interval to whole domain
            anal_domain
        } else {
            // set isoCurve analytic domain accounting for m_binside reversals
            if (max_ang_deg - min_ang_deg).abs() < anal_domain.length() - EFF_ZERO {
                max_ang_deg = min_ang_deg + anal_domain.length();
            }
            let mut ivl = Extent1d::new();
            let _ = ivl.set_min_max(
                min2(min_ang_deg, max_ang_deg),
                max2(min_ang_deg, max_ang_deg),
            );
            ivl
        }
    };

    // create the circle using the isoCurve parameterization
    let circle = Ellipse::new_circle(
        k,
        circle_center,
        x_axis,
        y_axis,
        circle_anal_domain,
        radius,
        &EllipseOptions {
            dim: 3,
            nurb: Some(&iso.curve),
            inside_out,
        },
    )?;
    Ok(RevolutionIsoCurve {
        curve: Curve::from(circle),
        max_gap_3d: iso.max_gap_3d,
        uv_iso_curve: iso.uv_iso_curve,
    })
}

/// The body of `ConvertUVFromNURBSToSTEP` on the surface of revolution `base` of a
/// torus (the trim's `UpdateAnalyticalDomain` reaches it through its base).
fn convert_uv_from_nurbs_to_step(
    base: &SurfOfRevolution,
    k: &Kernel,
    nurbs_uv: Point2,
) -> Result<Point2> {
    Ok(convert_uv_from_nurbs_to_step_exact(base, k, nurbs_uv)?.0)
}

/// [`convert_uv_from_nurbs_to_step`] with the polar converters' exactness: `false` where
/// the sweep or generator angle is not a closed form's.
fn convert_uv_from_nurbs_to_step_exact(
    base: &SurfOfRevolution,
    k: &Kernel,
    nurbs_uv: Point2,
) -> Result<(Point2, bool)> {
    // m_bSwapUV - Nurb and STEP parameters are swapped
    let nurb_uv = if base.swap_uv {
        Point2::new(nurbs_uv.y, nurbs_uv.x)
    } else {
        nurbs_uv
    };

    // convert sweep coordinate
    let polar_curve = base.polar_curve().ok_or(SolidError::invalid_input(
        OP_CONVERT,
        "polar converter has no curve",
    ))?;
    let (step_x, exact_x) = base
        .polar
        .convert_to_polar_parameter(k, polar_curve, nurb_uv.x)?;

    // convert genCurve NurbParam to PolarParam
    let circle = gen_circle(base.gen_curve.as_ref(), OP_CONVERT)?;
    let (polar_param, exact_y) = circle.convert_t_from_nurbs_to_step_exact(k, nurb_uv.y)?;
    Ok((Point2::new(step_x, polar_param), exact_x && exact_y))
}

/// Not upstream (WR-408, tangency-labs/solidcore#1112; the SolidCraft fork's
/// `sm_TorusGenCurveInterval`): the generating circle's analytic interval, in degrees,
/// from the NURB's first and last points, each given as `[x, vec]`: its circle's unit X
/// axis (from the torus axis out to the circle's centre) and the vector from that centre
/// to the point. Each angle is measured counter-clockwise from X toward the torus's
/// `z_axis` (about `x * z_axis`), as `EvaluateSTEP` measures V, over a whole turn; an
/// inside-out torus runs its NURB the other way round, so its last point starts the
/// interval. Angles within `zero_deg` of 0 snap to it, and the end is lifted a turn
/// when it is not above the start by `zero_deg`. Both callers pass `SM_EFF_ZERO_DEG`
/// (the rebuild, and [`Torus::is_nurb_surface_torus`] as of tangency-labs/smlib@40344bf,
/// #1471). Upstream measured both with the unsigned `AngleBetween`, which mirrors an
/// interval below the equator or past 180 degrees (-90..90 became 90..450, the inner
/// half of the tube).
///
/// # Errors
///
/// Those of `CCWAngleBetween`.
fn torus_gen_curve_interval(
    first: [Vec3; 2],
    last: [Vec3; 2],
    z_axis: Vec3,
    inside_out: bool,
    zero_deg: f64,
) -> Result<(f64, f64)> {
    let [x_first, vec_first] = first;
    let [x_last, vec_last] = last;
    let first_rad = x_first
        .cross(z_axis)
        .ccw_angle_between(x_first, vec_first)?;
    let last_rad = x_last.cross(z_axis).ccw_angle_between(x_last, vec_last)?;
    let first_deg = 180.0 * first_rad / PI;
    let last_deg = 180.0 * last_rad / PI;
    let (mut low, mut high) = if inside_out {
        (last_deg, first_deg)
    } else {
        (first_deg, last_deg)
    };
    if low.abs() < zero_deg {
        low = 0.0;
    }
    if high.abs() < zero_deg {
        high = 0.0;
    }
    // (not upstream, solidcore#3339's S0049/S0332) ends that are one point within
    // `zero_deg` close a whole turn exactly
    if (high - low).abs() < zero_deg {
        high = low;
    }
    if high < low + zero_deg {
        high += 360.0;
    }
    Ok((low, high))
}

/// Not upstream (the Dutchman stress corpus S0049 and S0332): the angle, in degrees, within
/// which a torus's generating circle's ends found from its NURB are one point. The ends
/// carry the rounding of their coordinates, `scaled_zero` (the recogniser's length zero,
/// grown with the points' size), which turns through `scaled_zero / minor` radians about a
/// tube of radius `minor`; at least `SM_EFF_ZERO_DEG`. A thin tube far from the origin (r
/// 0.05 mm at 1000 mm) has its closed ends ~1.6e-9 degrees apart: taken as not quite a turn,
/// the torus's tube interval ended short of its generator's and the check refused it
/// (`SmSurfOfRevolution` test #2, `SmTorus` test #2).
fn tube_ends_zero_deg(scaled_zero: f64, minor: f64) -> f64 {
    let turned = if minor > 0.0 {
        (scaled_zero / minor).to_degrees()
    } else {
        0.0
    };
    if turned.is_finite() {
        EFF_ZERO_DEG.max(turned)
    } else {
        EFF_ZERO_DEG
    }
}

/// Not upstream: the content digest ([`crate::geom::content`]).
impl crate::geom::content::Content for Torus {
    fn content(&self, d: &mut crate::geom::content::Digest) -> Option<()> {
        let Self {
            base,
            major_radius,
            minor_radius,
            inside_out,
        } = self;
        d.tag(0x70);
        base.content(d)?;
        d.f64(*major_radius);
        d.f64(*minor_radius);
        d.bool(*inside_out);
        Some(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::surface::SurfaceFailure;

    fn canonical(k: &Kernel, swap: bool, inside_out: bool) -> Torus {
        let frame = Axis2Placement::new(
            Vec3::new(1.0, 2.0, 0.5),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
        );
        Torus::create_canonical(
            k,
            &frame,
            3.0,
            1.0,
            TorusOptions {
                swap_uv: swap,
                inside_out,
                circle_nurb: None,
            },
            None,
        )
        .expect("torus")
    }

    #[test]
    fn iso_circle_full_turn_domains_and_conversions() {
        let k = Kernel::default();
        let frames = [
            Axis2Placement::IDENTITY,
            Axis2Placement::new(
                Vec3::new(1.0, 2.0, 0.5),
                Vec3::new(0.0, 1.0, 0.0),
                Vec3::new(0.0, 0.0, 1.0),
            ),
        ];
        for frame in &frames {
            for shift in [0.0, 45.0] {
                let analytic = Extent2d::from_bounds(shift, shift, shift + 360.0, shift + 360.0);
                for swap in [false, true] {
                    for inside_out in [false, true] {
                        let mut t = Torus::create_canonical(
                            &k,
                            frame,
                            3.0,
                            1.0,
                            TorusOptions {
                                swap_uv: swap,
                                inside_out,
                                circle_nurb: None,
                            },
                            Some(&analytic),
                        )
                        .expect("torus");

                        // The constructor orients the generator but
                        // deliberately leaves the torus flag false. Exercise
                        // consistently oriented iso circles here.
                        t.inside_out = inside_out;
                        let domain = t.base.base.natural_uv_domain();
                        for minor in [true, false] {
                            let param = if minor == swap {
                                SurfParamType::V
                            } else {
                                SurfParamType::U
                            };
                            let fixed = if param == SurfParamType::U {
                                domain.u_interval().evaluate(0.25)
                            } else {
                                domain.v_interval().evaluate(0.25)
                            };
                            for explicit in [false, true] {
                                let iso = t
                                    .create_iso_parametric_curve(
                                        &k,
                                        param,
                                        fixed,
                                        explicit.then_some(&domain),
                                        false,
                                    )
                                    .expect("iso circle");
                                let CurveKind::Ellipse(circle) = iso.curve.kind() else {
                                    panic!("expected circle");
                                };
                                let interval = circle.step_interval();
                                assert!(
                                    (interval.min() - shift).abs() < 1e-9
                                        && (interval.max() - (shift + 360.0)).abs() < 1e-9,
                                    "minor={minor} explicit={explicit} swap={swap} inside_out={inside_out}: {interval:?}"
                                );
                                for fraction in [0.0, 0.25, 0.5, 0.75, 1.0] {
                                    let step = interval.evaluate(fraction);
                                    let nurb = circle
                                        .convert_t_from_step_to_nurbs(&k, step)
                                        .expect("STEP to NURBS");
                                    assert!(nurb.is_finite());
                                    let back = circle
                                        .convert_t_from_nurbs_to_step(&k, nurb)
                                        .expect("NURBS to STEP");
                                    assert!(back.is_finite());
                                    let p =
                                        circle.base().evaluate_point(nurb).expect("NURBS point");
                                    let requested = circle
                                        .evaluate_step_point(step)
                                        .expect("requested STEP point");
                                    let returned = circle
                                        .evaluate_step_point(back)
                                        .expect("returned STEP point");
                                    assert!((p - requested).length() < 1e-9);
                                    assert!((p - returned).length() < 1e-9);
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    /// A torus of radii 10 and 3 about `centre`, its axis along z.
    fn ring(k: &Kernel, centre: Point3) -> Torus {
        crate::primitive::api_primitives::create_torus_surface(k, centre, 10.0, 3.0).unwrap()
    }

    /// Lines square to the axis through it cross the tube at `10 ± √(9 - z²)` on both sides,
    /// lines along the axis at `±√(9 - (x - 10)²)`: the circle of the tube's section.
    #[test]
    fn a_line_crosses_a_torus_where_its_section_circle_says() {
        let k = Kernel::default();
        let centre = Vec3::new(4.0, -7.0, 2.5);
        let torus = ring(&k, centre);
        let near = |got: Vec<f64>, want: &[f64]| {
            assert_eq!(got.len(), want.len(), "{got:?} {want:?}");
            for (g, w) in got.iter().zip(want) {
                assert!((g - w).abs() < 1e-10, "{got:?} {want:?}");
            }
        };
        for i in -14..=14 {
            let z = 0.2 * f64::from(i);
            let half = (9.0 - z * z).sqrt();
            let across = torus.line_crossings(
                centre + Vec3::new(-30.0, 0.0, z),
                Vec3::new(1.0, 0.0, 0.0),
                1e-3,
            );
            near(
                across.unwrap(),
                &[20.0 - half, 20.0 + half, 40.0 - half, 40.0 + half],
            );
            let along = torus.line_crossings(
                centre + Vec3::new(0.0, 10.0 + z, 20.0),
                Vec3::new(0.0, 0.0, -1.0),
                1e-3,
            );
            near(along.unwrap(), &[20.0 - half, 20.0 + half]);
        }
        // through the hole, beside the ring, and over it: no crossing
        for (o, d) in [
            (Vec3::new(1.0, 2.0, 30.0), Vec3::new(0.0, 0.0, -1.0)),
            (Vec3::new(-30.0, 13.1, 0.0), Vec3::new(1.0, 0.0, 0.0)),
            (Vec3::new(-30.0, 0.0, 3.1), Vec3::new(1.0, 0.0, 0.0)),
        ] {
            near(torus.line_crossings(centre + o, d, 1e-3).unwrap(), &[]);
        }
        // touching it, from outside, on top, and in the hole: a solve decides
        for (o, d) in [
            (Vec3::new(-30.0, 13.0, 0.0), Vec3::new(1.0, 0.0, 0.0)),
            (Vec3::new(-30.0, 0.0, 3.0), Vec3::new(1.0, 0.0, 0.0)),
            (Vec3::new(7.0, 0.0, 30.0), Vec3::new(0.0, 0.0, -1.0)),
        ] {
            assert_eq!(torus.line_crossings(centre + o, d, 1e-3), None);
        }
        // from 1e10 away, where a distance's last digit is 2e-6
        let far = Vec3::new(-1.0e10, 1.5, 0.0);
        let at = torus
            .line_crossings(centre + far, Vec3::new(1.0, 0.0, 0.0), 1e-3)
            .unwrap();
        let (outer, inner) = (166.75_f64.sqrt(), 46.75_f64.sqrt());
        assert_eq!(at.len(), 4);
        for (t, x) in at.iter().zip([-outer, -inner, inner, outer]) {
            assert!((t - (1.0e10 + x)).abs() < 1e-5, "{at:?}");
        }
    }

    /// Slanted lines cross a torus wherever the sign of its equation
    /// `(x² + y² + z² + R² - r²)² - 4 R² (x² + y²)` changes along them, and nowhere else.
    #[test]
    fn a_slanted_line_crosses_a_torus_where_its_equation_changes_sign() {
        let k = Kernel::default();
        let torus = ring(&k, Vec3::ZERO);
        let equation = |p: Point3| {
            let round = p.x * p.x + p.y * p.y;
            let sum = round + p.z * p.z + 91.0;
            sum * sum - 400.0 * round
        };
        let mut counts = [0; 5];
        for i in -9..=9 {
            for j in -6..=6 {
                let to = Vec3::new(f64::from(i) * 1.37, f64::from(j) * 1.9, f64::from(j) * 0.41);
                let o = Vec3::new(-21.0, 6.5, 11.0 + f64::from(i));
                let d = (to - o) * (1.0 / (to - o).length());
                let Some(crossings) = torus.line_crossings(o, d, 1e-3) else {
                    continue;
                };
                let inside = |t: f64| equation(o + d * t) < 0.0;
                let mut last = 0.0;
                for (n, &t) in crossings.iter().enumerate() {
                    assert!(t > last, "{o:?} {d:?}: {crossings:?}");
                    assert_eq!(inside(t - 1e-7), n % 2 == 1, "{o:?} {d:?}: {crossings:?}");
                    assert_eq!(inside(t + 1e-7), n % 2 == 0, "{o:?} {d:?}: {crossings:?}");
                    last = t;
                }
                let changes = (0..12_000)
                    .map(|n| 0.005 * f64::from(n))
                    .filter(|&t| inside(t) != inside(t + 0.005))
                    .count();
                assert_eq!(changes, crossings.len(), "{o:?} {d:?}: {crossings:?}");
                counts[crossings.len()] += 1;
            }
        }
        assert!(
            counts[0] > 5 && counts[2] > 20 && counts[4] > 3,
            "{counts:?}"
        );
    }

    #[test]
    fn step_and_nurb_points_agree() {
        let k = Kernel::default();
        for swap in [false, true] {
            for inside_out in [false, true] {
                let t = canonical(&k, swap, inside_out);
                assert!(t.base.have_polar_conversion());
                for (u, v) in [(10.0, 20.0), (100.0, 250.0), (359.0, 1.0), (0.0, 0.0)] {
                    let step = Point2::new(u, v);
                    let p = t.evaluate_step_point(step).expect("eval");
                    let nurb = t.convert_uv_from_step_to_nurbs(&k, step).expect("to nurbs");
                    let q = t.base.base.evaluate_point(nurb).expect("nurb eval");
                    assert!((p - q).length() < 1e-9, "{swap} {inside_out} {u} {v}");
                    let back = t.convert_uv_from_nurbs_to_step(&k, nurb).expect("to step");
                    let r = t.evaluate_step_point(back).expect("eval back");
                    assert!((p - r).length() < 1e-9);
                }
            }
        }
    }

    #[test]
    fn trim_with_domain_keeps_the_shape() {
        let k = Kernel::default();
        for swap in [false, true] {
            let mut t = canonical(&k, swap, false);
            let d = t.base.base.natural_uv_domain();
            let (lo, hi) = (d.min(), d.max());
            let trim = Extent2d::from_bounds(
                lo.x + 0.25 * (hi.x - lo.x),
                lo.y + 0.125 * (hi.y - lo.y),
                lo.x + 0.75 * (hi.x - lo.x),
                lo.y + 0.5 * (hi.y - lo.y),
            );
            t.trim_with_domain(&k, &trim).expect("trim");
            let nd = t.base.base.natural_uv_domain();
            assert!(nd.is_contained_by(&trim, 1e-12) && trim.is_contained_by(&nd, 1e-12));
            let p = t.base.base.evaluate_point(trim.min()).expect("eval");
            let back = t
                .convert_uv_from_nurbs_to_step(&k, trim.min())
                .expect("to step");
            let q = t.evaluate_step_point(back).expect("eval step");
            assert!((p - q).length() < 1e-9, "{swap}");
            let big = Extent2d::from_bounds(lo.x - 1.0, lo.y, hi.x, hi.y);
            assert!(t.trim_with_domain(&k, &big).is_err());
        }
    }

    #[test]
    fn rejects_degenerate_radii() {
        let k = Kernel::default();
        let frame = Axis2Placement::IDENTITY;
        for (a, b) in [(0.0, 1.0), (1.0, 0.0), (f64::NAN, 1.0), (-1.0, 0.5)] {
            let e = Torus::create_canonical(&k, &frame, a, b, TorusOptions::default(), None)
                .unwrap_err();
            assert_eq!(e.upstream_status(), Some(SM_ERR));
            assert_eq!(e.operation(), OP_CANONICAL);
            assert_eq!(
                e.surface_failure(),
                Some(&SurfaceFailure::RadiusNotPositive)
            );
            assert_eq!(e.kind(), crate::error::ErrorKind::InvalidInput);
        }
    }

    /// The torus's failures carry a typed reason and keep the status, kind and operation
    /// of the bare status each replaced.
    #[test]
    fn torus_failures_keep_their_upstream_answers() {
        let k = Kernel::default();
        let mut t = canonical(&k, false, false);
        let e = t.evaluate_step(Point2::new(0.0, 0.0), 4, 4).unwrap_err();
        assert_eq!(e.upstream_status(), Some(SM_ERR));
        assert_eq!(e.operation(), OP_EVAL_STEP);
        assert_eq!(e.kind(), crate::error::ErrorKind::InvalidInput);
        assert_eq!(
            e.surface_failure(),
            Some(&SurfaceFailure::DerivativeOrderTooHigh { max: 3 })
        );
        let e = t
            .transform(
                &k,
                &Axis2Placement::IDENTITY,
                Some(Vec3::new(1.0, 2.0, 1.0)),
            )
            .unwrap_err();
        assert_eq!(e.upstream_status(), Some(SM_ERR));
        assert_eq!(e.operation(), OP_TRANSFORM);
        assert_eq!(e.surface_failure(), Some(&SurfaceFailure::ScaleNotUniform));
        assert_eq!(e.kind(), crate::error::ErrorKind::InvalidInput);
        let e = gen_circle(None, OP_NEW).unwrap_err();
        assert_eq!(e.upstream_status(), Some(SM_ERR_NULL_POINTER));
        assert_eq!(e.operation(), OP_NEW);
        assert_eq!(
            e.surface_failure(),
            Some(&SurfaceFailure::SurfaceWithoutGenerator)
        );
        assert_eq!(e.kind(), crate::error::ErrorKind::InvalidInput);
        assert_eq!(
            e.to_string(),
            format!("{OP_NEW}: the surface has no generator curve")
        );
        // an offset of a torus without a NURB form is the caller's
        let mut bare = canonical(&k, false, false);
        bare.base.base.nurb = None.into();
        let e = bare.create_offset_surface(&k, 0.1, 1e-6).unwrap_err();
        assert_eq!(e.upstream_status(), Some(SM_ERR_NULL_POINTER));
        assert_eq!(e.operation(), OP_OFFSET);
        assert_eq!(e.surface_failure(), Some(&SurfaceFailure::NoNurb));
        assert_eq!(e.kind(), crate::error::ErrorKind::InvalidInput);
    }

    #[test]
    fn offset_keeps_major_radius() {
        let k = Kernel::default();
        let t = canonical(&k, false, false);
        let off = t
            .create_offset_surface(&k, 0.25, 1e-6)
            .expect("offset")
            .expect("surface");
        assert!((off.minor_radius() - 1.25).abs() < 1e-15);
        let nurb = off
            .convert_uv_from_step_to_nurbs(&k, Point2::new(30.0, 60.0))
            .expect("uv");
        let p = off.base.base.evaluate_point(nurb).expect("eval");
        let q = off
            .evaluate_step_point(Point2::new(30.0, 60.0))
            .expect("step");
        assert!((p - q).length() < 1e-9);
        assert!(t
            .create_offset_surface(&k, -2.0, 1e-6)
            .expect("offset")
            .is_none());
    }

    #[test]
    fn offset_follows_the_nurb_normal_in_every_orientation() {
        let k = Kernel::default();
        for swap in [false, true] {
            for inside_out in [false, true] {
                let t = canonical(&k, swap, inside_out);
                let source = t.base.base();
                let domain = source.natural_uv_domain();
                for distance in [-0.25, 0.0, 0.25] {
                    let offset = t
                        .create_offset_surface(&k, distance, 1e-6)
                        .unwrap()
                        .unwrap();
                    assert_eq!(offset.major_radius(), t.major_radius());
                    for u in [0.1, 0.3, 0.5, 0.7, 0.9] {
                        for v in [0.1, 0.3, 0.5, 0.7, 0.9] {
                            let uv = domain.evaluate(u, v);
                            let derivatives = source
                                .evaluate_simple(uv, 1, 1, false, false, false)
                                .unwrap();
                            let normal = derivatives[1][0].cross(derivatives[0][1]);
                            let expected =
                                derivatives[0][0] + distance * (normal / normal.length());
                            let actual = offset.base.base().evaluate_point(uv).unwrap();
                            assert!(
                                (actual - expected).length() < 1e-9,
                                "swap={swap}, inside_out={inside_out}, distance={distance}, uv={uv:?}: {actual:?} vs {expected:?}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn offset_collapse_follows_the_nurb_normal_in_every_orientation() {
        let k = Kernel::default();
        // A binary fraction makes the radius exactly equal to the tolerance at the boundary.
        let tolerance = 1.0 / 1048576.0;
        for (swap, inside_out, outward) in [
            (false, false, 1.0),
            (false, true, -1.0),
            (true, false, -1.0),
            (true, true, 1.0),
        ] {
            let t = canonical(&k, swap, inside_out);
            for (radial_change, collapses) in [
                (-1.5, true),
                (-1.0, true),
                (-1.0 + tolerance * 0.5, true),
                (-1.0 + tolerance, false),
                (-1.0 + tolerance * 2.0, false),
                (0.0, false),
                (0.25, false),
            ] {
                let distance = outward * radial_change;
                assert_eq!(
                    t.offset_collapses(distance, tolerance),
                    collapses,
                    "swap={swap}, inside_out={inside_out}, distance={distance}"
                );
                assert_eq!(
                    t.create_offset_surface(&k, distance, tolerance)
                        .unwrap()
                        .is_none(),
                    collapses,
                    "swap={swap}, inside_out={inside_out}, distance={distance}"
                );
            }
        }
    }

    #[test]
    fn rebuild_recovers_the_torus() {
        let k = Kernel::default();
        let t = canonical(&k, false, false);
        let mut r = t.clone();
        r.rebuild_step_from_nurb_parameters(&k).expect("rebuild");
        assert!((r.major_radius() - 3.0).abs() < 1e-9);
        assert!((r.minor_radius() - 1.0).abs() < 1e-9);
        assert!(t.approx_eq(&r));
    }

    /// A genuine tube phase below the seam snapping threshold must survive
    /// reconstruction. The surface and retained iso circle share one parameter map.
    #[test]
    fn reconstructed_torus_uses_final_generator_interval() {
        let k = Kernel {
            fixes: crate::kernel::UpstreamFixes::all(),
            ..Default::default()
        };
        let frame = Axis2Placement::IDENTITY;
        let phase = 1e-9_f64.to_degrees();
        for swap in [false, true] {
            for inside_out in [false, true] {
                let mut original = Torus::create_canonical(
                    &k,
                    &frame,
                    62.0,
                    0.5,
                    TorusOptions {
                        swap_uv: swap,
                        inside_out,
                        circle_nurb: None,
                    },
                    Some(&Extent2d::from_bounds(0.0, phase, 60.0, 180.0 + phase)),
                )
                .unwrap();
                original.inside_out = inside_out;
                let form = plain(&original);
                let mut found = Torus::is_nurb_surface_torus(&k, &form, 1.0)
                    .unwrap()
                    .expect("torus");
                let check = |t: &Torus| {
                    let CurveKind::Ellipse(circle) = t.base.gen_curve.as_ref().unwrap().kind()
                    else {
                        panic!("circle generator")
                    };
                    assert!(
                        circle.step_interval().min() > 0.0,
                        "the tube phase survives"
                    );
                    assert_eq!(
                        t.base.anal_uv_domain.v_interval(),
                        circle.step_interval(),
                        "swap={swap}, inside_out={inside_out}"
                    );
                };
                check(&found);
                found.on_support(&k, frame, 62.0, 0.5, form).unwrap();
                check(&found);
                original.rebuild_step_from_nurb_parameters(&k).unwrap();
                check(&original);
            }
        }
    }

    /// A support's own numbers on its form are the same torus to the last bit whether the
    /// form's conventions are read about the support's axis (`of_support`) or taken from the
    /// torus the recogniser finds in the form, wherever it finds one: quarter, half and whole
    /// sweeps, the tube on the outside, the inside, across the top and whole, the sweep along
    /// u and along v, the tube either way round, at the origin and on a frame off it and
    /// askew; and a spindle torus (its tube's radius above its major radius), with the arc
    /// that shows on its tube centre's side and with it past the axis. The same holds for a
    /// support that is not the form's own (its frame turned a tenth of a radian about the
    /// axis, a radius a tenth off), which the caller then refuses.
    #[test]
    fn a_support_on_its_form_reads_the_conventions_the_recogniser_finds() {
        let k = Kernel::default();
        let askew = {
            let z = Vec3::new(1.0, 2.0, 3.0).unitize().unwrap();
            let x = Vec3::new(3.0, -1.0, 0.0);
            let x = (x - z * x.dot(z)).unitize().unwrap();
            Axis2Placement::new(Vec3::new(197.06, 33.35, -56.318), x, z.cross(x))
        };
        let mut compared = 0;
        for frame in [Axis2Placement::IDENTITY, askew] {
            for (of_major, of_minor, dom) in [
                (10.0, 3.0, Extent2d::from_bounds(0.0, 0.0, 90.0, 90.0)),
                (10.0, 3.0, Extent2d::from_bounds(0.0, -60.0, 30.0, 60.0)),
                (10.0, 3.0, Extent2d::from_bounds(0.0, 120.0, 180.0, 240.0)),
                (10.0, 3.0, Extent2d::from_bounds(0.0, 30.0, 270.0, 300.0)),
                (10.0, 3.0, Extent2d::from_bounds(0.0, 80.0, 60.0, 100.0)),
                (10.0, 3.0, Extent2d::from_bounds(0.0, 0.0, 360.0, 360.0)),
                (1.0, 2.0, Extent2d::from_bounds(0.0, -60.0, 90.0, 60.0)),
                (1.0, 2.0, Extent2d::from_bounds(0.0, 150.0, 90.0, 210.0)),
            ] {
                for (swap, inside) in [(false, false), (true, false), (false, true), (true, true)] {
                    let t = Torus::create_canonical(
                        &k,
                        &frame,
                        of_major,
                        of_minor,
                        TorusOptions {
                            swap_uv: swap,
                            inside_out: inside,
                            circle_nurb: None,
                        },
                        Some(&dom),
                    )
                    .unwrap();
                    let form = plain(&t);
                    let (x, y) = (frame.x_axis(), frame.y_axis());
                    let turned = Axis2Placement::new(
                        frame.origin(),
                        x * det::cos(0.1_f64) + y * det::sin(0.1_f64),
                        y * det::cos(0.1_f64) - x * det::sin(0.1_f64),
                    );
                    for (own, placement, major, minor) in [
                        (true, frame, of_major, of_minor),
                        (false, turned, of_major, of_minor),
                        (false, frame, of_major + 0.1, of_minor),
                        (false, frame, of_major, of_minor - 0.1),
                    ] {
                        let at = format!(
                            "R {of_major} r {of_minor} over {dom:?} swap {swap} inside out \
                             {inside}: R {major} r {minor} on {placement:?}"
                        );
                        let mut found = Torus::is_nurb_surface_torus(&k, &form, 1.0)
                            .unwrap()
                            .unwrap_or_else(|| panic!("{at}: no torus found"));
                        let by_recognition =
                            found.on_support(&k, placement, major, minor, form.copy());
                        let by_reading = Torus::of_support(&k, placement, major, minor, &form);
                        match (by_recognition, by_reading) {
                            (Ok(()), Ok(Some(read))) => {
                                assert_eq!(format!("{read:?}"), format!("{found:?}"), "{at}");
                                compared += usize::from(own);
                            }
                            (Err(a), Err(b)) if !own => {
                                assert_eq!(a.to_string(), b.to_string(), "{at}");
                            }
                            (a, b) => panic!("{at}: recognition {a:?}, reading {b:?}"),
                        }
                    }
                }
            }
        }
        // every support that is its form's own was carried both ways and compared
        assert_eq!(compared, 2 * 8 * 4);
    }

    /// A support reads its form's conventions as the form was made, where no torus can be
    /// fitted to the form too: the sweep along u or along v and the tube either way round,
    /// on tubes that show 2, 0.02 and 0.002 degrees; on a horn torus whose tube runs from the
    /// axis round to the axis again (both its end rows are points, so the end columns alone
    /// would not say which way the sweep runs); and on a spindle torus (R 1, r 2) whose tube
    /// shows an arc on its centre's side, an arc past the axis (150 to 210 degrees: every
    /// point of it lies on the far side from its tube's centre), a short one there, and one
    /// that crosses the axis; at the origin and on a frame off it and askew.
    ///
    /// Where the arc keeps to its tube centre's side the support then stands on its form
    /// (`AnalyticSupport::build`'s proof passes). A spindle torus's arcs past or across its
    /// axis are read for their conventions only: the proof refuses the 150 to 210 degree arc
    /// on the recogniser's route as well, which makes the same torus there
    /// (`a_support_on_its_form_reads_the_conventions_the_recogniser_finds`).
    #[test]
    fn a_support_reads_its_forms_conventions_off_the_net() {
        let k = Kernel::default();
        let askew = {
            let z = Vec3::new(1.0, 2.0, 3.0).unitize().unwrap();
            let x = Vec3::new(3.0, -1.0, 0.0);
            let x = (x - z * x.dot(z)).unitize().unwrap();
            Axis2Placement::new(Vec3::new(197.06, 33.35, -56.318), x, z.cross(x))
        };
        let on = Extent2d::from_bounds;
        for frame in [Axis2Placement::IDENTITY, askew] {
            // R, r, the part of the torus, and whether the arc keeps to its tube centre's side
            for (major, minor, dom, on_centre_side) in [
                (10.0, 3.0, on(0.0, 179.0, 90.0, 181.0), true),
                (10.0, 3.0, on(0.0, 89.99, 90.0, 90.01), true),
                (38.725, 13.725, on(0.0, 179.99, 90.0, 180.01), true),
                (38.725, 13.725, on(0.0, -0.001, 30.0, 0.001), true),
                (5.0, 5.0, on(0.0, 180.0, 90.0, 540.0), true),
                (5.0, 5.0, on(0.0, 180.0, 360.0, 540.0), true),
                (1.0, 2.0, on(0.0, -60.0, 90.0, 60.0), true),
                (1.0, 2.0, on(0.0, 150.0, 90.0, 210.0), false),
                (1.0, 2.0, on(0.0, 179.99, 90.0, 180.01), false),
                (1.0, 2.0, on(0.0, 100.0, 90.0, 140.0), false),
            ] {
                for (swap, inside) in [(false, false), (true, false), (false, true), (true, true)] {
                    let at = format!(
                        "R {major} r {minor} over {dom:?}, swap {swap}, inside out {inside}, on \
                         {frame:?}"
                    );
                    let t = Torus::create_canonical(
                        &k,
                        &frame,
                        major,
                        minor,
                        TorusOptions {
                            swap_uv: swap,
                            inside_out: inside,
                            circle_nurb: None,
                        },
                        Some(&dom),
                    )
                    .unwrap();
                    let form = plain(&t);
                    let read = Torus::of_support(&k, frame, major, minor, &form)
                        .unwrap_or_else(|e| panic!("{at}: {e}"))
                        .unwrap_or_else(|| panic!("{at}: no reading"));
                    assert_eq!((read.base.swap_uv, read.inside_out), (swap, inside), "{at}");
                    assert_eq!(
                        (read.major_radius, read.minor_radius),
                        (major, minor),
                        "{at}"
                    );
                    // and the support stands on its form: the kernel's proof passes
                    if on_centre_side {
                        let support = crate::surface::implicit::AnalyticSupport::Torus {
                            placement: frame,
                            major_radius: major,
                            minor_radius: minor,
                        };
                        support
                            .build(&k, form)
                            .unwrap_or_else(|e| panic!("{at}: {e}"));
                    }
                }
            }
        }
    }

    #[test]
    fn read_reaches_the_base_record() {
        let mut db = DatabaseReader::new();
        let r = Torus::read_from_db(&Kernel::default(), &mut db, 0);
        assert!(r.is_err());
    }

    /// A quarter turn of a torus whose generating interval runs below its equator
    /// (-90 to 90 degrees, the outer half of the tube), rebuilt from its NURB as
    /// `SmFace::SwapUV` does: the interval is the outer half again (270 to 450, the same
    /// arc); upstream's unsigned angles give 90 to 450, the inner half (WR-408).
    #[test]
    fn issue_1112_rebuilt_torus_keeps_an_interval_below_its_equator() {
        let k = Kernel::default();
        let frame = Axis2Placement::new(
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
        );
        let t = Torus::create_canonical(
            &k,
            &frame,
            14.0,
            7.0,
            TorusOptions::default(),
            Some(&Extent2d::from_bounds(0.0, -90.0, 90.0, 90.0)),
        )
        .unwrap();
        let mut r = t.clone();
        r.rebuild_step_from_nurb_parameters(&k).expect("rebuild");
        let v = r.base.anal_uv_domain.v_interval();
        assert!((v.length() - 180.0).abs() < 1e-9, "v {v:?}");
        let turn = (v.min() - 270.0).rem_euclid(360.0);
        assert!(turn < 1e-9 || turn > 360.0 - 1e-9, "v {v:?}");
        // the same points as the original's
        for (u, f) in [(10.0, 0.25), (45.0, 0.5), (80.0, 0.75)] {
            let p = t
                .evaluate_step_point(Point2::new(u, -90.0 + 180.0 * f))
                .unwrap();
            let q = r
                .evaluate_step_point(Point2::new(u, v.min() + v.length() * f))
                .unwrap();
            assert!((p - q).length() < 1e-9, "{p:?} {q:?}");
        }
    }

    /// A torus record read with its generator flagged non-planar takes the inherited
    /// general-solver branch of `STEPInversion`, converting through the torus's own
    /// parameter conversions: it finds the parameters the analytic branch finds.
    #[test]
    fn non_planar_flag_step_inversion_converts_through_the_torus() {
        use crate::surface::surface::Surface;
        let k = Kernel::default();
        for swap in [false, true] {
            for inside_out in [false, true] {
                let planar = canonical(&k, swap, inside_out);
                let mut non_planar = planar.clone();
                non_planar.base.planar_generator = false;
                let dom = planar.base.anal_uv_domain;
                let (u, v) = (dom.u_interval(), dom.v_interval());
                let sp = Surface::from(planar.clone());
                let sn = Surface::from(non_planar);
                for (fu, fv) in [(0.3, 0.4), (0.7, 0.15), (0.55, 0.8)] {
                    let step = Point2::new(
                        u.min() + fu * (u.max() - u.min()),
                        v.min() + fv * (v.max() - v.min()),
                    );
                    let p = planar.evaluate_step_point(step).unwrap();
                    let (a, la) = sp.step_inversion(&k, &dom, p, 1e-7, None).unwrap();
                    let (b, lb) = sn.step_inversion(&k, &dom, p, 1e-7, None).unwrap();
                    assert!((a - step).length() < 1e-6, "{a:?} {step:?}");
                    assert!(
                        (a - b).length() < 1e-6,
                        "{a:?} {b:?} swap={swap} io={inside_out}"
                    );
                    assert_eq!(la, lb);
                }
            }
        }
    }

    /// The control points and knots of two NURBs agree bit for bit.
    fn same_nurb(a: &BSplineSurface, b: &BSplineSurface) -> bool {
        match (a.gw_nurb(), b.gw_nurb()) {
            (Some(a), Some(b)) => {
                let rows = |s: &crate::nurbs::srf_basic::Surface| {
                    s.rows()
                        .flat_map(|r| r.iter().map(|p| [p.x, p.y, p.z, p.w]))
                        .collect::<Vec<_>>()
                };
                rows(a) == rows(b) && a.u_knots() == b.u_knots() && a.v_knots() == b.v_knots()
            }
            _ => false,
        }
    }

    fn plain(t: &Torus) -> BSplineSurface {
        BSplineSurface::from_gw_nurb(t.base().base().gw_nurb().expect("nurb"))
    }

    /// tangency-labs/solidcore#1433: the torus R 10, r 3 is found in its NURB form;
    /// it keeps exactly that NURB (WR-493; upstream keeps the one made from the fitted
    /// circles, ~1e-11 off).
    #[test]
    fn issue_1433_torus_found_in_its_nurb_keeps_it() {
        let k = Kernel::default();
        let t = Torus::create_canonical(
            &k,
            &Axis2Placement::default(),
            10.0,
            3.0,
            TorusOptions::default(),
            None,
        )
        .unwrap();
        let nurbs = plain(&t);

        let found = Torus::is_nurb_surface_torus(&k, &nurbs, 1.0)
            .unwrap()
            .expect("a torus");
        assert!(same_nurb(found.base().base(), &nurbs));
        assert!((found.major_radius() - 10.0).abs() < 1e-9);
        assert!((found.minor_radius() - 3.0).abs() < 1e-9);
        let z = found.base().position().z_axis();
        assert!(z.is_parallel_to(Vec3::new(0.0, 0.0, 1.0), 1e-9), "{z:?}");
        let o = found.base().position().origin();
        assert!(o.length() < 1e-9, "{o:?}");
    }

    /// #18195: a torus found in its NURB keeps that NURB, so its analytic radii must lie
    /// on it. The rebuild's horn snap (radii within a thousand times the recognition's
    /// tolerance merge) would make a ring torus a hundred thousand units out, 1e-3 short
    /// of a horn, a horn torus 1e-3 off the NURB: it keeps the NURB made from its fitted
    /// circles instead, as upstream, and its own radii, every point of that NURB on it.
    /// Nearer the origin the same torus keeps the tested NURB with its own radii, and a
    /// horn torus stays a horn torus.
    #[test]
    fn torus_found_in_its_nurb_keeps_radii_on_the_nurb() {
        let k = Kernel::default();
        let found = |cx: f64, maj: f64, min: f64| {
            let frame = Axis2Placement::new(
                Vec3::new(cx, 0.0, 0.0),
                Vec3::new(1.0, 0.0, 0.0),
                Vec3::new(0.0, 0.0, 1.0),
            );
            let t = Torus::create_canonical(&k, &frame, maj, min, TorusOptions::default(), None)
                .unwrap();
            let nurbs = plain(&t);
            Torus::is_nurb_surface_torus(&k, &nurbs, 1.0)
                .unwrap()
                .map(|f| {
                    (
                        f.major_radius(),
                        f.minor_radius(),
                        on_own_nurb(&f),
                        same_nurb(f.base().base(), &nurbs),
                    )
                })
        };
        // the snap's tolerance: 2e-2 at 1e5, 2e-3 at 1e4
        for (cx, min, kept) in [
            (1.0e5, 9.999, false),
            (1.0e5, 9.99, false),
            (1.0e4, 9.999, false),
            (1.0e4, 9.99, true),
            (0.0, 9.999, true),
        ] {
            let (maj, got, off, tested) = found(cx, 10.0, min).expect("a torus");
            assert!(
                (maj - 10.0).abs() < 1e-9 && (got - min).abs() < 1e-9,
                "cx {cx} minor {min}: {maj} {got}"
            );
            assert!(
                off < 1e-9 * (1.0 + cx),
                "cx {cx} minor {min}: {off} off its NURB"
            );
            assert_eq!(tested, kept, "cx {cx} minor {min}: keeps the tested NURB");
        }
        for cx in [0.0, 1.0e5] {
            let (maj, min, _, _) = found(cx, 10.0, 10.0).expect("a horn torus");
            assert_eq!(maj, min, "cx {cx}");
            assert!((maj - 10.0).abs() < 1e-9, "cx {cx}: {maj}");
        }
    }

    /// The largest distance from the torus of its own NURB's points on a 9 × 9 grid of
    /// its domain.
    fn on_own_nurb(t: &Torus) -> f64 {
        let s = t.base().base();
        let (o, z) = (t.base().position().origin(), t.base().position().z_axis());
        let d = s.natural_uv_domain();
        let mut worst = 0.0_f64;
        for i in 0..9 {
            for j in 0..9 {
                let p = s
                    .evaluate_point(d.evaluate(f64::from(i) / 8.0, f64::from(j) / 8.0))
                    .unwrap();
                let v = p - o;
                let h = v.dot(z);
                let rho = (v - z * h).length();
                let off = (det::powi(rho - t.major_radius(), 2) + h * h).sqrt() - t.minor_radius();
                worst = worst.max(off.abs());
            }
        }
        worst
    }

    /// A fillet torus a STEP file writes with its major radius a hair above its minor
    /// (0.25 mm, 9e-10 mm more: a tube a rounding short of its axis), a millimetre or so
    /// from the origin, is found with its own radii: the rebuild's horn snap would move it
    /// 9e-10 off the tested NURB, above the 4e-10 the circles were found within, so it
    /// keeps the NURB made from them. Before, it was not a torus, and a face on it with its
    /// NURBS form was refused ("a NURBS form that is not its analytic surface").
    #[test]
    fn a_torus_a_rounding_short_of_a_horn_is_found_with_its_radii() {
        let k = Kernel::default();
        let (maj, min) = (0.25 + 9e-10, 0.25);
        let (cx, cy, cz) = (-1.175, -1.625, 0.422);
        let frame = Axis2Placement::new(
            Vec3::new(cx, cy, cz),
            Vec3::new(0.0, 1.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
        );
        // A quarter of the sweep over the tube's outer and lower quarters, clear of its inner
        // equator (a circle of radius 9e-10, too small to be found as one).
        for dom in [
            Extent2d::from_bounds(0.0, 0.0, 90.0, 90.0),
            Extent2d::from_bounds(90.0, -90.0, 180.0, 0.0),
        ] {
            let t =
                Torus::create_canonical(&k, &frame, maj, min, TorusOptions::default(), Some(&dom))
                    .unwrap();
            let found = Torus::is_nurb_surface_torus(&k, &plain(&t), 1.0)
                .unwrap()
                .expect("a torus");
            let (r, s, off) = (
                found.major_radius(),
                found.minor_radius(),
                on_own_nurb(&found),
            );
            assert!(
                (r - maj).abs() < 1e-12 && (s - min).abs() < 1e-12,
                "{dom:?}: {r} {s}"
            );
            assert!(off < 1e-12, "{dom:?}: {off} off its NURB");
        }
    }

    /// Partial tori (swapped, inside out, below the equator, scaled, tiny) are found
    /// and keep their NURB; a perturbed NURB is not a torus.
    #[test]
    fn torus_recognition_partial_scaled_and_non_matching() {
        let k = Kernel::default();
        let frame = Axis2Placement::new(
            Vec3::new(1.0, 2.0, 0.5),
            Vec3::new(0.0, 1.0, 0.0),
            Vec3::new(0.0, 0.0, 1.0),
        );
        for (scale, dom) in [
            (1.0, Extent2d::from_bounds(10.0, 0.0, 100.0, 90.0)),
            (1.0, Extent2d::from_bounds(0.0, -90.0, 360.0, 90.0)),
            (1e3, Extent2d::from_bounds(0.0, 30.0, 270.0, 300.0)),
            (1e-3, Extent2d::from_bounds(45.0, 0.0, 135.0, 360.0)),
        ] {
            for (swap, inside) in [(false, false), (true, false), (false, true), (true, true)] {
                let t = Torus::create_canonical(
                    &k,
                    &frame,
                    10.0 * scale,
                    3.0 * scale,
                    TorusOptions {
                        swap_uv: swap,
                        inside_out: inside,
                        circle_nurb: None,
                    },
                    Some(&dom),
                )
                .unwrap();
                let nurbs = plain(&t);
                let found = Torus::is_nurb_surface_torus(&k, &nurbs, 1.0)
                    .unwrap()
                    .expect("a torus");
                assert!(same_nurb(found.base().base(), &nurbs));
                assert!((found.major_radius() - 10.0 * scale).abs() < 1e-9 * scale);
                assert!((found.minor_radius() - 3.0 * scale).abs() < 1e-9 * scale);
                // the found torus is the tested surface
                let d = nurbs.natural_uv_domain();
                for (a, b) in [(0.25, 0.5), (0.5, 0.75), (0.9, 0.1)] {
                    let uv = d.evaluate(a, b);
                    let p = nurbs.evaluate_point(uv).unwrap();
                    let step = found.convert_uv_from_nurbs_to_step(&k, uv).unwrap();
                    let q = found.evaluate_step_point(step).unwrap();
                    assert!((p - q).length() < 1e-9 * scale, "{p:?} {q:?}");
                }
            }
        }

        // (a sphere's NURB passes upstream's torus test too, its meridians' planes
        // through the axis: the C++ comparison covers it in the surface.torus difftest)

        let t = canonical(&k, false, false);
        let mut bent = plain(&t);
        let p = bent.get_or_create_gw_nurb().unwrap().cpt_mut(2, 3).unwrap();
        p.z += 0.05;
        assert!(Torus::is_nurb_surface_torus(&k, &bent, 1.0)
            .unwrap()
            .is_none());
    }

    /// A half torus of minor radius 0.1 at coordinates of about 200: the minor circles at its
    /// two ends lie in one plane to rounding, which `test_for_iso_circles` takes for parallel (not
    /// a line off the axis, WR-743), so it is found.
    #[test]
    fn small_far_half_torus_is_found_with_near_parallel_iso_planes() {
        let k = Kernel::default();
        let frame = Axis2Placement::new(
            Vec3::new(197.06, 33.35, 56.318),
            Vec3::new(0.0, 1.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
        );
        let dom = Extent2d::from_bounds(0.0, 0.0, 180.0, 90.0);
        let t = Torus::create_canonical(&k, &frame, 5.8, 0.1, TorusOptions::default(), Some(&dom))
            .unwrap();
        let nurbs = plain(&t);
        assert!(Torus::is_nurb_surface_torus(&k, &nurbs, 1.0)
            .unwrap()
            .is_some());
    }

    /// A torus with a very short sweep (1e-4 rad) has end circles whose normals differ by less than
    /// the angle tolerance but whose planes cross at the axis: they are not one plane, so they are
    /// left to the intersection and the torus is found.
    #[test]
    fn short_sweep_torus_is_found_with_near_parallel_iso_planes() {
        let k = Kernel::default();
        let frame = Axis2Placement::new(
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(0.0, 0.0, 1.0),
            Vec3::new(1.0, 0.0, 0.0),
        );
        let dom = Extent2d::from_bounds(0.0, 0.0, 1e-4_f64.to_degrees(), 90.0);
        let t = Torus::create_canonical(&k, &frame, 5.8, 0.1, TorusOptions::default(), Some(&dom))
            .unwrap();
        let nurbs = plain(&t);
        assert!(Torus::is_nurb_surface_torus(&k, &nurbs, 1000.0)
            .unwrap()
            .is_some());
    }

    /// tangency-labs/solidcore#1470 and #1471 (WR-501, WR-408): a torus R 13.1934, r 1.25,
    /// 80 mm out, whose NURB runs once round its tube from the bottom (-90 to 270
    /// degrees). Its first sweep circle sits at the bottom, off the equator, so upstream
    /// measures R as sqrt(R^2 + r^2) (13.2525); here R is measured from the torus origin.
    /// The two tube ends differ by rounding only, which the signed generator interval
    /// must take for a full turn, not a sliver.
    #[test]
    fn issue_1470_1471_tube_turn_from_bottom_is_found_with_its_radii() {
        let (big, small) = (13.1934, 1.25);
        let frame = Axis2Placement::new(
            Vec3::new(80.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
        );
        let dom = Extent2d::from_bounds(10.0, -90.0, 100.0, 270.0);
        for swap in [false, true] {
            let t = Torus::create_canonical(
                &Kernel::default(),
                &frame,
                big,
                small,
                TorusOptions {
                    swap_uv: swap,
                    inside_out: false,
                    circle_nurb: None,
                },
                Some(&dom),
            )
            .unwrap();
            let nurbs = plain(&t);

            let k = Kernel::default();
            let found = Torus::is_nurb_surface_torus(&k, &nurbs, 1.0)
                .unwrap()
                .expect("a torus");
            assert!(
                (found.major_radius() - big).abs() < 1e-9 * big,
                "swap {swap}: major {}",
                found.major_radius()
            );
            assert!(
                (found.minor_radius() - small).abs() < 1e-9 * small,
                "swap {swap}: minor {}",
                found.minor_radius()
            );
            let v = found.base.anal_uv_domain.v_interval();
            assert!(
                (v.min() + 90.0).abs() < 1e-9 && (v.length() - 360.0).abs() < 1e-9,
                "swap {swap}: tube interval {v:?}"
            );
        }
    }

    /// The Dutchman stress corpus S0049 and S0332: a circle r 0.05 swept a quarter turn round
    /// an arc r 0.3 at z = 1000 is a torus whose NURB runs once round its tube. Its two tube
    /// ends are one point but carry the rounding of coordinates near 1000, about 1.6e-9
    /// degrees of a 0.05 tube; taken as not quite a turn, the tube interval ended short of its
    /// generator's and the check refused the torus. The tube is a whole turn, exactly.
    #[test]
    fn a_thin_tube_far_from_the_origin_is_one_whole_turn() {
        let frame = Axis2Placement::new(
            Vec3::new(0.0, 0.3, 1000.0),
            Vec3::new(0.0, -1.0, 0.0),
            Vec3::new(0.0, 0.0, 1.0),
        );
        let dom = Extent2d::from_bounds(0.0, -90.0, 90.0, 270.0);
        for swap in [false, true] {
            let k = Kernel::default();
            let t = Torus::create_canonical(
                &k,
                &frame,
                0.3,
                0.05,
                TorusOptions {
                    swap_uv: swap,
                    inside_out: false,
                    circle_nurb: None,
                },
                Some(&dom),
            )
            .unwrap();
            let found = Torus::is_nurb_surface_torus(&k, &plain(&t), 1.0)
                .unwrap()
                .expect("a torus");
            let v = found.base.anal_uv_domain.v_interval();
            assert!(
                (v.length() - 360.0).abs() <= 1e-12 * 360.0,
                "swap {swap}: tube interval {v:?}"
            );
        }
    }

    /// tangency-labs/solidcore#1514 (WR-504; tangency-labs/smlib#40): a horn torus (R 5,
    /// r 5) whose tube starts at 180 degrees touches the axis at the torus origin, so each
    /// minor iso circle starts there. `CreateIsoParametricCurve` finds no direction from
    /// the start point and falls back to the midpoint; the circle gets that direction and
    /// its analytic domain, and it starts at the origin.
    #[test]
    fn issue_1514_horn_torus_minor_iso_circle_takes_direction_from_midpoint() {
        let frame = Axis2Placement::IDENTITY;
        let dom = Extent2d::from_bounds(0.0, 180.0, 360.0, 540.0);
        let t = Torus::create_canonical(
            &Kernel::default(),
            &frame,
            5.0,
            5.0,
            TorusOptions {
                swap_uv: false,
                inside_out: false,
                circle_nurb: None,
            },
            Some(&dom),
        )
        .expect("horn torus");
        let domain = t.base.base.natural_uv_domain();
        let fixed = domain.u_interval().evaluate(0.25);

        let k = Kernel::default();
        let iso = t
            .create_iso_parametric_curve(&k, SurfParamType::U, fixed, None, false)
            .expect("minor iso circle");
        let CurveKind::Ellipse(circle) = iso.curve.kind() else {
            panic!("expected a circle");
        };
        let x = circle.position().x_axis();
        assert!((x.length() - 1.0).abs() < 1e-9, "x axis not unit: {x:?}");
        assert!(
            (circle.x_radius() - 5.0).abs() < 1e-9,
            "radius {}",
            circle.x_radius()
        );
        assert!(circle.is_analytic(), "no analytic domain");
        let ivl = circle.step_interval();
        assert!(
            (ivl.length() - 360.0).abs() < 1e-9,
            "analytic domain {ivl:?}"
        );
        let start = circle.evaluate_step_point(ivl.min()).expect("start point");
        assert!(
            (start - frame.origin()).length() < 1e-9,
            "start {start:?} is not the torus origin"
        );
    }

    /// A spindle torus (R 1, r 2) with its tube on `v0..v1`, its minor iso circle at u 0
    /// checked against closed form: centre `+X R`, the analytic circle through the torus
    /// points at `v0`, the mid angle and `v1`, and the circle's NURB at its mid parameter
    /// on the torus point at the mid angle.
    fn assert_spindle_minor_iso_circle(v0: f64, v1: f64) {
        let frame = Axis2Placement::IDENTITY;
        let dom = Extent2d::from_bounds(0.0, v0, 90.0, v1);
        let (big, small) = (1.0_f64, 2.0_f64);
        let t = Torus::create_canonical(
            &Kernel::default(),
            &frame,
            big,
            small,
            TorusOptions {
                swap_uv: false,
                inside_out: false,
                circle_nurb: None,
            },
            Some(&dom),
        )
        .expect("spindle torus");
        let domain = t.base.base.natural_uv_domain();
        let k = Kernel::default();
        let fixed = domain.u_interval().min();
        // the domain starts at u 0 (STEP conversion is ambiguous on the folded part, where
        // u 0 and u 180 meet)
        let radial = Vec3::new(1.0, 0.0, 0.0);
        let torus_point = |v_deg: f64| {
            let v = v_deg.to_radians();
            (big + small * det::cos(v)) * radial + small * det::sin(v) * Vec3::new(0.0, 0.0, 1.0)
        };
        let iso = t
            .create_iso_parametric_curve(&k, SurfParamType::U, fixed, None, false)
            .expect("minor iso circle");
        let CurveKind::Ellipse(circle) = iso.curve.kind() else {
            panic!("v {v0}..{v1}: expected a circle");
        };
        assert!(
            (circle.position().origin() - big * radial).length() < 1e-12,
            "v {v0}..{v1}: centre {:?}, want {:?}",
            circle.position().origin(),
            big * radial
        );
        let ivl = circle.step_interval();
        let v_mid = 0.5 * (v0 + v1);
        for v_deg in [v0, v_mid, v1] {
            let want = torus_point(v_deg);
            let got = circle
                .evaluate_step_point(ivl.min() + (v_deg - v0))
                .expect("analytic point");
            assert!(
                (got - want).length() < 1e-12,
                "v {v0}..{v1} at {v_deg}: {got:?}, want {want:?}"
            );
        }
        let mid = iso
            .curve
            .evaluate_point(&k, iso.curve.natural_interval().evaluate(0.5))
            .expect("nurb mid");
        let want = torus_point(v_mid);
        assert!(
            (mid - want).length() < 1e-12,
            "v {v0}..{v1}: nurb mid {mid:?}, want {want:?}"
        );
    }

    /// From the #17008 review: a spindle torus (R 1, r 2) whose tube runs 120..240 degrees
    /// starts on the axis (`R + r cos 120 = 0`), and its whole tube lies on the far
    /// side of the axis: the mid point (v 180) is at `-X` while the minor circle's centre is
    /// at `+X R`. The midpoint fallback must still put the centre at `+X R`.
    #[test]
    fn spindle_minor_iso_circle_from_axis_start_keeps_the_tube_centre() {
        assert_spindle_minor_iso_circle(120.0, 240.0);
    }

    /// A spindle tube that starts on the folded part (`R + r cos v0 < 0`, start point at
    /// `-X` side, off the axis), not on the axis: the start vector gives the direction.
    #[test]
    fn spindle_minor_iso_circle_from_folded_start_keeps_the_tube_centre() {
        assert_spindle_minor_iso_circle(150.0, 210.0);
        assert_spindle_minor_iso_circle(140.0, 200.0);
    }

    /// A straight tube of radius 2 and length 40, degree 2 and rational both ways, with 40
    /// spans along its length and a full circle (four spans) around: every iso curve at a
    /// fixed length parameter is a circle, every one at a fixed angle a straight line.
    fn long_tube() -> BSplineSurface {
        use crate::nurbs::math::CPoint;
        use crate::nurbs::srf_basic::Surface as NurbSurface;
        let w = std::f64::consts::FRAC_1_SQRT_2;
        let r = 2.0;
        let ring = [
            (r, 0.0, 1.0),
            (r, r, w),
            (0.0, r, 1.0),
            (-r, r, w),
            (-r, 0.0, 1.0),
            (-r, -r, w),
            (0.0, -r, 1.0),
            (r, -r, w),
            (r, 0.0, 1.0),
        ];
        let spans = 40usize;
        let net = (0..spans + 2)
            .map(|i| {
                let x = 40.0 * (i as f64) / ((spans + 1) as f64);
                ring.iter()
                    .map(|&(y, z, wt)| CPoint::new(x * wt, y * wt, z * wt, wt))
                    .collect()
            })
            .collect();
        let mut u = vec![0.0, 0.0];
        u.extend((0..=spans).map(|i| i as f64));
        u.extend([spans as f64, spans as f64]);
        let v = vec![
            0.0, 0.0, 0.0, 0.25, 0.25, 0.5, 0.5, 0.75, 0.75, 1.0, 1.0, 1.0,
        ];
        BSplineSurface::from_gw_nurb(&NurbSurface::new(net, 2, 2, u, v).expect("a tube"))
    }

    /// #25640: a tube along a path is no sphere and no torus, and the fits refuse it after
    /// one iso curve the other way, not after a circle at each of the path's knots. The
    /// tube has 40 spans along its length (u) and 4 around (v); the u test makes a circle
    /// at every u knot and two between (121 here, about 190 on the 40-turn coil of the
    /// issue) before the v test refuses at its first, straight, iso curve. The fits now
    /// test the direction with fewer knots first: one line, and the answer is the same.
    #[test]
    fn a_long_tube_is_refused_as_sphere_and_torus_after_few_iso_curves() {
        use crate::surface::surf_of_revolution::p1::ISO_CURVES_TESTED;
        let k = Kernel::default();
        let tube = long_tube();
        let (u_knots, _) = tube.knots(SurfParamType::U, None).unwrap();
        assert_eq!(u_knots.len(), 41, "the fixture's spans along the tube");
        let made = |f: &dyn Fn() -> bool| {
            ISO_CURVES_TESTED.with(|n| n.set(0));
            let refused = f();
            (refused, ISO_CURVES_TESTED.with(std::cell::Cell::get))
        };
        let (torus_refused, torus_curves) = made(&|| {
            Torus::is_nurb_surface_torus(&k, &tube, 1.0)
                .unwrap()
                .is_none()
        });
        let (sphere_refused, sphere_curves) = made(&|| {
            crate::surface::sphere::Sphere::is_nurb_surface_sphere(&k, &tube, 1.0)
                .unwrap()
                .is_none()
        });
        assert!(
            torus_refused && sphere_refused,
            "a straight tube is no torus and no sphere"
        );
        // the v direction first: its first iso curve is a line; testing u first made 121
        for (what, n) in [("torus", torus_curves), ("sphere", sphere_curves)] {
            assert!(
                n <= 3,
                "{what}: {n} iso curves made to refuse a straight tube"
            );
        }
    }

    /// The order of the two directions changes nothing in what is found: a torus with
    /// sixteen more knots in u than in v (so v is now tested first) is found with the same
    /// radii, axis and centre as the same torus without them, its u and v results not
    /// swapped.
    #[test]
    fn a_torus_with_more_u_knots_is_found_as_without_them() {
        let k = Kernel::default();
        let frame = Axis2Placement::new(
            Vec3::new(1.0, 2.0, 3.0),
            Vec3::new(0.0, 0.0, 1.0),
            Vec3::new(1.0, 0.0, 0.0),
        );
        let t =
            Torus::create_canonical(&k, &frame, 10.0, 3.0, TorusOptions::default(), None).unwrap();
        let nurbs = plain(&t);
        let mut refined = nurbs.clone();
        let d = refined.natural_uv_domain();
        let (u0, u1) = (d.min().x, d.max().x);
        let extra: Vec<f64> = (1..17)
            .map(|j| u0 + (u1 - u0) * f64::from(j) / 17.0)
            .collect();
        refined.insert_knots(SurfParamType::U, &extra).unwrap();
        let (ku, _) = refined.knots(SurfParamType::U, None).unwrap();
        let (kv, _) = refined.knots(SurfParamType::V, None).unwrap();
        assert!(
            kv.len() < ku.len(),
            "the fixture must have v tested first: {kv:?} {ku:?}"
        );
        let found = |s: &BSplineSurface| {
            let f = Torus::is_nurb_surface_torus(&k, s, 1.0)
                .unwrap()
                .expect("a torus");
            let p = f.base().position();
            (f.major_radius(), f.minor_radius(), p.z_axis(), p.origin())
        };
        let (maj, min, z, o) = found(&refined);
        let (maj0, min0, z0, o0) = found(&nurbs);
        assert!(
            (maj - 10.0).abs() < 1e-9 && (min - 3.0).abs() < 1e-9,
            "{maj} {min}"
        );
        assert!((maj - maj0).abs() < 1e-9 && (min - min0).abs() < 1e-9);
        assert!(
            z.is_parallel_to(z0, 1e-9) && (o - o0).length() < 1e-9,
            "{z:?} {o:?}"
        );
    }

    /// SCX catalogue 85: the nearest point of a spindle torus (tube radius `r` above major
    /// radius `R`). In the plane through the axis and a point at distance `rho` from the
    /// axis and height `h`, the torus is two circles of radius `r` centred at `+R` and `-R`,
    /// so the distance is `min(|d1 - r|, |d2 - r|)`, `d1 = |(rho - R, h)|`,
    /// `d2 = |(rho + R, h)|`. The `-R` circle is the tube's part past the axis swung to the
    /// far side; the drop must reach it. The returned point is on the torus at that distance.
    #[test]
    fn spindle_torus_nearest_point_reaches_the_tube_past_the_axis() {
        use crate::geom::global_solver::{SolutionRequested, SolverOperation};
        use crate::surface::surface::p4::NoObject;
        use crate::surface::surface::Surface;
        let k = Kernel::default();
        for (big, small, q) in [
            (1.3558, 2.4325, [0.3, 0.0, 0.0]),
            (1.3558, 2.4325, [0.2, 0.3, 0.5]),
            (1.3558, 2.4325, [-0.7, -0.4, 0.1]),
            (1.1456, 2.0119, [0.1, 0.05, 0.9]),
            (1.0, 0.5, [2.0, 0.3, 0.2]),
            (1.0, 0.5, [0.2, -0.1, 0.05]),
        ] {
            let t = Torus::create_canonical(
                &k,
                &Axis2Placement::IDENTITY,
                big,
                small,
                TorusOptions::default(),
                None,
            )
            .expect("torus");
            let surface = Surface::from(t);
            let dom = surface.natural_uv_domain_with_nurb(&k).expect("domain");
            let q = Vec3::new(q[0], q[1], q[2]);
            let sols = surface
                .global_point_solve::<NoObject>(
                    &k,
                    None,
                    &dom,
                    SolverOperation::Minimize,
                    q,
                    1e-10,
                    None,
                    SolutionRequested::Single,
                )
                .expect("solve");
            let got = sols
                .as_slice()
                .iter()
                .map(|sol| {
                    let uv = Point2::new(sol.start.param(0).unwrap(), sol.start.param(1).unwrap());
                    surface.evaluate_point(&k, uv).unwrap()
                })
                .min_by(|a, b| a.distance(q).total_cmp(&b.distance(q)))
                .expect("an answer");
            let rho = det::hypot(q.x, q.y);
            let d1 = det::hypot(rho - big, q.z);
            let d2 = det::hypot(rho + big, q.z);
            let want = (d1 - small).abs().min((d2 - small).abs());
            assert!(
                (got.distance(q) - want).abs() < 1e-8,
                "R {big} r {small} q {q:?}: {} against {want}",
                got.distance(q)
            );
            // on the torus: |(|xy| - R, z)| = r for the near circle or |(|xy| + R, z)| = r
            // for the far one, with the point on the far side of the axis from q
            let g_rho = det::hypot(got.x, got.y);
            let on_near = (det::hypot(g_rho - big, got.z) - small).abs();
            let on_far = (det::hypot(g_rho + big, got.z) - small).abs();
            assert!(
                on_near.min(on_far) < 1e-8,
                "R {big} r {small}: {got:?} off the torus"
            );
        }
    }
}
