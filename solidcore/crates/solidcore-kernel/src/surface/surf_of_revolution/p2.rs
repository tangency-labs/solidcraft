//! `SmSurfOfRevolution`, part 2: the STEP domain adjustment and NURB trim, the STEP
//! inversion, the offset surface, the dispatch of the surface/surface intersection
//! and the recogniser that makes a surface of revolution of a B-spline surface.
//!
//! Upstream: `source/SMLib/src/SmSurfOfRevolution.cpp`,
//! `source/SMLib/inc/SmSurfOfRevolution.h`.
//!
//! | Rust                                                        | Upstream                                  |
//! |-------------------------------------------------------------|-------------------------------------------|
//! | [`SurfOfRevolution::adjust_step_uv_domain`]                 | `AdjustSTEPUVDomain`                      |
//! | [`SurfOfRevolution::step_inversion`]                        | `STEPInversion`                           |
//! | [`SurfOfRevolution::step_inversion_unbounded`]              | none (#2578: `STEPInversion` without the domain) |
//! | [`SurfOfRevolution::create_canonical`]                      | `CreateCanonical` (co-ported in `p1`)     |
//! | [`SurfOfRevolution::make_nurb`]                             | `MakeNurb` (co-ported in `p1`)            |
//! | [`SurfOfRevolution::create_offset_surface`]                 | `CreateOffsetSurface`                     |
//! | [`SurfOfRevolution::global_surface_intersect`]              | `GlobalSurfaceIntersect`                  |
//! | [`SurfOfRevolution::is_nurb_surface_surf_of_revolution`]    | `IsNurbSurfaceSurfOfRevolution`           |
//! | [`SurfOfRevolution::trim_with_domain`]                      | `TrimWithDomain`                          |
//! | [`SurfOfRevolution::trim_keeps_parameterization`]           | `TrimKeepsParameterization` (fork, WR-700) |
//!
//! Deviations:
//! - **`TrimKeepsParameterization`** (WR-700) is the fork's
//!   (tangency-labs/smlib@6f811b8), for the shrink's kept trims (`SmFace::ShrinkGeometry`).
//! - **Rejected generator intervals (#428, WR-211).** The surface analytic domain is
//!   stored only after its generator accepts the STEP interval; upstream stores it
//!   first.
//! - **Arguments.** Out-params become return values; `SmContext` arguments, the
//!   `Notify` calls and `TrimWithDomain`'s in/out domain (upstream never writes it) are
//!   dropped. `STEPInversion` and `GlobalSurfaceIntersect` take the kernel for the
//!   conversions and intersections they run.
//! - **`STEPInversion`** returns the parameter and location only on success: upstream
//!   writes them before returning `SM_ERR` for a point outside the sweep interval or
//!   not on the generator, and the port returns that error alone. A planar
//!   generator's point is also turned onto the start plane's -X half plane when it
//!   does not lie on the generator on the +X one, so a profile that crosses the axis
//!   inverts on both sides (WR-738); upstream turns it onto the +X half plane only.
//! - **Generator.** As in `p1` the generator is a [`Curve`] derived from
//!   `SmBSplineCurve`; `CreateOffsetSurface`'s composite-curve branch for any other
//!   generator is unreachable. Upstream's `STEPInversion` switches the generator's
//!   out-of-bounds flag on; the surface's flag always sets the generator's too
//!   ([`SurfOfRevolution::set_out_of_bounds_enabled`]), so the generator is solved on a
//!   copy with the flag on.
//! - **`CreateOffsetSurface`** without a non-degenerate sweep circle (upstream asserts)
//!   passes no sweep curve to `MakeNurbWithSweepParams`.
//! - **`GlobalSurfaceIntersect`** reaches `SmSphere` and `SmCone` through
//!   [`SurfOfRevolution::intersect_with_surf_of_revolution`] once those surface kinds
//!   exist; until then a sphere or cone `other` cannot be given.
//! - **Statuses.** Calls whose status upstream ignores keep upstream's values, except
//!   that [`SolidError::Unported`] always propagates.

use crate::curve::curve::p8::CurveIntersectOptions;
use crate::curve::curve::{Curve, CurveKind};
use crate::curve::fit_projection::{bezier_scalar_range, homogeneous_controls};
use crate::curve::line::Line;
use crate::curve::spline_projection::bezier_spans;
use crate::error::{
    ignore_status, ignored, native_failure, Failure, Result, SolidError, SM_ERR_OUTSIDE_OF_DOMAIN,
};
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::geom::geom_utility::p1::{line_point_distance, StartPlanePoint};
use crate::geom::global_solver::{SolutionRequested, SolverOperation};
use crate::geom::solution_array::{ObjectKind, Solution, SolutionObject, SolutionType};
use crate::geom::vector2d::Point2;
use crate::geom::vector3d::Point3;
use crate::kernel::Kernel;
use crate::math::{Vec2, BIG_DOUBLE, EFF_ZERO, EFF_ZERO_PARAM, EFF_ZERO_SQRT};
use crate::nurbs::b_spline_curve::BoundingBoxRequest;
use crate::nurbs::b_spline_curve_n_lib::TrimMode;
use crate::nurbs::b_spline_surface::p1::LocationType;
use crate::nurbs::b_spline_surface::{BSplineSurface, IsoCurveOptions, SurfParamType};
use crate::surface::plane::p2::PlaneOwner;
use crate::surface::surface::p1::SurfaceIntersectContext;
use crate::surface::surface::p2::{
    base_global_surface_intersect_into, Surface, SurfaceIntersection, SurfaceKind,
    B_SPLINE_SURFACE_TYPE,
};

use super::p1::{
    gen_adjust_step_interval, gen_base, gen_base_mut, gen_ensure_nurb, gen_max_analytic_domain,
    gen_step_interval, not_b_spline, SurfOfRevolution, SweepIsoFn,
};
use super::p3::{intersect_revolved_into, revolved_contact_tol};

const OP_ADJUST: &str = "surface::surf_of_revolution::p2::SurfOfRevolution::adjust_step_uv_domain";
const OP_STEP_INV: &str = "surface::surf_of_revolution::p2::SurfOfRevolution::step_inversion";
const OP_TRIM: &str = "surface::surf_of_revolution::p2::SurfOfRevolution::trim_with_domain";

/// `ANALYTIC_TOL_SCALE` (`SmConfig.h`).
const ANALYTIC_TOL_SCALE: f64 = 100.0;

use crate::error::surface::SurfaceFailure;

/// The error of [`SurfOfRevolution::step_inversion_with_outputs`] for a point whose
/// rotation into the generator's plane does not drop onto the generator (upstream
/// `SM_ERR` after setting `SM_LT_EXTERIOR`): an answer, not a failure, in the
/// SolidCraft fork (tangency-labs/smlib dfc7cb6, `SM_ERR_NOT_WITHIN_TOLERANCE`). Its
/// cause, [`SurfaceFailure::PointNotOnGenerator`], from this inversion.
pub(crate) fn is_off_generator(e: &SolidError) -> bool {
    matches!(
        e.surface_failure(),
        Some(SurfaceFailure::PointNotOnGenerator)
    ) && e.operation() == OP_STEP_INV
}

/// The off-surface failure of `operation` (status `SM_ERR_NOT_WITHIN_TOLERANCE`): an
/// analytic inversion's answer that the point is off the surface (tangency-labs/smlib dfc7cb6).
pub(crate) fn not_within_tolerance(operation: &'static str) -> SolidError {
    SolidError::surface(operation, SurfaceFailure::PointOffSurface)
}

/// The solution object of solves whose solutions name no object.
#[derive(Debug, Clone, Copy, PartialEq)]
struct NoHandle;

impl SolutionObject for NoHandle {
    fn kind(&self) -> ObjectKind {
        ObjectKind::Curve
    }
}

/// The outputs of [`SurfOfRevolution::step_inversion_with_outputs`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct StepInversionOutputs {
    /// STEP parameters: angle in degrees, generator parameter (`rdAnalUVParameter`).
    pub(crate) uv: Point2,
    /// The point's location (`reLocation`).
    pub(crate) location: LocationType,
    /// The point is in the sweep interval (upstream returns `SM_ERR` otherwise).
    pub(crate) inside: bool,
}

/// A curve named by the solutions of a curve intersection: its natural interval (the
/// solvers' duplicate tests read it through the object, as upstream does).
#[derive(Debug, Clone, Copy, PartialEq)]
struct CurveHandle(Extent1d);

impl SolutionObject for CurveHandle {
    fn kind(&self) -> ObjectKind {
        ObjectKind::Curve
    }

    fn natural_interval(&self) -> Option<Extent1d> {
        Some(self.0)
    }
}

/// Not upstream (solidcraft#28696): the stretch of an offset generator `curve` over
/// `domain` to keep where it meets the axis more than once (`crossings`, its
/// intersections with the axis). Those within `tol` of an end of the curve are where the
/// curve starts or ends on the axis (the offset of a smooth pole) and cut nothing; the
/// others cut the curve into stretches, each wholly on one side of the axis, its side
/// read at its middle along `x_axis` from `origin`. Where exactly one stretch lies on the
/// generatrix's side (positive radius), that stretch is kept: past a crossing the offset
/// sweeps a surface folded through the axis (the inward offset of a sharp pole meets the
/// axis short of it, `d / sin(a)` short for a cone of half angle `a`), as past the one
/// crossing above. `None` where nothing is cut: no crossing inside, a crossing that
/// runs along the axis (no point to cut at), or no or several stretches on the
/// generatrix's side, which one surface cannot keep.
///
/// # Errors
///
/// Those of the curve's evaluations and of the solutions' parameters.
fn generatrix_side_between_crossings<O>(
    k: &Kernel,
    curve: &Curve,
    domain: &Extent1d,
    crossings: &[Solution<O>],
    origin: Point3,
    x_axis: crate::geom::vector3d::Vec3,
    tol: f64,
) -> Result<Option<Extent1d>> {
    let Some(bounds) = stretch_bounds(k, curve, domain, crossings, tol)? else {
        return Ok(None);
    };
    let mut kept = None;
    for (&lo, &hi) in bounds.iter().zip(bounds.iter().skip(1)) {
        let middle = curve.evaluate_point(k, 0.5 * (lo + hi))?;
        if (middle - origin).dot(x_axis) > 0.0 {
            if kept.is_some() {
                return Ok(None);
            }
            kept = Some((lo, hi));
        }
    }
    let Some((min, max)) = kept else {
        return Ok(None);
    };
    let mut stretch = *domain;
    stretch.set_min_max(min, max)?;
    Ok(Some(stretch))
}

/// The bounds of the stretches the crossings `crossings` of the axis cut the offset generator
/// `curve` over `domain` into, as [`generatrix_side_between_crossings`] reads them: the
/// domain's ends and the crossings inside it, sorted, but for those within `tol` of an end of
/// the curve. `None` where nothing is cut: no crossing inside, or one that runs along the axis.
///
/// # Errors
///
/// Those of the curve's evaluations and of the solutions' parameters.
fn stretch_bounds<O>(
    k: &Kernel,
    curve: &Curve,
    domain: &Extent1d,
    crossings: &[Solution<O>],
    tol: f64,
) -> Result<Option<Vec<f64>>> {
    let ends = [
        curve.evaluate_point(k, domain.min())?,
        curve.evaluate_point(k, domain.max())?,
    ];
    let mut cuts = Vec::new();
    for crossing in crossings {
        if crossing.solution_type == SolutionType::RangeOfValues {
            return Ok(None);
        }
        let t = crossing.start.param(0)?;
        if !(t > domain.min() && t < domain.max()) {
            continue;
        }
        let at = curve.evaluate_point(k, t)?;
        if ends.iter().any(|end| end.distance(at) <= tol) {
            continue;
        }
        cuts.push(t);
    }
    if cuts.is_empty() {
        return Ok(None);
    }
    cuts.sort_by(f64::total_cmp);
    cuts.dedup();
    let mut bounds = vec![domain.min()];
    bounds.extend(cuts);
    bounds.push(domain.max());
    Ok(Some(bounds))
}

/// Not upstream (#42739): the parameter of `curve`'s point nearest `point` (its natural, NURBS
/// parameter, the one [`Curve::evaluate_point`] takes), and its distance: the nearest of
/// [`NEAREST_SAMPLES`] points spread evenly over its natural interval, then
/// [`NARROWING_STEPS`] steps of a golden-section search of the distance over the samples'
/// interval on either side of it. Its use, a point at the offset distance from the curve (an
/// offset generator's end of a stretch), has one nearest point, near which the distance has its
/// one minimum; the caller checks the distance found is the offset distance.
///
/// # Errors
///
/// Those of the curve's evaluations.
fn nearest_parameter(k: &Kernel, curve: &Curve, point: Point3) -> Result<(f64, f64)> {
    let ivl = curve.natural_interval();
    let (t0, t1) = (ivl.min(), ivl.max());
    let span = t1 - t0;
    let at = |i: usize| t0 + span * i as f64 / NEAREST_SAMPLES as f64;
    let mut best = (0, f64::INFINITY);
    for i in 0..=NEAREST_SAMPLES {
        let d = curve.evaluate_point(k, at(i))?.distance(point);
        if d < best.1 {
            best = (i, d);
        }
    }
    let (mut a, mut b) = (
        at(best.0.saturating_sub(1)),
        at((best.0 + 1).min(NEAREST_SAMPLES)),
    );
    let ratio = 0.5 * (5.0_f64.sqrt() - 1.0);
    let mut c = b - ratio * (b - a);
    let mut d = a + ratio * (b - a);
    let mut fc = curve.evaluate_point(k, c)?.distance(point);
    let mut fd = curve.evaluate_point(k, d)?.distance(point);
    for _ in 0..NARROWING_STEPS {
        if fc < fd {
            b = d;
            d = c;
            fd = fc;
            c = b - ratio * (b - a);
            fc = curve.evaluate_point(k, c)?.distance(point);
        } else {
            a = c;
            c = d;
            fc = fd;
            d = a + ratio * (b - a);
            fd = curve.evaluate_point(k, d)?.distance(point);
        }
    }
    Ok(if fc < fd { (c, fc) } else { (d, fd) })
}

/// Not upstream (#42739): the stretch of the generator between the parameters of `ends` (each
/// a parameter and its distance from an end of a stretch of the offset, [`nearest_parameter`]).
/// An end of the offset lies at the offset `distance` from its point of the generator, within
/// `slack`; a nearest point at any other distance is not that point (the search found another
/// stretch of the generator, nearer or farther), and the stretch is then the generator's `whole`
/// interval, so that a caller refuses every face of the surface rather than miss one.
fn stretch_on_generator(
    whole: Extent1d,
    [(a, da), (b, db)]: [(f64, f64); 2],
    distance: f64,
    slack: f64,
) -> Extent1d {
    if (da - distance).abs() <= slack && (db - distance).abs() <= slack {
        Extent1d::from_min_max(a.min(b), a.max(b))
    } else {
        whole
    }
}

/// The samples [`nearest_parameter`] starts from.
const NEAREST_SAMPLES: usize = 64;

/// The golden-section steps of [`nearest_parameter`]: each shortens the bracket to 0.618 of its
/// length, so 40 take the two sample intervals it starts from (1/32 of the curve's interval) to
/// 4e-9 of them, and a distance at its least changes with the square of a step off it. A fixed
/// count ends however large the parameters are, where rounding can keep the bracket from
/// shrinking below a set fraction of the interval (as cad-geom's rolling circle narrows its
/// bracket).
const NARROWING_STEPS: usize = 40;

/// Not upstream (#42739): the stretches between the crossings of the offset generator `curve`
/// over `domain` (as [`stretch_bounds`] cuts it) that lie on the far side of the axis from the
/// generatrix, read at their middles along `x_axis` from `origin`; empty where nothing is cut.
///
/// # Errors
///
/// Those of the curve's evaluations and of the solutions' parameters.
fn stretches_past_axis<O>(
    k: &Kernel,
    curve: &Curve,
    domain: &Extent1d,
    crossings: &[Solution<O>],
    origin: Point3,
    x_axis: crate::geom::vector3d::Vec3,
    tol: f64,
) -> Result<Vec<(f64, f64)>> {
    let Some(bounds) = stretch_bounds(k, curve, domain, crossings, tol)? else {
        return Ok(Vec::new());
    };
    let mut past = Vec::new();
    for (&lo, &hi) in bounds.iter().zip(bounds.iter().skip(1)) {
        let middle = curve.evaluate_point(k, 0.5 * (lo + hi))?;
        if (middle - origin).dot(x_axis) < 0.0 {
            past.push((lo, hi));
        }
    }
    Ok(past)
}

impl SurfOfRevolution {
    // ---- domain edits ---------------------------------------------------------------

    /// Sets the STEP domain `new_step_uv_domain` (degrees by generator parameters),
    /// adjusts the generator to its V interval and rebuilds the NURB and the polar
    /// converter (`AdjustSTEPUVDomain`). Nothing happens when the domain is the
    /// current one (within `SM_EFF_ZERO`).
    ///
    /// # Errors
    ///
    /// `SM_ERR_NULL_POINTER` without generator; those of the generator's
    /// `AdjustSTEPInterval` and of [`Self::make_nurb`].
    pub fn adjust_step_uv_domain(
        &mut self,
        k: &Kernel,
        new_step_uv_domain: &Extent2d,
    ) -> Result<()> {
        self.adjust_step_uv_domain_using(k, new_step_uv_domain, &Self::own_sweep_iso)
    }

    /// [`Self::adjust_step_uv_domain`] with the polar converter rebuilt from the sweep
    /// iso curves of `iso` (upstream's virtual `Reparameterize` / `MakeNurb` /
    /// `CreateIsoParametricCurve`: a derived class such as `SmCone` passes its
    /// override).
    ///
    /// # Errors
    ///
    /// Those of [`Self::adjust_step_uv_domain`].
    pub(crate) fn adjust_step_uv_domain_using(
        &mut self,
        k: &Kernel,
        new_step_uv_domain: &Extent2d,
        iso: SweepIsoFn<'_>,
    ) -> Result<()> {
        // no work - input domain = current domain
        if new_step_uv_domain.is_contained_by(&self.anal_uv_domain, EFF_ZERO)
            && self
                .anal_uv_domain
                .is_contained_by(new_step_uv_domain, EFF_ZERO)
        {
            return Ok(());
        }

        // Not upstream (#428, WR-211): the domain is stored only after the generator
        // accepts it, so a rejected generator edit does not change the surface's
        // advertised domain (upstream stores it first).
        let v_ivl = new_step_uv_domain.v_interval();
        let gen = self.gen_curve.as_mut().ok_or_else(|| {
            SolidError::surface(OP_ADJUST, SurfaceFailure::SurfaceWithoutGenerator)
        })?;
        gen_adjust_step_interval(k, gen, &v_ivl)?;
        self.anal_uv_domain = *new_step_uv_domain;

        // build Nurb domain from Analytic domain
        let mut nurb_domain = *new_step_uv_domain;
        if self.swap_uv {
            nurb_domain.transpose();
        }

        // set Surface and GenCurve nurb domain (status ignored)
        ignore_status(self.reparameterize_using(k, &nurb_domain, iso))?;

        // rebuild the associated m_pNurb and PolarConverter
        self.make_nurb_with_sweep_params_using(k, None, iso)?;
        Ok(())
    }

    /// Trims to the NURB domain `new_nurb_uv_domain` (`TrimWithDomain`): the STEP
    /// domain and the generator are updated to it, the NURB is rebuilt on the
    /// trimmed STEP domain and then reparameterised onto the new NURB domain, and the
    /// polar converter is rebuilt (statuses of the update, the reparameterisation and
    /// the rebuild ignored). The surface geometry is preserved; the NURB
    /// parameterisation between the domain corners may differ slightly.
    ///
    /// # Errors
    ///
    /// `SM_ERR_OUTSIDE_OF_DOMAIN` (1020) when the domain is not inside the current NURB
    /// domain (within `SM_EFF_ZERO_PARAM`); those of [`Self::make_nurb`].
    pub fn trim_with_domain(&mut self, k: &Kernel, new_nurb_uv_domain: &Extent2d) -> Result<()> {
        self.trim_with_domain_using(
            k,
            new_nurb_uv_domain,
            &|s, k, uv| s.convert_uv_from_nurbs_to_step_or_written(k, uv),
            &Self::own_sweep_iso,
        )
    }

    /// Not upstream (WR-700, the fork's tangency-labs/smlib@6f811b8,
    /// `SmSurfOfRevolution::TrimKeepsParameterization`): whether
    /// [`Self::trim_with_domain`] to `trim_domain` keeps the surface's
    /// parameterization, so curves made on its parameters (a face's trim curves) still
    /// lie on it. `natural` is the surface's `GetNaturalUVDomain` now. It is true where
    /// the rotation's range stays as it is (within `SM_EFF_ZERO_PARAM` both ways) and the
    /// generator is untrimmed or a line: the trim rebuilds a circle's arcs over a smaller
    /// angle with another rational parameterization, and a line over the image of the
    /// trim interval under its affine map.
    #[must_use]
    pub fn trim_keeps_parameterization(&self, natural: &Extent2d, trim_domain: &Extent2d) -> bool {
        let (rot_now, rot_new, gen_now, gen_new) = if self.swap_uv {
            (
                natural.v_interval(),
                trim_domain.v_interval(),
                natural.u_interval(),
                trim_domain.u_interval(),
            )
        } else {
            (
                natural.u_interval(),
                trim_domain.u_interval(),
                natural.v_interval(),
                trim_domain.v_interval(),
            )
        };

        // the same rotation range (as TrimWithDomain tells an untrimmed domain)
        if !rot_now.is_contained_by(&rot_new, EFF_ZERO_PARAM)
            || !rot_new.is_contained_by(&rot_now, EFF_ZERO_PARAM)
        {
            return false;
        }

        // the generator untrimmed, or a line
        if gen_now.is_contained_by(&gen_new, EFF_ZERO_PARAM)
            && gen_new.is_contained_by(&gen_now, EFF_ZERO_PARAM)
        {
            return true;
        }
        matches!(
            self.gen_curve.as_ref().map(Curve::kind),
            Some(CurveKind::Line(_))
        )
    }

    /// [`Self::trim_with_domain`] with upstream's virtual calls taken from a derived
    /// class (`SmSphere`, `SmTorus`): `convert` is its `ConvertUVFromNURBSToSTEP` (in
    /// `UpdateAnalyticalDomain`) and `iso` its `CreateIsoParametricCurve` (in
    /// `MakeNurb`, `Reparameterize` and `RebuildPolarConverter`).
    ///
    /// # Errors
    ///
    /// Those of [`Self::trim_with_domain`]; those of `convert` (upstream ignores the
    /// status and reads the corner it may not have written).
    pub(crate) fn trim_with_domain_using(
        &mut self,
        k: &Kernel,
        new_nurb_uv_domain: &Extent2d,
        convert: &dyn Fn(&Self, &Kernel, Point2) -> Result<Point2>,
        iso: SweepIsoFn<'_>,
    ) -> Result<()> {
        // locals
        let current = self.base.natural_uv_domain();

        // check input - new trim UV domain must be inside current natural UV domain
        if !new_nurb_uv_domain.is_contained_by(&current, EFF_ZERO_PARAM) {
            return Err(Failure::new(OP_TRIM, SurfaceFailure::TrimDomainOutside)
                .with_status(SM_ERR_OUTSIDE_OF_DOMAIN)
                .into_error());
        }

        // no work - new and current domains are same size
        if current.is_contained_by(new_nurb_uv_domain, EFF_ZERO_PARAM) {
            return Ok(());
        }

        // Update just the analytic domain and the GenCurve (both analytic and NURB)
        let min_anal_uv = convert(self, k, new_nurb_uv_domain.min())?;
        let max_anal_uv = convert(self, k, new_nurb_uv_domain.max())?;
        ignore_status(self.update_analytical_domain_from_step(
            k,
            new_nurb_uv_domain,
            min_anal_uv,
            max_anal_uv,
        ))?;

        // rebuild Nurbs surface from updated analytic domain. (right shape - wrong
        // UVDomain)
        self.make_nurb_with_sweep_params_using(k, None, iso)?;

        // adjust Nurb Surface UVDomain (GetOrCreateGwNurbPointer: the virtual MakeNurb
        // when missing, status ignored)
        if self.base.nurb.is_none() {
            ignore_status(self.make_nurb_with_sweep_params_using(k, None, iso))?;
        }
        ignore_status(self.reparameterize_using(k, new_nurb_uv_domain, iso))?;

        // rebuild the sweep polar converter
        ignore_status(self.rebuild_polar_converter(k, iso))?;
        Ok(())
    }

    // ---- inversion ------------------------------------------------------------------

    /// The STEP parameters of `point_on_surf` (which must lie on the surface within
    /// `tol_3d`) and its location (`STEPInversion`): degrees about the axis and the
    /// generator's STEP parameter. A non-planar generator runs
    /// [`BSplineSurface::step_inversion`] over the NURB image of `anal_domain`. A planar
    /// generator is solved analytically: the point is swung onto the generator's plane,
    /// the sweep angle (the larger of two on a seam when it is below the end of the
    /// sweep) gives the U parameter, the point's distance from the axis a pole, and
    /// the swung point is intersected with the generator for the V parameter. On a
    /// seam, `uv_guess` picks the end nearer to it. The point is swung onto both half
    /// planes of the generator's plane, and the first on which it lies on the
    /// generator (+X, then -X at the angle 180 degrees on) gives both parameters, so a
    /// generator that crosses the axis inverts on both sides of it (WR-738; upstream
    /// swings it onto the +X half plane only).
    ///
    /// # Errors
    ///
    /// `SM_ERR_OUTSIDE_OF_DOMAIN` for a point outside the sweep interval and
    /// `SM_ERR_NOT_WITHIN_TOLERANCE` for one not on the generator (answers apart from
    /// failures, as the SolidCraft fork's dfc7cb6, WR-662; upstream returns `SM_ERR` for
    /// both); those of
    /// the conversions, the start-plane transform and the generator solve;
    /// [`SolidError::Unported`] from [`BSplineSurface::step_inversion`] (non-planar
    /// generator).
    pub fn step_inversion(
        &self,
        k: &Kernel,
        anal_domain: &Extent2d,
        point_on_surf: Point3,
        tol_3d: f64,
        uv_guess: Option<Point2>,
    ) -> Result<(Point2, LocationType)> {
        let r =
            match self.step_inversion_with_outputs(k, anal_domain, point_on_surf, tol_3d, uv_guess)
            {
                Ok(r) => r,
                Err(e) if is_off_generator(&e) => {
                    return Err(Failure::new(OP_STEP_INV, SurfaceFailure::PointOffSurface)
                        .caused_by(e)
                        .into_error());
                }
                Err(e) => return Err(e),
            };
        if r.inside {
            Ok((r.uv, r.location))
        } else {
            // the fork (tangency-labs/smlib dfc7cb6): outside the sweep is an answer
            Err(SolidError::surface(
                OP_STEP_INV,
                SurfaceFailure::PointOutsideSweep,
            ))
        }
    }

    /// The non-planar generator branch of `STEPInversion`: the general B-spline
    /// inversion over the NURB image of `anal_domain`, with the parameter conversions
    /// upstream calls virtually (`ConvertUVFromSTEPToNURBS` /
    /// `ConvertUVFromNURBSToSTEP`): this class's own, or those of a derived class that
    /// inherits `STEPInversion` (`SmTorus`, `SmCone`). The B-spline inversion's own
    /// virtual solves run on `surface` (the derived surface upstream's `this` is) when
    /// given, else on a plain B-spline surface of this NURB
    /// ([`BSplineSurface::step_inversion`]).
    ///
    /// # Errors
    ///
    /// Those of [`BSplineSurface::step_inversion`] and of `to_step`;
    /// [`SolidError::Unported`] from `to_nurbs` (its other errors are ignored, as
    /// upstream ignores the status).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn step_inversion_non_planar(
        &self,
        k: &Kernel,
        anal_domain: &Extent2d,
        point_on_surf: Point3,
        tol_3d: f64,
        uv_guess: Option<Point2>,
        surface: Option<&Surface>,
        to_nurbs: impl Fn(Point2) -> Result<Point2>,
        to_step: impl Fn(Point2) -> Result<Point2>,
    ) -> Result<StepInversionOutputs> {
        // Not planar, must use the general solver.

        // Have to convert the analytical domain to a NURBS domain (the statuses are
        // ignored: a failed conversion leaves the STEP point).
        let mut nurbs_domain = Extent2d::new();
        let step_min = anal_domain.min();
        let nurbs_min = ignored(to_nurbs(step_min))?.unwrap_or(step_min);
        nurbs_domain.add_point(nurbs_min);
        let step_max = anal_domain.max();
        let nurbs_max = ignored(to_nurbs(step_max))?.unwrap_or(step_max);
        nurbs_domain.add_point(nurbs_max);

        let (nurbs_parameter, location) = match surface {
            Some(surface) => self.base.step_inversion_on(
                k,
                surface,
                &nurbs_domain,
                point_on_surf,
                tol_3d,
                uv_guess,
            )?,
            None => self
                .base
                .step_inversion(k, &nurbs_domain, point_on_surf, tol_3d, uv_guess)?,
        };
        let step = to_step(nurbs_parameter)?;
        Ok(StepInversionOutputs {
            uv: step,
            location,
            inside: true,
        })
    }

    /// [`Self::step_inversion`] with the outputs upstream writes before returning
    /// `SM_ERR` for a point outside the sweep interval (`inside` is `false` then),
    /// for derived classes that read them (`SmCone`).
    ///
    /// # Errors
    ///
    /// Those of [`Self::step_inversion`] except the outside-the-sweep `SM_ERR`.
    pub(crate) fn step_inversion_with_outputs(
        &self,
        k: &Kernel,
        anal_domain: &Extent2d,
        point_on_surf: Point3,
        tol_3d: f64,
        uv_guess: Option<Point2>,
    ) -> Result<StepInversionOutputs> {
        // pass call along for nonPlanar generator curves
        if !self.planar_generator {
            return self.step_inversion_non_planar(
                k,
                anal_domain,
                point_on_surf,
                tol_3d,
                uv_guess,
                None,
                |uv| self.convert_uv_from_step_to_nurbs(k, uv),
                |uv| self.convert_uv_from_nurbs_to_step(k, uv),
            );
        }

        // Generator curve is planar, so we can solve it analytically.

        // Rotate Point to StartPlane, and intersect the rotated point with genCurve
        // (with WR-738 the first half plane of the start plane on which it lies on the
        // generator, see `start_plane_sides`)
        let mut on_generator = None;
        for sp in self.start_plane_sides(point_on_surf, tol_3d)? {
            let solve =
                self.solve_on_generator(k, self.is_out_of_bounds_enabled(), sp.point, tol_3d)?;
            if let Some(first) = solve.2.first() {
                let v0 = first.start.param(0)?;
                on_generator = Some((sp, solve, v0));
                break;
            }
        }

        // error - rotated point not on GenCurve (told apart from failures by
        // `is_off_generator`; the public inversion answers it, with the fork's fix, as
        // SM_ERR_NOT_WITHIN_TOLERANCE)
        let Some((sp, (gen, ivl, solutions), v0)) = on_generator else {
            return Err(SolidError::surface(
                OP_STEP_INV,
                SurfaceFailure::PointNotOnGenerator,
            ));
        };
        let num_angles = sp.angles_deg.len();
        let angle0 = sp.angles_deg.first().copied().unwrap_or(0.0);
        let angle1 = sp.angles_deg.get(1).copied().unwrap_or(0.0);

        // set output U value (angle about rotation axis)
        //  For points on seams and larger angle is less than 360
        //  then the point is a little closer to the high side, else use low side value
        let u_domain = self.anal_uv_domain.u_interval();
        let mut u = if num_angles > 1 && angle1 < u_domain.max() - EFF_ZERO {
            angle1
        } else {
            angle0
        };

        // get Point/RotationAxis distance
        let (dist, _) = line_point_distance(
            self.position.origin(),
            self.position.z_axis(),
            point_on_surf,
        );

        // set output point classification
        let mut location = if dist < tol_3d {
            LocationType::Pole
        } else if num_angles == 2 {
            LocationType::USeam
        } else if sp.inside {
            LocationType::Interior
        } else {
            LocationType::Exterior
        };

        // If a guess was given and we're on the seam, set u-parameter to what's closer
        // to the guess.
        if location == LocationType::USeam {
            if let Some(guess) = uv_guess {
                if guess.x > u_domain.mid() {
                    u = u_domain.max();
                }
            }
        }

        // set output V coordinate (the first solution's, read where the side was chosen)
        let mut v = v0;

        // for points on closed genCurve seams - update point classification
        if solutions.len() > 1
            && gen.is_closed(k, &ivl, tol_3d)?
            && ivl.is_value_on_boundary(v, EFF_ZERO).0
        {
            location = match location {
                LocationType::Interior => LocationType::VSeam,
                LocationType::USeam => LocationType::UvSeam,
                other => other,
            };

            // On the v-seam. If a guess was given, set v-parameter to what's closer to
            // the guess.
            if let Some(guess) = uv_guess {
                let v_domain = self.anal_uv_domain.v_interval();
                if guess.y > v_domain.mid() {
                    v = v_domain.max();
                }
            }
        }

        // all done
        Ok(StepInversionOutputs {
            uv: Point2::new(u, v),
            location,
            inside: sp.inside,
        })
    }

    /// Not upstream (#27195): [`Self::step_inversion_with_outputs`]'s parameters, location
    /// and sweep test for a point the caller built on this surface, without the test
    /// that it lies on the surface; `None` unless the generator is a planar line (the
    /// caller then uses the tested inversion). The point is turned onto both half
    /// planes of the start plane
    /// ([`Self::start_plane_sides`]) and the line's closed-form inversion
    /// ([`Curve::step_inversion`]) gives its parameter on each; the half plane whose foot
    /// is nearer the turned point is taken (the +X one on a tie, as upstream's order).
    /// The angle and the location are chosen as there (a line generator has no closed
    /// seam, and no guess is given).
    ///
    /// The tested inversion decides membership against `tol_3d`, and a point built on
    /// the surface far from the origin can miss it by its coordinates' rounding (a
    /// crossing line of two nearly parallel cylinders 1e5 out turns 1.9e-11 off the
    /// generator against 1.1e-11). The caller's construction is the proof here.
    ///
    /// # Errors
    ///
    /// Those of the start-plane transform and of the line's inversion and evaluation.
    pub(crate) fn step_parameters_built_on(
        &self,
        k: &Kernel,
        point_on_surf: Point3,
        tol_3d: f64,
    ) -> Result<Option<StepInversionOutputs>> {
        if !self.planar_generator {
            return Ok(None);
        }
        let gen = self.gen()?;
        if !matches!(gen.kind(), CurveKind::Line(_)) {
            return Ok(None);
        }
        let mut nearest: Option<(StartPlanePoint, f64, f64)> = None;
        for sp in self.start_plane_sides(point_on_surf, tol_3d)? {
            let v = gen.step_inversion(k, sp.point)?;
            let gap = gen.evaluate_step_point(k, v)?.distance(sp.point);
            if nearest.as_ref().is_none_or(|(_, _, best)| gap < *best) {
                nearest = Some((sp, v, gap));
            }
        }
        let Some((sp, v, _)) = nearest else {
            return Ok(None);
        };
        let num_angles = sp.angles_deg.len();
        let angle0 = sp.angles_deg.first().copied().unwrap_or(0.0);
        let angle1 = sp.angles_deg.get(1).copied().unwrap_or(0.0);
        let u_domain = self.anal_uv_domain.u_interval();
        let u = if num_angles > 1 && angle1 < u_domain.max() - EFF_ZERO {
            angle1
        } else {
            angle0
        };
        let (dist, _) = line_point_distance(
            self.position.origin(),
            self.position.z_axis(),
            point_on_surf,
        );
        let location = if dist < tol_3d {
            LocationType::Pole
        } else if num_angles == 2 {
            LocationType::USeam
        } else if sp.inside {
            LocationType::Interior
        } else {
            LocationType::Exterior
        };
        Ok(Some(StepInversionOutputs {
            uv: Point2::new(u, v),
            location,
            inside: sp.inside,
        }))
    }

    /// The generator's solutions at `point` (the point rotated into the generator's
    /// plane), on a copy of the generator, over its STEP interval or, `beyond`, over
    /// its maximum analytic domain with the copy's out-of-bounds flag on; with the copy
    /// and the interval solved over.
    ///
    /// # Errors
    ///
    /// Those of the generator's interval and `GlobalPointSolveSTEP`.
    fn solve_on_generator(
        &self,
        k: &Kernel,
        beyond: bool,
        point: Point3,
        tol_3d: f64,
    ) -> Result<(Curve, Extent1d, Vec<Solution<NoHandle>>)> {
        let mut gen = self.gen()?.clone();
        let mut ivl = gen_step_interval(&gen)?;
        if beyond {
            ivl = gen_max_analytic_domain(k, &gen)?;
            if let Some(b) = gen_base_mut(&mut gen) {
                b.set_out_of_bounds_enabled(true);
            }
        }
        let solutions = gen.global_point_solve_step::<NoHandle>(
            k,
            &ivl,
            SolverOperation::Intersect,
            point,
            tol_3d,
            None,
            None,
            SolutionRequested::All,
            None,
            None,
        )?;
        Ok((gen, ivl, solutions))
    }

    /// Not upstream (#2578): [`Self::step_inversion`] without the surface's domain, for
    /// a caller that is about to set it (a face's STEP window,
    /// [`crate::surface::step_window::face_window`]). With a planar generator, the
    /// point's sweep angle is taken whether or not it lies in the sweep interval (in
    /// the interval's period, the lower angle on a seam), and its generator parameter
    /// is the generator's closed-form inversion ([`Curve::step_inversion`]: lines,
    /// conics, parabolas, hyperbolas, without a domain) or, for any other generator,
    /// its solve over the generator's maximum analytic domain; on both half planes
    /// (WR-738), as [`Self::step_inversion`]. A non-planar generator runs
    /// [`Self::step_inversion`] over [`Self::max_analytic_domain`].
    ///
    /// # Errors
    ///
    /// `SM_ERR_NOT_WITHIN_TOLERANCE` when the point's rotation lies farther than
    /// `tol_3d` from the generator; those of the start-plane transform, the generator's
    /// inversion or solve, and (non-planar) [`Self::step_inversion`].
    pub fn step_inversion_unbounded(
        &self,
        k: &Kernel,
        point_on_surf: Point3,
        tol_3d: f64,
    ) -> Result<(Point2, LocationType)> {
        if !self.planar_generator {
            let domain = self.max_analytic_domain(k)?;
            return self.step_inversion(k, &domain, point_on_surf, tol_3d, None);
        }
        let mut on_generator = None;
        for sp in self.start_plane_sides(point_on_surf, tol_3d)? {
            if let Some(v) = self.generator_param_unbounded(k, sp.point, tol_3d)? {
                on_generator = Some((sp, v));
                break;
            }
        }
        let Some((sp, v)) = on_generator else {
            return Err(not_within_tolerance(OP_STEP_INV));
        };
        let u = sp.angles_deg.first().copied().unwrap_or(0.0);
        let (dist, _) = line_point_distance(
            self.position.origin(),
            self.position.z_axis(),
            point_on_surf,
        );
        let location = if dist < tol_3d {
            LocationType::Pole
        } else if sp.angles_deg.len() > 1 {
            LocationType::USeam
        } else {
            LocationType::Interior
        };
        Ok((Point2::new(u, v), location))
    }

    /// The generator's STEP parameter at `point` in its plane, `None` when `point` is
    /// farther than `tol_3d` from it: the generator's closed-form inversion
    /// ([`Curve::step_inversion`]: lines, conics, parabolas, hyperbolas, without a
    /// domain) or, for any other generator, its solve over its maximum analytic domain.
    ///
    /// # Errors
    ///
    /// Those of the generator's inversion, evaluation and solve.
    fn generator_param_unbounded(
        &self,
        k: &Kernel,
        point: Point3,
        tol_3d: f64,
    ) -> Result<Option<f64>> {
        let gen = self.gen()?;
        match gen.kind() {
            CurveKind::Line(_)
            | CurveKind::Ellipse(_)
            | CurveKind::Parabola(_)
            | CurveKind::Hyperbola(_) => {
                let v = gen.step_inversion(k, point)?;
                if gen.evaluate_step_point(k, v)?.distance(point) > tol_3d {
                    return Ok(None);
                }
                Ok(Some(v))
            }
            _ => {
                let (_, _, solutions) = self.solve_on_generator(k, true, point, tol_3d)?;
                solutions.first().map(|s| s.start.param(0)).transpose()
            }
        }
    }

    /// The point turned about the axis onto the start (X/Z) plane, as
    /// [`Self::transform_point_to_start_plane`] turns it onto the +X half plane, with
    /// its angles in the sweep interval, and also onto the -X half plane (WR-738), at
    /// the angles 180 degrees on: the point's
    /// circle about the axis meets the generator's plane in these two points, and a
    /// generator that crosses the axis reaches either (the surface's points on its
    /// other side are `Rz(u) λ(v)` with `λ(v)` on the -X half plane). The +X one comes
    /// first, as upstream, so a point that lies on the generator there keeps
    /// upstream's parameters; upstream turns the point onto the +X half plane only,
    /// and refuses the points of the other side.
    ///
    /// # Errors
    ///
    /// Those of [`Self::transform_point_to_start_plane`].
    fn start_plane_sides(&self, point: Point3, tol_3d: f64) -> Result<Vec<StartPlanePoint>> {
        let near = self.transform_point_to_start_plane(point, tol_3d, false)?;
        // `p` turned by 180 degrees about the axis: mirrored through its foot on it
        let origin = self.position.origin();
        let z_axis = self.position.z_axis();
        let half_turn = |p: Point3| 2.0 * (origin + (p - origin).dot(z_axis) * z_axis) - p;
        let mut far = self.transform_point_to_start_plane(half_turn(point), tol_3d, false)?;
        far.point = half_turn(near.point);
        Ok(vec![near, far])
    }

    // ---- offsets --------------------------------------------------------------------

    /// The offset surface at the signed distance `signed_offset_distance` (negative:
    /// opposite the surface normal) approximated within `approx_tol_3d`
    /// (`CreateOffsetSurface`): the generator is offset in its plane (lines and circles
    /// stay lines and circles), simplified, cut at its crossing of the axis (the larger
    /// part is kept) and swept by [`Self::make_nurb_with_sweep_params`] along the first
    /// non-degenerate sweep circle of the surface. The offset surface has the STEP
    /// domain of this one with the offset generator's STEP interval.
    ///
    /// Not upstream (#42739): where the offset generator crosses the axis twice or more and
    /// no stretch between the crossings, or two or more, lie on the generatrix's side, nothing
    /// is cut and the whole offset is returned, with the stretches past the axis (a negative
    /// radius) in it. [`Self::offset_past_axis`] gives those stretches; a caller that builds a
    /// face on this surface refuses a face whose own stretch of the generator reaches one (the
    /// offset executive's face offset and solidcore-ops' in-memory face offset do).
    ///
    /// Right only for a generator in the frame's x-z plane ([`Self::planar_generator`]): the
    /// surface's normal lies in the plane through the axis and the point.
    /// [`Surface::create_offset_surface`](crate::surface::surface::Surface::create_offset_surface)
    /// offsets any other by the surface's own normals and does not call this.
    ///
    /// # Errors
    ///
    /// `SM_ERR_NULL_POINTER` without generator; those of the directrices, the generator
    /// offset, the knot removal, the axis segment and the sweep;
    /// [`SolidError::Unported`] where the offset approximation is.
    pub fn create_offset_surface(
        &self,
        k: &Kernel,
        signed_offset_distance: f64,
        approx_tol_3d: f64,
    ) -> Result<Self> {
        // locals
        let input_nurb_domain = self.base.natural_uv_domain();
        let gen_curve_nurb_ivl = if self.swap_uv {
            input_nurb_domain.u_interval()
        } else {
            input_nurb_domain.v_interval()
        };

        // Get a nonDegenerate SweepCurve, to pass to MakeNurbWithSweepParams().
        let mut sweep_curve: Option<Curve> = None;
        let cnt: usize = 7;
        for ii in 0..cnt {
            let frac = if ii == 0 {
                0.0
            } else if ii == cnt - 1 {
                1.0
            } else {
                ii as f64 / (cnt - 1) as f64
            };
            let param = gen_curve_nurb_ivl.evaluate(frac);
            let dir = self.create_directrix_at_generator_param(k, param)?;
            if dir.radius > EFF_ZERO_SQRT {
                sweep_curve = Some(dir.directrix);
                break;
            }
        }

        let (off_curve, _) = self.offset_generator(k, signed_offset_distance, approx_tol_3d)?;

        // The offset surface's V interval is the offset curve's STEP interval.
        let mut offset_surf_domain = self.anal_uv_domain;
        offset_surf_domain.set_v_interval(&gen_step_interval(&off_curve)?);

        // create the new offset surface of revolution
        let mut off_surf = Self::new(
            k,
            off_curve,
            self.position.origin(),
            self.position.x_axis(),
            self.position.y_axis(),
            offset_surf_domain,
            self.swap_uv,
        )?;

        // rebuild the underlying Nurb Surface - with current parameterization
        off_surf.make_nurb_with_sweep_params(k, sweep_curve.as_ref())?;
        Ok(off_surf)
    }

    /// Not upstream (#42739): the stretches of this surface's generator, in its own (STEP)
    /// parameters, whose offset by `signed_offset_distance` within `approx_tol_3d`
    /// [`Self::create_offset_surface`] keeps on the far side of the axis, at a negative radius.
    /// Empty where it cuts the offset at the axis or the offset does not cross it. Where the
    /// offset crosses more than once and no stretch between the crossings, or two or more, lie
    /// on the generatrix's side, nothing is cut and the stretches on the other side are kept:
    /// one surface of revolution cannot hold two stretches apart. A face of this surface whose
    /// own stretch of the generator reaches one of these has an offset that passes through
    /// the axis, which the caller refuses. Each stretch's ends are the generator's points
    /// nearest the offset's ends of it ([`nearest_parameter`], in its natural parameters),
    /// converted to its STEP parameters ([`Curve::convert_t_from_nurbs_to_step`]: an ellipse's
    /// angle, a line's mapped domain); where either nearest point is not at the offset distance
    /// (within a thousandth of it and ten times `approx_tol_3d`), the stretch is the generator's
    /// whole STEP interval.
    ///
    /// # Errors
    ///
    /// Those of [`Self::create_offset_surface`]'s generator offset and crossings, and of the
    /// inversion onto the generator.
    pub fn offset_past_axis(
        &self,
        k: &Kernel,
        signed_offset_distance: f64,
        approx_tol_3d: f64,
    ) -> Result<Vec<Extent1d>> {
        let (off_curve, past) = self.offset_generator(k, signed_offset_distance, approx_tol_3d)?;
        let gen = self.gen()?;
        let whole = gen_step_interval(gen)?;
        let distance = signed_offset_distance.abs();
        let slack = 1e-3 * distance + 10.0 * approx_tol_3d;
        // the generator's point nearest an end of the offset's stretch, in STEP parameters
        let end = |t: f64| -> Result<(f64, f64)> {
            let (at, off) = nearest_parameter(k, gen, off_curve.evaluate_point(k, t)?)?;
            Ok((gen.convert_t_from_nurbs_to_step(k, at)?, off))
        };
        let mut stretches = Vec::with_capacity(past.len());
        for (lo, hi) in past {
            stretches.push(stretch_on_generator(
                whole,
                [end(lo)?, end(hi)?],
                distance,
                slack,
            ));
        }
        Ok(stretches)
    }

    /// Not upstream (#42739): the direction from the axis, in the generator's half plane, in which
    /// this surface's generator lies: the frame's x axis, or its opposite for a generator behind
    /// the axis ([`generator_side`], read from the generator's control points), as
    /// [`Self::offset_generator`] reads it.
    ///
    /// # Errors
    ///
    /// `SM_ERR_NULL_POINTER` without generator; those [`generator_side`] passes on.
    pub fn generatrix_direction(&self, k: &Kernel) -> Result<crate::geom::vector3d::Vec3> {
        let gen = self.gen()?;
        let facing = generator_side(k, gen, self.position.origin(), self.position.x_axis())?;
        Ok(self.position.x_axis() * facing)
    }

    /// Not upstream (#42739): whether this surface's generator may be read against the sides of
    /// the axis of `source` ([`Self::generator_behind_axis`] with `source`'s
    /// [`Self::generatrix_direction`]): the two sweep their generators about the same axis from
    /// the same half plane. A surface of revolution is its generator turned about its axis by
    /// the angles of its domain ([`Self::make_nurb_with_sweep_params`]), so where the axes are
    /// one line pointing the same way, both generators lie on their frames' X/Z planes
    /// ([`Self::planar_generator`], the constructor's own test) and the frames' X axes are one
    /// direction, both generators turned by the same angle lie in the same half plane, and a
    /// side of the axis read on one is that side on the other. Judged within `approx_tol_3d` at
    /// the size of the generators (as far from the axis's origin as their ends and middles): the
    /// axes by
    /// [`Axis2Placement::are_coaxial`](crate::geom::axis2_placement::Axis2Placement::are_coaxial),
    /// the directions by the points that far along them. [`Self::create_offset_surface`] keeps
    /// `source`'s frame, so its surface passes; a surface recognised from a B-spline takes its
    /// frame from its first circle and its generator from the B-spline's first iso curve, which
    /// need not keep it.
    ///
    /// # Errors
    ///
    /// `SM_ERR_NULL_POINTER` without a generator; those of the generators' evaluations.
    pub fn sweeps_as(&self, k: &Kernel, source: &Self, approx_tol_3d: f64) -> Result<bool> {
        if !(self.planar_generator && source.planar_generator) {
            return Ok(false);
        }
        let origin = source.position.origin();
        let mut size = 0.0_f64;
        for gen in [self.gen()?, source.gen()?] {
            let ivl = gen.natural_interval();
            for t in [ivl.min(), 0.5 * (ivl.min() + ivl.max()), ivl.max()] {
                size = size.max((gen.evaluate_point(k, t)? - origin).length());
            }
        }
        let tol = crate::geom::tol::tol3d(approx_tol_3d);
        let size = size.max(tol);
        let along = |a: crate::geom::vector3d::Vec3, b: crate::geom::vector3d::Vec3| {
            ((a - b) * size).length() <= tol
        };
        Ok(self
            .position
            .are_coaxial(&source.position, approx_tol_3d, size)
            && along(self.position.z_axis(), source.position.z_axis())
            && along(self.position.x_axis(), source.position.x_axis()))
    }

    /// Not upstream (#42739): the stretches of this surface's own generator, in its STEP
    /// parameters (the surface's STEP V), that lie behind the axis from `toward`: of the
    /// stretches between the generator's crossings of the axis within `approx_tol_3d` (found as
    /// [`Self::offset_generator`] finds them), those whose middle lies on the far side. Read on a
    /// surface [`Self::create_offset_surface`] made, with `toward` the
    /// [`Self::generatrix_direction`] of the surface it offsets, these are the stretches its
    /// offset generator keeps past the axis, read on the generator the offset surface carries
    /// rather than on a second offset of the source. Where the generator crosses the axis nowhere
    /// inside it (only at its ends, as an offset cut at the axis or a pole, or not at all), it
    /// lies on one side: its whole interval where that is behind, read at its middle, else
    /// nothing. Empty where it runs along the axis.
    ///
    /// # Errors
    ///
    /// `SM_ERR_NULL_POINTER` without generator; those of the crossings, the generator's
    /// evaluations and the parameter conversion.
    pub fn generator_behind_axis(
        &self,
        k: &Kernel,
        toward: crate::geom::vector3d::Vec3,
        approx_tol_3d: f64,
    ) -> Result<Vec<Extent1d>> {
        let gen = self.gen()?;
        let domain = gen.natural_interval();
        let Some(crossings) = self.axis_crossings(k, gen, &domain, approx_tol_3d)? else {
            return Ok(Vec::new());
        };
        let crossings = crossings.as_slice();
        let origin = self.position.origin();
        let past = if stretch_bounds(k, gen, &domain, crossings, approx_tol_3d)?.is_some() {
            stretches_past_axis(k, gen, &domain, crossings, origin, toward, approx_tol_3d)?
        } else if crossings
            .iter()
            .any(|c| c.solution_type == SolutionType::RangeOfValues)
        {
            Vec::new()
        } else {
            // crossed nowhere inside: on one side, read at the middle
            let middle = gen.evaluate_point(k, 0.5 * (domain.min() + domain.max()))?;
            if (middle - origin).dot(toward) < 0.0 {
                vec![(domain.min(), domain.max())]
            } else {
                Vec::new()
            }
        };
        let mut stretches = Vec::with_capacity(past.len());
        for (lo, hi) in past {
            let (a, b) = (
                gen.convert_t_from_nurbs_to_step(k, lo)?,
                gen.convert_t_from_nurbs_to_step(k, hi)?,
            );
            stretches.push(Extent1d::from_min_max(a.min(b), a.max(b)));
        }
        Ok(stretches)
    }

    /// Not upstream (#42739): the stretch of this surface's generator, in its STEP parameters,
    /// whose offset is `stretch` (STEP parameters) of the generator of `offset`, a surface
    /// [`Self::create_offset_surface`] made of this one by `distance` within `approx_tol_3d`:
    /// between the generator's points nearest the ends of `stretch` ([`nearest_parameter`]), or
    /// the generator's whole STEP interval where either nearest point is not at the offset
    /// distance ([`stretch_on_generator`], with [`Self::offset_past_axis`]'s slack). It names
    /// where a refusal's point lies; it decides nothing.
    ///
    /// # Errors
    ///
    /// `SM_ERR_NULL_POINTER` without generator; those of the parameter conversions, the
    /// evaluations and the inversion onto the generator.
    pub fn stretch_under_offset(
        &self,
        k: &Kernel,
        offset: &Self,
        stretch: Extent1d,
        distance: f64,
        approx_tol_3d: f64,
    ) -> Result<Extent1d> {
        let gen = self.gen()?;
        let off = offset.gen()?;
        let whole = gen_step_interval(gen)?;
        let distance = distance.abs();
        let slack = 1e-3 * distance + 10.0 * approx_tol_3d;
        let end = |step: f64| -> Result<(f64, f64)> {
            let t = off.convert_t_from_step_to_nurbs(k, step)?;
            let (at, gap) = nearest_parameter(k, gen, off.evaluate_point(k, t)?)?;
            Ok((gen.convert_t_from_nurbs_to_step(k, at)?, gap))
        };
        Ok(stretch_on_generator(
            whole,
            [end(stretch.min())?, end(stretch.max())?],
            distance,
            slack,
        ))
    }

    /// [`Self::create_offset_surface`]'s offset generator, trimmed where it cuts at the axis,
    /// with the stretches of it (its own parameters) kept on the far side of the axis
    /// ([`Self::offset_past_axis`]).
    ///
    /// # Errors
    ///
    /// Those of [`Self::create_offset_surface`] before the sweep.
    fn offset_generator(
        &self,
        k: &Kernel,
        signed_offset_distance: f64,
        approx_tol_3d: f64,
    ) -> Result<(Curve, Vec<(f64, f64)>)> {
        let mut past = Vec::new();
        // Offset the genCurve.

        // Get the offset normal vector.
        let offset_distance = signed_offset_distance.abs();
        let sign = if (self.swap_uv || signed_offset_distance < 0.0)
            && !(self.swap_uv && signed_offset_distance < 0.0)
        {
            -1.0
        } else {
            1.0
        };

        // Not upstream: the direction from the axis the generator lies in. The surface's normal
        // turns with it, so for a generator behind the axis the side of the offset and the half
        // plane kept below are those of -x ([`generator_side`], read from the whole generator).
        let gen = self.gen()?;
        let facing = generator_side(k, gen, self.position.origin(), self.position.x_axis())?;
        let x_axis = self.position.x_axis() * facing;

        // Gen curve is in our (local) x-z plane, so the plane normal is our y axis.
        let plane_norm = (-self.position.y_axis()) * (sign * facing);

        // CreateSimpleOffset() preserves SmLines and SmCircles.
        let tol = approx_tol_3d / 10.0;
        let mut off_curve = match gen.kind() {
            CurveKind::Line(l) => {
                Curve::from(l.create_simple_offset(plane_norm, offset_distance)?.0)
            }
            CurveKind::Ellipse(e) => {
                e.create_simple_offset(k, tol, plane_norm, offset_distance, false)?
                    .0
            }
            CurveKind::BSpline(_) | CurveKind::Hyperbola(_) | CurveKind::Parabola(_) => {
                Curve::from(
                    gen_base(gen)?
                        .create_simple_offset(k, tol, plane_norm, offset_distance, false)?
                        .0,
                )
            }
            _ => return Err(not_b_spline()),
        };

        // simplify the curve if possible
        let base = gen_base_mut(&mut off_curve).ok_or_else(not_b_spline)?;
        base.remove_extra_knots(approx_tol_3d / 10.0)?;

        // Trim the offset curve with the axis of rev to avoid self intersecting results
        let mut domain = off_curve.natural_interval();
        let origin = self.position.origin();
        let solutions = self.axis_crossings(k, &off_curve, &domain, approx_tol_3d)?;
        // (WR-343) the part kept is the one on the generatrix's side (positive radius)
        if let Some(sols) = solutions {
            if sols.len() == 1 {
                // if intersection is at endpoint, do not bother trimming
                let param = sols
                    .as_slice()
                    .first()
                    .map_or(Ok(0.0), |s| s.start.param(0))?;
                // (WR-343: at neither end; upstream's `||` trims unless the interval is a
                // point)
                if domain.min() != param && domain.max() != param {
                    // (WR-343) keep the part on the generatrix's side of the axis (positive
                    // radius along the frame's x axis); upstream keeps the longer part
                    let low_mid = off_curve.evaluate_point(k, 0.5 * (domain.min() + param))?;
                    let high_mid = off_curve.evaluate_point(k, 0.5 * (param + domain.max()))?;
                    let keep_high =
                        (high_mid - origin).dot(x_axis) > (low_mid - origin).dot(x_axis);
                    if keep_high {
                        let _ = domain.set_min(param);
                    } else {
                        let _ = domain.set_max(param);
                    }
                    // may snap the interval by tol to existing knots (status ignored)
                    ignore_status(off_curve.trim(k, &mut domain, TrimMode::Notify))?;
                }
            } else if let Some(kept) = generatrix_side_between_crossings(
                k,
                &off_curve,
                &domain,
                sols.as_slice(),
                origin,
                x_axis,
                approx_tol_3d,
            )? {
                // (not upstream, solidcraft#28696) a generator from the axis back to the
                // axis (one face from nose to tip) has an offset that meets the axis at its
                // pole end and crosses it once more before the other; it is cut there too
                domain = kept;
                ignore_status(off_curve.trim(k, &mut domain, TrimMode::Notify))?;
            } else {
                // (not upstream, #42739) nothing is cut: no stretch, or two or more, lies
                // on the generatrix's side; the stretches on the other side stay
                past = stretches_past_axis(
                    k,
                    &off_curve,
                    &domain,
                    sols.as_slice(),
                    origin,
                    x_axis,
                    approx_tol_3d,
                )?;
            }
        }

        Ok((off_curve, past))
    }

    /// The crossings of `curve` over `domain` with this surface's axis, within `approx_tol_3d`
    /// ([`Self::offset_generator`]'s, read out of it for [`Self::generator_behind_axis`]): the
    /// axis segment spans the curve's whole extent along the axis, on both sides of the frame's
    /// origin; `None` where the intersection passes nothing on.
    ///
    /// # Errors
    ///
    /// Those of the curve's bounding box, the axis segment and the intersection.
    fn axis_crossings(
        &self,
        k: &Kernel,
        curve: &Curve,
        domain: &Extent1d,
        approx_tol_3d: f64,
    ) -> Result<Option<crate::geom::solution_array::SolutionArray<CurveHandle>>> {
        let z_axis = self.position.z_axis();
        let boxes = ignored(curve.calculate_bounding_box(
            k,
            domain,
            BoundingBoxRequest {
                normal: true,
                ..BoundingBoxRequest::default()
            },
            true,
        ))?;
        let bbox = boxes.and_then(|b| b.normal).unwrap_or_default();
        let height = bbox.max_dimension() * 1.5; // multiply max dimension by some factor to be sure
        let origin = self.position.origin();
        // Not upstream (WR-343, tangency-labs/solidcore#973): the axis segment spans the
        // curve's whole extent along the axis, on both sides of the frame's origin (upstream's
        // runs from the origin along +z only and misses an offset crossing the axis below it).
        let (mut axial_min, mut axial_max) = (BIG_DOUBLE, -BIG_DOUBLE);
        for corner in bbox.corners() {
            let axial = (corner - origin).dot(z_axis);
            axial_min = axial_min.min(axial);
            axial_max = axial_max.max(axial);
        }
        let axis_start = origin + (axial_min - height) * z_axis;
        let axis_end = origin + (axial_max + height) * z_axis;
        let axis_line = Curve::from(Line::create_line_segment(3, axis_start, axis_end, None)?);
        let axis_ivl = axis_line.natural_interval();
        let opts = CurveIntersectOptions {
            handles: [Some(CurveHandle(*domain)), Some(CurveHandle(axis_ivl))],
            ..CurveIntersectOptions::default()
        };
        ignored(curve.global_curve_intersect::<CurveHandle>(
            k,
            domain,
            &axis_line,
            &axis_ivl,
            approx_tol_3d,
            &opts,
        ))
    }

    // ---- intersections --------------------------------------------------------------

    /// The intersection curves of this surface over `uv_domain` with `other` over
    /// `other_uv_domain` (`GlobalSurfaceIntersect`): the special cases of a plane or
    /// another surface of revolution ([`Self::intersect_with_plane`],
    /// [`Self::intersect_with_surf_of_revolution`]) and, where they need more, the
    /// general surface intersection ([`base_global_surface_intersect`](crate::surface::surface::p2::base_global_surface_intersect)), which
    /// resets the output arrays first (`SmSurfaceIntersector::DoIntersection`).
    ///
    /// # Errors
    ///
    /// Those of the special cases; [`SolidError::Unported`] from the general
    /// intersection (`SmAdvSurfaceIntersector`).
    pub fn global_surface_intersect(
        &self,
        this: &Surface,
        k: &Kernel,
        uv_domain: &Extent2d,
        other: &Surface,
        other_uv_domain: &Extent2d,
        use_surface_edges: [bool; 2],
        approx_tol_3d: Option<f64>,
        ang_tol_rad: Option<f64>,
    ) -> Result<SurfaceIntersection> {
        self.global_surface_intersect_in::<crate::surface::surface::p4::NoObject>(
            this,
            k,
            uv_domain,
            other,
            other_uv_domain,
            use_surface_edges,
            approx_tol_3d,
            ang_tol_rad,
            None,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn global_surface_intersect_in<O: SolutionObject + Copy + PartialEq>(
        &self,
        this: &Surface,
        k: &Kernel,
        uv_domain: &Extent2d,
        other: &Surface,
        other_uv_domain: &Extent2d,
        use_surface_edges: [bool; 2],
        approx_tol_3d: Option<f64>,
        ang_tol_rad: Option<f64>,
        context: Option<SurfaceIntersectContext<'_, O>>,
    ) -> Result<SurfaceIntersection> {
        let mut out = SurfaceIntersection::default();
        self.global_surface_intersect_into(
            this,
            k,
            uv_domain,
            other,
            other_uv_domain,
            use_surface_edges,
            approx_tol_3d,
            ang_tol_rad,
            context,
            &mut out,
        )?;
        Ok(out)
    }

    /// [`Self::global_surface_intersect_in`] into `out` (upstream's output arrays). On an
    /// error `out` keeps what the failing intersection appended before it, as upstream
    /// leaves its output arrays. The general intersection, when a special case needs
    /// more, resets them first (`SmSurfaceIntersector::DoIntersection`).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn global_surface_intersect_into<O: SolutionObject + Copy + PartialEq>(
        &self,
        this: &Surface,
        k: &Kernel,
        uv_domain: &Extent2d,
        other: &Surface,
        other_uv_domain: &Extent2d,
        use_surface_edges: [bool; 2],
        approx_tol_3d: Option<f64>,
        ang_tol_rad: Option<f64>,
        context: Option<SurfaceIntersectContext<'_, O>>,
        out: &mut SurfaceIntersection,
    ) -> Result<()> {
        let mut need_nurb_intersection = true;
        match other.kind_with_nurb(k)? {
            SurfaceKind::Plane(p) => {
                need_nurb_intersection = self.intersect_with_plane_owned_using_into(
                    k,
                    p,
                    PlaneOwner::NoFace,
                    other_uv_domain,
                    approx_tol_3d,
                    &Self::own_sweep_iso,
                    revolved_contact_tol(k, [Some(this), Some(other)]),
                    out,
                )?;
            }
            SurfaceKind::Cone(c) if c.type_code() == crate::surface::surface::p2::CONE_TYPE => {
                need_nurb_intersection = self.intersect_with_cone_into(
                    k,
                    uv_domain,
                    c.as_ref(),
                    other_uv_domain,
                    approx_tol_3d,
                    revolved_contact_tol(k, [Some(this), Some(other)]),
                    out,
                )?;
            }
            SurfaceKind::SurfOfRevolution(o) => {
                need_nurb_intersection = intersect_revolved_into(
                    self,
                    k,
                    uv_domain,
                    o.as_ref(),
                    other_uv_domain,
                    approx_tol_3d,
                    revolved_contact_tol(k, [Some(this), Some(other)]),
                    out,
                )?;
            }
            SurfaceKind::Sphere(o) => {
                need_nurb_intersection = self.intersect_with_sphere_into(
                    k,
                    uv_domain,
                    o.as_ref(),
                    other_uv_domain,
                    approx_tol_3d,
                    revolved_contact_tol(k, [Some(this), Some(other)]),
                    out,
                )?;
            }
            // (an SmCylinder is not SmCone_TYPE, an SmTorus not SmSurfOfRevolution_TYPE:
            // the default branch)
            SurfaceKind::Torus(_)
            | SurfaceKind::SurfOfExtrusion(_)
            | SurfaceKind::BSpline(_)
            | SurfaceKind::ProceduralBlend(_)
            | SurfaceKind::BallPatch(_)
            | SurfaceKind::Cone(_)
            | SurfaceKind::CurveBounded(_)
            | SurfaceKind::Step(_)
            | SurfaceKind::OffsetSurface(_)
            | SurfaceKind::SrfInVolume(_) => {}
        }

        // If we're here, then analytic intersections were not found
        if need_nurb_intersection {
            base_global_surface_intersect_into(
                k,
                this,
                uv_domain,
                other,
                other_uv_domain,
                use_surface_edges,
                approx_tol_3d,
                ang_tol_rad,
                context,
                out,
            )?;
        }
        Ok(())
    }

    // ---- recognition ----------------------------------------------------------------

    /// The surface of revolution `test_surface` is, or the one a B-spline surface
    /// makes (`IsNurbSurfaceSurfOfRevolution`): a surface of revolution is copied;
    /// otherwise the B-spline surface must be rational and of degree 2 in at least one
    /// direction whose iso curves in the other direction are coaxial circular arcs on
    /// parallel planes starting and ending on common planes
    /// ([`super::test_for_iso_circles`] at `tolerance_scale * ANALYTIC_TOL_SCALE *
    /// SM_EFF_ZERO * (1 + |corner points|)`, constant-v circles first); the iso curve at
    /// the start of the other direction becomes the generator, which must be planar,
    /// non-degenerate and coplanar with the circles' axis. The new surface has the
    /// NURB domain of `test_surface`. `None` when it is not a surface of revolution.
    ///
    /// # Errors
    ///
    /// Those of the evaluations, the iso-circle tests, the iso curve and the generator
    /// queries.
    pub fn is_nurb_surface_surf_of_revolution(
        k: &Kernel,
        test_surface: &Surface,
        tolerance_scale: f64,
    ) -> Result<Option<Self>> {
        // low work - already a SmSurfOfRevolution
        if let SurfaceKind::SurfOfRevolution(s) = test_surface.kind() {
            return Ok(Some(s.copy()));
        }

        // no work - not a BSplineSurface
        if !test_surface.is_kind_of(B_SPLINE_SURFACE_TYPE)? {
            return Ok(None);
        }
        let plane_base;
        let tgt: &BSplineSurface = match test_surface.kind_with_nurb(k)? {
            SurfaceKind::BSpline(s) => s,
            // (an SmProceduralBlend is an SmBSplineSurface: its net is tested, its corner
            // points are the definition's, below)
            SurfaceKind::ProceduralBlend(pb) => pb.net(),
            // (the fork's SmBallPatch is an SmBSplineSurface: its net)
            SurfaceKind::BallPatch(bp) => bp.net(),
            // (an SmSurfOfExtrusion is an SmBSplineSurface: its NURB is tested)
            SurfaceKind::SurfOfExtrusion(s) => s.base(),
            SurfaceKind::Plane(p) => {
                plane_base = p.base_for_query();
                &plane_base
            }

            SurfaceKind::Cone(_)
            | SurfaceKind::Sphere(_)
            | SurfaceKind::Torus(_)
            | SurfaceKind::SurfOfRevolution(_)
            | SurfaceKind::CurveBounded(_)
            | SurfaceKind::Step(_)
            | SurfaceKind::OffsetSurface(_)
            | SurfaceKind::SrfInVolume(_) => return Ok(None),
        };
        // the corner points come from the virtual EvaluatePoint: a blend's definition
        let this =
            matches!(test_surface.kind(), SurfaceKind::ProceduralBlend(_)).then_some(test_surface);
        Self::is_nurb_surface_surf_of_revolution_base(k, tgt, tolerance_scale, this)
    }

    /// The recogniser of [`Self::is_nurb_surface_surf_of_revolution`] for the
    /// B-spline surface `tgt`.
    fn is_nurb_surface_surf_of_revolution_base(
        k: &Kernel,
        tgt: &BSplineSurface,
        tolerance_scale: f64,
        this: Option<&Surface>,
    ) -> Result<Option<Self>> {
        // no work - not a degree 2 rational surface in at least 1 direction
        let deg_u = tgt.degree(SurfParamType::U);
        let deg_v = tgt.degree(SurfParamType::V);
        if !tgt.is_rational() || (deg_u != 2 && deg_v != 2) {
            return Ok(None);
        }

        // evaluate min/max domain points (statuses ignored upstream; the points are read)
        let uv_domain = tgt.natural_uv_domain();
        let (min_pnt, max_pnt) = match this {
            Some(s) => (
                s.evaluate_point(k, uv_domain.min())?,
                s.evaluate_point(k, uv_domain.max())?,
            ),
            None => (
                tgt.evaluate_point(uv_domain.min())?,
                tgt.evaluate_point(uv_domain.max())?,
            ),
        };

        // scaled zero value
        let scaled_zero = tolerance_scale
            * ANALYTIC_TOL_SCALE
            * EFF_ZERO
            * (1.0 + min_pnt.max_dimension() + max_pnt.max_dimension());

        // made up AngTolRad value
        let ang_tol_rad = EFF_ZERO_SQRT * tolerance_scale;

        // test sequence of U direction (V Constant) isoCurves for circularity and
        // parallelism
        let mut circles_v = None;
        let mut is_revolution_no_swap_uv = false;
        if deg_u == 2 {
            let c =
                super::test_for_iso_circles(k, tgt, SurfParamType::V, scaled_zero, ang_tol_rad)?;
            is_revolution_no_swap_uv =
                c.found_circles && c.parallel_planes && c.coaxial_centers && c.planar_gen_curve;
            circles_v = Some(c);
        }

        // test sequence of V direction (U Constant) isoCurves
        let mut circles_u = None;
        let mut is_revolution_with_swap_uv = false;
        if !is_revolution_no_swap_uv && deg_v == 2 {
            let c =
                super::test_for_iso_circles(k, tgt, SurfParamType::U, scaled_zero, ang_tol_rad)?;
            is_revolution_with_swap_uv =
                c.found_circles && c.parallel_planes && c.coaxial_centers && c.planar_gen_curve;
            circles_u = Some(c);
        }

        // no work - no sweep direction
        if !is_revolution_with_swap_uv && !is_revolution_no_swap_uv {
            return Ok(None);
        }

        // Now that the surface is a revolution of some generating curve
        // Let GenCurve = iso-curve from the 'other' parameter
        let (gen_dir, swap_uv, param, circles) = if is_revolution_no_swap_uv {
            // constant V isoParamCurves are circles
            (SurfParamType::U, false, uv_domain.min().x, circles_v)
        } else {
            // constant U isoParamCurves are circles
            (SurfParamType::V, true, uv_domain.min().y, circles_u)
        };
        let Some(circles) = circles else {
            return Ok(None);
        };
        let (Some(ref_frame), Some(angles)) = (circles.reference_frame, circles.angles) else {
            return Ok(None);
        };
        let (min_ang_deg, max_ang_deg) = (angles.min(), angles.max());
        let iso_crv = tgt
            .create_iso_parametric_curve(k, gen_dir, param, IsoCurveOptions::default())?
            .curve;

        // no work - GenCurve is degenerate
        if iso_crv.is_degenerate(k, scaled_zero, None)? {
            return Ok(None);
        }

        // Verify GenCurve is planar and coplanar with refFrame ZAxis.
        let iso_curve = Curve::from(iso_crv);
        let linear_tol =
            EFF_ZERO * (1.0 + crate::math::max2(min_pnt.max_dimension(), max_pnt.max_dimension()));
        let planar = iso_curve.is_planar(k, scaled_zero)?;
        let linear = iso_curve.is_linear(k, linear_tol, false)?;
        let is_linear = linear.linear;

        // verify that plane containing genCurve also contains refFrame Z axis
        let origin_point_dist = (ref_frame.origin() - planar.point).dot(planar.normal).abs();
        let frame_plane_ortho = planar.normal.dot(ref_frame.z_axis()).abs();
        let frame_line_co_planar = if is_linear {
            (ref_frame.origin() - planar.point)
                .dot(ref_frame.z_axis().cross(linear.line_tangent))
                .abs()
        } else {
            1.0
        };
        if !is_linear && origin_point_dist >= scaled_zero {
            return Ok(None);
        }
        if (is_linear || frame_plane_ortho >= scaled_zero)
            && (!is_linear || frame_line_co_planar >= scaled_zero)
        {
            return Ok(None);
        }

        // make SurfOfRevolution
        let anal_ivl = gen_step_interval(&iso_curve)?;
        let anal_uv_domain =
            Extent2d::from_bounds(min_ang_deg, anal_ivl.min(), max_ang_deg, anal_ivl.max());
        let mut surf = Self::new(
            k,
            iso_curve,
            ref_frame.origin(),
            ref_frame.x_axis(),
            ref_frame.y_axis(),
            anal_uv_domain,
            swap_uv,
        )?;

        // reparameterize the NURB so that AnalyticSurface->NurbDomain ==
        // InputSurface->NurbDomain (status ignored)
        ignore_status(surf.reparameterize(k, &tgt.natural_uv_domain()))?;
        Ok(Some(surf))
    }
}

/// Not upstream: `-1` where the generator `gen` lies behind the axis through `origin`, somewhere
/// past it on the side `-x` points to (by more than `EFF_ZERO` of its size) and nowhere past it on
/// the side `x` points to; `1` otherwise: ahead of the axis, on both sides of it, or on it. Read
/// from the whole generator, not from points of it, in two steps ([`side_from_controls`]):
///
/// - its NURB's control points, at any degree: with positive weights the generator lies within
///   their extent along `x`. None past the axis on the `-x` side gives `1`; none past it on the
///   `x` side, and one past it on the `-x` side, gives `-1`.
/// - only for control points on both sides, each Bezier span's range from
///   [`bezier_scalar_range`], an outer bound within a quarter of that zero of a value the span
///   takes. A generator whose range comes within a quarter of the zero of either limit is read
///   as the bound says, so one that only grazes the axis there may read as touching it.
///
/// A line or conic without its NURB has it made for this ([`gen_ensure_nurb`]).
///
/// Where neither step can answer, the side is `1`, as the offset took it before it read the side:
/// a generator kind not derived from `SmBSplineCurve` (which the offset then refuses, as it did),
/// a NURB that cannot be made, a weight that is not positive, a number that is not finite, a
/// degree or a count of controls past what the ranges take, their work or depth run out. So a
/// generator the offset built on before is never refused here; one of those whose control points
/// lie on both sides of the axis while the generator lies behind it keeps that side. Only the
/// errors the kernel passes up from every fallback ([`native_failure`]: a cancelled run, spent
/// fuel, an unported path) are passed on.
///
/// # Errors
///
/// Those [`native_failure`] passes on, from making the generator's NURB.
pub(crate) fn generator_side(k: &Kernel, gen: &Curve, origin: Point3, x: Point3) -> Result<f64> {
    Ok(native_failure(side_from_controls(k, gen, origin, x))?
        .flatten()
        .unwrap_or(1.0))
}

/// The side [`generator_side`] reads: `Some` where the control points or the spans' ranges
/// answer, `None` where the weights or numbers do not let the control points bound the
/// generator; an error where a step refuses.
fn side_from_controls(k: &Kernel, gen: &Curve, origin: Point3, x: Point3) -> Result<Option<f64>> {
    let made;
    let gen = if gen_base(gen)?.nurb_ref().is_ok() {
        gen
    } else {
        let mut own = gen.clone();
        gen_ensure_nurb(k, &mut own)?;
        made = own;
        &made
    };
    let base = gen_base(gen)?;
    let (points, weights) = base.control_polygon()?;
    let nurb = base.nurb_ref()?;
    let along: Vec<f64> = points.iter().map(|p| (*p - origin).dot(x)).collect();
    if along.iter().any(|a| !a.is_finite()) || weights.iter().any(|w| !w.is_finite() || *w <= 0.0) {
        return Ok(None);
    }
    let size = points.iter().fold(0.0_f64, |m, p| m.max(p.max_dimension()));
    let zero = EFF_ZERO * (1.0 + size);
    let lo = along.iter().copied().fold(f64::INFINITY, f64::min);
    let hi = along.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    if lo >= -zero {
        return Ok(Some(1.0));
    }
    if hi <= zero {
        return Ok(Some(-1.0));
    }
    let along: Vec<Vec2> = along.into_iter().map(|a| Vec2::new(a, 0.0)).collect();
    let controls = homogeneous_controls(&along, &weights)?;
    let spans = bezier_spans(nurb.degree(), nurb.knots(), &controls)?;
    // the work [`linear_image`](crate::curve::fit_projection::linear_image) allows its spans
    let mut work = (64 * spans.len() + 4096) * (nurb.degree() + 1).pow(2);
    let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
    for span in &spans {
        let [a, b] = bezier_scalar_range(span, zero / 4.0, &mut work)?;
        lo = lo.min(a);
        hi = hi.max(b);
    }
    Ok(Some(if lo < -zero && hi <= zero { -1.0 } else { 1.0 }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::vector3d::Vec3;
    use crate::nurbs::b_spline_curve::BSplineCurve;
    use crate::nurbs::crv_basic::Curve as NurbCurve;
    use crate::nurbs::math::{CPoint, NOW};

    /// The end points of the offset surface's generator.
    fn end_points(k: &Kernel, offset: &SurfOfRevolution) -> [Point3; 2] {
        let gen = offset.gen().unwrap();
        let ivl = gen.natural_interval();
        [ivl.min(), ivl.max()].map(|t| gen.evaluate_point(k, t).unwrap())
    }

    /// #42739: [`SurfOfRevolution::generator_behind_axis`] read towards +x on surfaces about +z
    /// whose generators, in the x-z plane, are (i) the cubic Bézier (1, 0, 0), (-1, 0, 1),
    /// (-1, 0, 2), (1, 0, 3), whose x is 1 - 6t(1 - t), crossing the axis at
    /// t(1 - t) = 1/6, t = (1 ± 1/sqrt(3))/2, behind it between; (ii) the line (-1, 0, 0) to
    /// (-2, 0, 3), behind it all along, with no crossing: the whole interval; (iii) the line
    /// (1, 0, 0) to (2, 0, 3), in front all along: nothing; (iv) the line (0, 0, 0) to (2, 0, 3),
    /// a pole at its start and in front after it: nothing, the end on the axis no crossing.
    #[test]
    fn issue_42739_generator_behind_axis_reads_each_side_of_the_axis() {
        let k = Kernel::default();
        let surface = |points: &[[f64; 3]]| {
            let degree = points.len() - 1;
            let mut knots = vec![0.0; degree + 1];
            knots.extend(vec![1.0; degree + 1]);
            let gen = Curve::from(BSplineCurve::from_nurb(
                NurbCurve::new(
                    points
                        .iter()
                        .map(|p| CPoint::new(p[0], p[1], p[2], NOW))
                        .collect(),
                    degree,
                    knots,
                )
                .unwrap(),
                3,
                false,
            ));
            let mut s = SurfOfRevolution::new(
                &k,
                gen,
                Vec3::new(0.0, 0.0, 0.0),
                Vec3::new(1.0, 0.0, 0.0),
                Vec3::new(0.0, 1.0, 0.0),
                Extent2d::from_bounds(0.0, 0.0, 360.0, 1.0),
                false,
            )
            .unwrap();
            s.make_nurb(&k).unwrap();
            s
        };
        let behind = |points: &[[f64; 3]]| -> Vec<(f64, f64)> {
            surface(points)
                .generator_behind_axis(&k, Vec3::new(1.0, 0.0, 0.0), 1e-9)
                .unwrap()
                .iter()
                .map(|e| (e.min(), e.max()))
                .collect()
        };
        let root = 0.5 * (1.0 - 1.0 / 3.0_f64.sqrt());
        let twice = behind(&[
            [1.0, 0.0, 0.0],
            [-1.0, 0.0, 1.0],
            [-1.0, 0.0, 2.0],
            [1.0, 0.0, 3.0],
        ]);
        assert_eq!(twice.len(), 1, "{twice:?}");
        assert!(
            (twice[0].0 - root).abs() < 1e-7 && (twice[0].1 - (1.0 - root)).abs() < 1e-7,
            "{twice:?}"
        );
        assert_eq!(
            behind(&[[-1.0, 0.0, 0.0], [-2.0, 0.0, 3.0]]),
            vec![(0.0, 1.0)]
        );
        assert!(behind(&[[1.0, 0.0, 0.0], [2.0, 0.0, 3.0]]).is_empty());
        assert!(behind(&[[0.0, 0.0, 0.0], [2.0, 0.0, 3.0]]).is_empty());
    }

    /// #42739: [`SurfOfRevolution::sweeps_as`]: the offset
    /// [`SurfOfRevolution::create_offset_surface`] makes of a barrel (the cubic Bézier
    /// (5, 0, 0), (7, 0, 1), (7, 0, 2), (5, 0, 3) about +z) sweeps as the barrel, and so does
    /// the barrel itself; the same barrel with its frame turned a quarter about the axis (its
    /// generator on the y-z plane), about an axis 0.01 off, or about the axis pointing down (its
    /// frame's y reversed) does not.
    #[test]
    fn issue_42739_a_revolution_sweeps_as_another_only_from_its_axis_and_half_plane() {
        let k = Kernel::default();
        let barrel = |origin: Vec3, x: Vec3, y: Vec3| {
            let points: Vec<CPoint> = [5.0, 7.0, 7.0, 5.0]
                .into_iter()
                .zip([0.0, 1.0, 2.0, 3.0])
                .map(|(r, z)| {
                    let p = origin + x * r + x.cross(y) * z;
                    CPoint::new(p.x, p.y, p.z, NOW)
                })
                .collect();
            let gen = Curve::from(BSplineCurve::from_nurb(
                NurbCurve::new(points, 3, vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0]).unwrap(),
                3,
                false,
            ));
            let mut s = SurfOfRevolution::new(
                &k,
                gen,
                origin,
                x,
                y,
                Extent2d::from_bounds(0.0, 0.0, 360.0, 1.0),
                false,
            )
            .unwrap();
            s.make_nurb(&k).unwrap();
            s
        };
        let (o, x, y) = (
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
        );
        let source = barrel(o, x, y);
        let tol = 1e-6;
        let offset = source.create_offset_surface(&k, -1.0, tol).unwrap();
        assert!(offset.sweeps_as(&k, &source, tol).unwrap());
        assert!(source.sweeps_as(&k, &source, tol).unwrap());
        let turned = barrel(o, y, x * -1.0);
        assert!(turned.planar_generator());
        assert!(!turned.sweeps_as(&k, &source, tol).unwrap());
        let off_axis = barrel(Vec3::new(0.01, 0.0, 0.0), x, y);
        assert!(!off_axis.sweeps_as(&k, &source, tol).unwrap());
        let down = barrel(o, x, y * -1.0);
        assert!(!down.sweeps_as(&k, &source, tol).unwrap());
    }

    /// tangency-labs/solidcore#973: a surface of revolution about +z through the origin
    /// whose generator (in the x-z plane, from the axis at z = -1 out to (4, 0, -5)) lies
    /// below the frame's origin. Offset to one side, the generator crosses the axis below
    /// the origin too: upstream's axis segment, which runs from the origin along +z only,
    /// misses the crossing, and the offset generator is left reaching past the axis (a
    /// negative radius). The axis segment spans the offset on both sides of the origin, so
    /// it is cut at the axis (WR-343).
    #[test]
    fn issue_973_offset_cut_at_axis_below_origin() {
        let gen = Curve::from(BSplineCurve::from_nurb(
            NurbCurve::new(
                vec![
                    CPoint::new(0.0, 0.0, -1.0, NOW),
                    CPoint::new(4.0, 0.0, -5.0, NOW),
                ],
                1,
                vec![0.0, 0.0, 1.0, 1.0],
            )
            .unwrap(),
            3,
            false,
        ));
        let k = Kernel::default();
        let mut surface = SurfOfRevolution::new(
            &k,
            gen,
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            Extent2d::from_bounds(0.0, 0.0, 360.0, 1.0),
            false,
        )
        .unwrap();
        surface.make_nurb(&k).unwrap();
        // the generator (0, 0, -1)-(4, 0, -5) moved by 1 along (1, 0, 1)/sqrt(2) either
        // way: the one moved towards -x crosses the axis at z = -1 - sqrt(2) and is cut
        // there, its end on the axis (upstream keeps it reaching to x = -1/sqrt(2))
        let h = std::f64::consts::FRAC_1_SQRT_2;
        let ends: Vec<Point3> = [1.0, -1.0]
            .into_iter()
            .flat_map(|d| end_points(&k, &surface.create_offset_surface(&k, d, 1e-6).unwrap()))
            .collect();
        let want = [
            Vec3::new(h, 0.0, -1.0 + h),
            Vec3::new(4.0 + h, 0.0, -5.0 + h),
            Vec3::new(0.0, 0.0, -1.0 - 2.0 * h),
            Vec3::new(4.0 - h, 0.0, -5.0 - h),
        ];
        assert_eq!(ends.len(), 4);
        for w in want {
            assert!(
                ends.iter().any(|e| e.distance(w) <= 1e-6),
                "{w:?} is no end of {ends:?}"
            );
        }
    }

    /// solidcraft#28696: a generator from the axis back to the axis, the quadratic Bézier
    /// (0, 0, 0), (4, 0, 0), (0, 0, 8) in the x-z plane about +z: it leaves the axis square
    /// to it (a smooth pole, curvature radius 4 there) and comes back to it at a sharp tip
    /// whose tangent (-4, 0, 8) makes the half angle a with sin(a) = 1/sqrt(5). Offset by 1
    /// away from the axis it runs from (0, 0, -1) to the tip moved along (2, 0, 1)/sqrt(5)
    /// and meets the axis once, at its start. Offset by 1 towards it, it starts on the axis
    /// at (0, 0, 1) and crosses it again short of the tip, where it is cut: past it the
    /// offset ran on to the tip moved along -(2, 0, 1)/sqrt(5), a negative radius, which
    /// swept a surface folded through the axis (one crossing besides the end's was not cut).
    /// The crossing: c(t) = (8t(1 - t), 0, 8t^2), c'(t) = (8 - 16t, 0, 16t), and the offset
    /// c + n with n = (-16t, 0, 8 - 16t)/|c'| has radius 0 where |c'| (1 - t) = 2, at
    /// t = 0.86728... (the root in (1/2, 1), by bisection), z = 8t^2 + (8 - 16t)/|c'|
    /// = 5.62746..., short of 8 - sqrt(5), where the straight cone of the tip's tangent
    /// would meet it.
    #[test]
    fn issue_28696_offset_from_axis_to_axis_cut_at_second_crossing() {
        let gen = Curve::from(BSplineCurve::from_nurb(
            NurbCurve::new(
                vec![
                    CPoint::new(0.0, 0.0, 0.0, NOW),
                    CPoint::new(4.0, 0.0, 0.0, NOW),
                    CPoint::new(0.0, 0.0, 8.0, NOW),
                ],
                2,
                vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            )
            .unwrap(),
            3,
            false,
        ));
        let k = Kernel::default();
        let mut surface = SurfOfRevolution::new(
            &k,
            gen,
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            Extent2d::from_bounds(0.0, 0.0, 360.0, 1.0),
            false,
        )
        .unwrap();
        surface.make_nurb(&k).unwrap();
        let s = 5.0_f64.sqrt();
        let speed = |t: f64| {
            let (a, b) = (8.0 - 16.0 * t, 16.0 * t);
            (a * a + b * b).sqrt()
        };
        let (mut lo, mut hi) = (0.5_f64, 1.0_f64);
        for _ in 0..200 {
            let mid = 0.5 * (lo + hi);
            if speed(mid) * (1.0 - mid) > 2.0 {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        let t = 0.5 * (lo + hi);
        let crossing = 8.0 * t * t + (8.0 - 16.0 * t) / speed(t);
        let ends: Vec<Point3> = [1.0, -1.0]
            .into_iter()
            .flat_map(|d| end_points(&k, &surface.create_offset_surface(&k, d, 1e-6).unwrap()))
            .collect();
        let want = [
            Vec3::new(0.0, 0.0, -1.0),
            Vec3::new(2.0 / s, 0.0, 8.0 + 1.0 / s),
            Vec3::new(0.0, 0.0, 1.0),
            Vec3::new(0.0, 0.0, crossing),
        ];
        assert_eq!(ends.len(), 4);
        for w in want {
            assert!(
                ends.iter().any(|e| e.distance(w) <= 1e-6),
                "{w:?} is no end of {ends:?}"
            );
        }
        // cut at its one crossing besides the end's: nothing is left past the axis
        for d in [1.0, -1.0] {
            assert!(surface.offset_past_axis(&k, d, 1e-6).unwrap().is_empty());
        }
    }

    /// solidcraft#42739: an hourglass, the cubic Bézier x = (1, c, c, 1), z = (0, 4/3, 8/3, 4)
    /// in the x-z plane about +z, with c = (0.0035 - 1/4) / (3/4) so that its neck at t = 1/2
    /// is 0.0035 from the axis. Offset by 0.1 towards the axis (-0.1: +0.1 moves it away, as
    /// in the test above), it crosses the axis twice, above and below the neck, and the
    /// stretch between the crossings lies past the axis with one stretch on the generator's
    /// side on each end of it. One surface cannot hold those two apart, so nothing is cut,
    /// and the stretch past the axis is reported: on the generator, between the parameters
    /// where c(t) - 0.1 z'(t) / |c'(t)| = 0 (the offset's radius), found by bisection on
    /// [0, 1/2] and [1/2, 1], 0.34791... and 0.65209... (symmetric about 1/2). Offset away
    /// from the axis it never reaches the axis, and nothing is reported.
    #[test]
    fn issue_42739_offset_past_axis_between_two_crossings() {
        let c = (0.0035 - 0.25) / 0.75;
        let gen = Curve::from(BSplineCurve::from_nurb(
            NurbCurve::new(
                vec![
                    CPoint::new(1.0, 0.0, 0.0, NOW),
                    CPoint::new(c, 0.0, 4.0 / 3.0, NOW),
                    CPoint::new(c, 0.0, 8.0 / 3.0, NOW),
                    CPoint::new(1.0, 0.0, 4.0, NOW),
                ],
                3,
                vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
            )
            .unwrap(),
            3,
            false,
        ));
        let k = Kernel::default();
        let mut surface = SurfOfRevolution::new(
            &k,
            gen,
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            Extent2d::from_bounds(0.0, 0.0, 360.0, 1.0),
            false,
        )
        .unwrap();
        surface.make_nurb(&k).unwrap();
        // the offset's radius at t: x(t) - 0.1 z'(t) / |c'(t)|
        let radius = |t: f64| {
            let u = 1.0 - t;
            let x = u * u * u + 3.0 * c * t * u + t * t * t;
            let dx = 3.0 * (c - 1.0) * (u * u - t * t);
            let dz = 4.0;
            x - 0.1 * dz / (dx * dx + dz * dz).sqrt()
        };
        let root = |mut out: f64, mut past: f64| {
            for _ in 0..200 {
                let mid = 0.5 * (out + past);
                if radius(mid) > 0.0 {
                    out = mid;
                } else {
                    past = mid;
                }
            }
            0.5 * (out + past)
        };
        let want = [root(0.0, 0.5), root(1.0, 0.5)];
        assert!(radius(0.5) < 0.0 && (want[0] - 0.34791).abs() < 1e-5);
        assert!(surface.offset_past_axis(&k, 0.1, 1e-6).unwrap().is_empty());
        let past = surface.offset_past_axis(&k, -0.1, 1e-6).unwrap();
        assert_eq!(past.len(), 1, "{past:?}");
        let got = [past[0].min(), past[0].max()];
        for (g, w) in got.into_iter().zip(want) {
            assert!((g - w).abs() <= 1e-5, "{got:?} against {want:?}");
        }
        // an end whose nearest point of the generator is not at the offset distance gives the
        // whole generator, so that every face of the surface is refused
        let whole = Extent1d::from_min_max(0.0, 1.0);
        let ends = |d: f64| [(0.35, 0.1), (0.65, d)];
        let kept = stretch_on_generator(whole, ends(0.1 + 1e-5), 0.1, 1e-4);
        assert_eq!([kept.min(), kept.max()], [0.35, 0.65]);
        for d in [0.05, 0.2] {
            let kept = stretch_on_generator(whole, ends(d), 0.1, 1e-4);
            assert_eq!([kept.min(), kept.max()], [0.0, 1.0], "{d}");
        }
    }

    /// The hourglass of [`issue_42739_offset_past_axis_between_two_crossings`], its generator's
    /// knots moved to `[t0, t0 + span]`.
    fn hourglass(k: &Kernel, t0: f64, span: f64) -> SurfOfRevolution {
        let c = (0.0035 - 0.25) / 0.75;
        let gen = Curve::from(BSplineCurve::from_nurb(
            NurbCurve::new(
                vec![
                    CPoint::new(1.0, 0.0, 0.0, NOW),
                    CPoint::new(c, 0.0, 4.0 / 3.0, NOW),
                    CPoint::new(c, 0.0, 8.0 / 3.0, NOW),
                    CPoint::new(1.0, 0.0, 4.0, NOW),
                ],
                3,
                [[t0; 4], [t0 + span; 4]].concat(),
            )
            .unwrap(),
            3,
            false,
        ));
        let mut surface = SurfOfRevolution::new(
            k,
            gen,
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            Extent2d::from_bounds(0.0, t0, 360.0, t0 + span),
            false,
        )
        .unwrap();
        surface.make_nurb(k).unwrap();
        surface
    }

    /// solidcraft#42739: the stretch past the axis is given in the generator's STEP parameters,
    /// the parameters a face's stretch of it is read in, also for a generator that is not a
    /// B-spline. An hourglass whose wall is the half ellipse (1.0035 - cos a, 0, 2 + 2 sin a), a
    /// in [-90, 90] degrees (the ellipse's STEP parameter), about +z: its neck at a = 0 is 0.0035
    /// from the axis. Offset by 0.1 towards the axis it crosses the axis twice, and the stretch
    /// between lies past it, at the angles where 1.0035 - cos a - 0.2 cos a / sqrt(4 cos^2 a +
    /// sin^2 a) = 0 (the offset's radius), found by bisection: [-a0, a0] degrees. Offset away from
    /// the axis it never reaches it.
    #[test]
    fn issue_42739_offset_past_axis_of_an_ellipse_in_its_step_parameters() {
        use crate::curve::ellipse::{Ellipse, EllipseOptions};
        let k = Kernel::default();
        let gen = Curve::from(
            Ellipse::new(
                &k,
                Point3::new(1.0035, 0.0, 2.0),
                Vec3::new(-1.0, 0.0, 0.0),
                Vec3::new(0.0, 0.0, 1.0),
                Extent1d::from_min_max(-90.0, 90.0),
                1.0,
                2.0,
                &EllipseOptions::default(),
            )
            .unwrap(),
        );
        let mut surface = SurfOfRevolution::new(
            &k,
            gen,
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            Extent2d::from_bounds(0.0, -90.0, 360.0, 90.0),
            false,
        )
        .unwrap();
        surface.make_nurb(&k).unwrap();
        let radius = |a: f64| {
            let (s, c) = crate::math::det::sin_cos(a.to_radians());
            1.0035 - c - 0.2 * c / (4.0 * c * c + s * s).sqrt()
        };
        let (mut past_it, mut out) = (0.0_f64, 90.0_f64);
        for _ in 0..200 {
            let mid = 0.5 * (past_it + out);
            if radius(mid) < 0.0 {
                past_it = mid;
            } else {
                out = mid;
            }
        }
        let a0 = 0.5 * (past_it + out);
        assert!(radius(0.0) < 0.0 && a0 > 10.0 && a0 < 30.0, "{a0}");
        assert!(surface.offset_past_axis(&k, 0.1, 1e-6).unwrap().is_empty());
        let past = surface.offset_past_axis(&k, -0.1, 1e-6).unwrap();
        assert_eq!(past.len(), 1, "{past:?}");
        let got = [past[0].min(), past[0].max()];
        for (g, w) in got.into_iter().zip([-a0, a0]) {
            assert!((g - w).abs() <= 1e-3, "{got:?} against [{}, {a0}]", -a0);
        }
    }

    /// solidcraft#42739: the generator's points nearest the offset's ends are found with large
    /// parameters: the hourglass with its generator's knots at [1e9, 1e9 + 1], where a step of
    /// the parameter is 1.2e-7 of the interval. The stretch past the axis is the same fraction of
    /// the interval as at [0, 1]: [0.34791, 0.65209] within 1e-5.
    #[test]
    fn issue_42739_offset_past_axis_with_large_parameters() {
        let k = Kernel::default();
        let (t0, span) = (1e9, 1.0);
        let past = hourglass(&k, t0, span)
            .offset_past_axis(&k, -0.1, 1e-6)
            .unwrap();
        assert_eq!(past.len(), 1, "{past:?}");
        let got = [(past[0].min() - t0) / span, (past[0].max() - t0) / span];
        for (g, w) in got.into_iter().zip([0.347_911_15, 0.652_088_85]) {
            assert!((g - w).abs() <= 1e-5, "{got:?}");
        }
    }

    /// The inversion's miss of its generator is its cause, a point not on the generator.
    /// Another failure the inversion reports with the same status is no miss.
    #[test]
    fn off_generator_is_the_inversions_generator_miss() {
        let miss = |op| SolidError::surface(op, SurfaceFailure::PointNotOnGenerator);
        assert!(is_off_generator(&miss(OP_STEP_INV)));
        assert!(!is_off_generator(&miss(OP_ADJUST)));
        assert!(!is_off_generator(&SolidError::surface(
            OP_STEP_INV,
            SurfaceFailure::PointOnAxis
        )));
    }
}
