//! Approximation of any surface by a B-spline surface within a tolerance
//! (`ApproximateSurface`): piecewise cubic Bezier patches from the surface's corner
//! data, split until every patch is close enough, then knots removed again.
//!
//! Upstream: `source/SMLib/src/SmSurface.cpp`, `source/SMLib/inc/SmSurface.h`,
//! `source/SMLib/src/SmBSplineSurfaceNLib.cpp`, `source/SMLib/inc/SmBSplineSurface.h`,
//! `source/SMLib/inc/SmCubicBezierSurface.h`, `source/SMLib/inc/SmOffsetSurface.h`,
//! `source/SMLib/inc/SmCurveBoundedSurface.h`, `source/SMLib/inc/SmSTEPSurface.h`,
//! `source/SMLib/inc/SmSrfInVolume.h`.
//!
//! | Rust                                    | Upstream                                     |
//! |-----------------------------------------|----------------------------------------------|
//! | [`Surface::approximate_surface`], [`ApproximatedSurface`] | `SmSurface::ApproximateSurface` |
//! | [`Surface::approximate_surface_ignoring_status`] | the same, for a caller that ignores its status |
//! | [`Surface::compute_cubic_bezier_approx`] | `SmSurface::ComputeCubicBezierApprox`       |
//! | [`CubicBezierSurface`]                  | `SmCubicBezierSurface` (its points only)     |
//! | `root_surface` (private)                | `GetRootSurface` (virtual)                   |
//! | [`BSplineSurface::degree_elevate`]      | `SmBSplineSurface::DegreeElevate`            |
//! | [`BSplineSurface::insert_knots`]        | `SmBSplineSurface::InsertKnots` (NLib form)  |
//! | [`BSplineSurface::insert_one_knot`]     | `SmBSplineSurface::InsertOneKnot`            |
//! | [`BSplineSurface::remove_knots`]        | `SmBSplineSurface::RemoveKnots`              |
//!
//! None of these is in the port's unit call graph: they are listed in
//! the port's unused-function list (no upstream test or `SM_API` entry point
//! reaches them; `SmBrepData`'s `bWriteAsBSplines` writer and the graphics output call
//! `ApproximateSurface`).
//!
//! Deviations:
//! - **Outputs.** `rpNewBSplineSurface` and `dAchievedTol` are the fields of
//!   [`ApproximatedSurface`]. The new surface is a [`Surface`]: with
//!   `bJustCopyBSplines` the copy of a plane, cone, sphere, torus or swept surface is
//!   that kind (upstream returns it through an `SmBSplineSurface*`); otherwise it is
//!   always a B-spline. [`Surface::approximate_surface`] returns the status as `Err`
//!   (the achieved tolerance is then lost); a caller that ignores the status, as every
//!   upstream caller does, uses [`Surface::approximate_surface_ignoring_status`].
//! - **Patch index check.** When a starter surface's knots are not all of full
//!   multiplicity, a patch's control points lie outside the net; upstream signals
//!   `SM_ERR` but returns `SM_SUCCESS` without surface. Here the starter's inner knots
//!   are raised to full multiplicity before each round of patches (WR-573, the fork's
//!   tangency-labs/smlib@eae96cb), and an overrun is `SM_ERR`.
//! - **Accepted pass.** Upstream accepts a pass of patches when its last row (or
//!   column) is within the tolerance (`bFailed` starts over with every row), and
//!   returns success with an achieved tolerance above the requested one. Here a pass
//!   with any row outside the tolerance is subdivided further, and the search fails
//!   (`SM_ERR`) when the last subdivision is still outside it (WR-726, #2507).
//! - **Corner sides.** Upstream evaluates all four corners of a patch on `NL_LEFT`, the span
//!   that starts at the parameter, so a patch that ends on a knot line takes the point and
//!   the derivatives past it. Where those jump across the line, by `step` and by `turn` per
//!   width of the patch, the patch is `(t³ + 3 t² (1 - t)) step - t² (1 - t) turn` off at
//!   `t`: the second part halves with the patch, the first never does. A smooth patch's
//!   distance falls to a sixteenth. As the passes divide the two directions in turn, every
//!   halving across the line comes with one of each span along it that is still off, and a
//!   wall can take a million patches and minutes, or divide to the last pass and be refused.
//!   So both jumps are read at the quarters of each span along a knot line before the first
//!   pass (`needs_own_sides`). Where the step alone is above the tolerance and no halving the
//!   passes can make lets the turn make up for it, or the halvings the jumps take come to more
//!   than `MAX_PATCHES`, each corner is
//!   evaluated on the patch's own side (`NL_LEFT` at its lower end, `NL_RIGHT` at its
//!   upper), an offset surface with its base on those sides
//!   ([`Surface::evaluate_on_sides_into`]), and the patches are joined as follows. Elsewhere
//!   the fit is upstream's, also where the turn alone keeps it above the tolerance to the last
//!   pass: read on its own sides the net keeps part of that turn as a kink, and of 188 walls made
//!   from such nets 50 had a gap there, 0.0001 to 0.013 mm (#42947). The patch's own distance
//!   from a smooth surface is not in this estimate: it can make up for a jump, or add to it.
//! - **Joints.** Two patches that meet on a knot line share the control points on it, and
//!   upstream keeps the ones written last, so its net lies on the side past the knot. Read
//!   on their own sides the patches are joined midway: a corner at the centre of the
//!   smallest ball that holds what the patches round it give
//!   ([`cad_geom::simple_shape::enclosing_ball`]), the two points between at the mean. Where
//!   the surface steps across the line no continuous surface is nearer to both sides. Every
//!   point read (the corners, and on a line where the root has a knot of full multiplicity
//!   the eighths between) is at most twice the tolerance from each side, what upstream's
//!   passes and its knot removal add up to, or the fit is refused with the place and the
//!   distance ([`SurfaceFailure::StepAtJoint`]), at once: no subdivision changes a step. The
//!   accepted net is read there before the removal, which gets what that leaves of twice the
//!   tolerance (the tolerance at most), and after it. These are samples, no bound between
//!   them. `dAchievedTol` of a returned fit is upstream's (the last pass's largest sample)
//!   or, where more, the largest of these readings, so it can be above the tolerance.
//!   At a step the two sides' tangent planes differ by the turn that makes it, a kink that a
//!   later offset of the net can refuse as a crease. At a patch corner on such a line a kink
//!   within `SM_ANG_TOL_RAD` (more is a crease and stays) is turned out, half on each side,
//!   about the line's direction there (`half_kink`). That moves the patch by 4/27 of its
//!   length times half the kink at most, which the samples read with the rest. Between the
//!   corners a rest of the kink is left where the turn changes along the patch edge, and at a
//!   pole, where a corner has no direction across the line, all of it.
//! - **Points that are no numbers.** A patch with a control point that is not finite, or a
//!   side of a joint that is not, is refused
//!   ([`SurfaceFailure::ApproximationPointNotFinite`]); upstream writes the point into the net
//!   (no sample is above a tolerance by a distance that is no number).
//! - **Last pass.** Upstream inserts the knots of the last pass too, and then returns
//!   without looking at the net they make; here the last pass inserts none.
//! - **Root surface.** `GetRootSurface` of an offset, curve bounded surface or surface
//!   in a volume follows its base; the chain is walked in a loop bounded by
//!   [`MAX_GEOMETRY_NESTING`] (`InvalidInput` beyond). The root of a plane, cone,
//!   sphere, torus or swept surface is its `SmBSplineSurface` part, its NURB made as
//!   `GetDegree` and the copy constructor make it (`GetOrCreateGwNurbPointer`).
//! - **Degree elevation below the degree.** [`BSplineSurface::degree_elevate`] returns
//!   `InvalidInput` for a new degree below the current one, where upstream passes the
//!   negative increment on to `N_SrfElevateDegree` (`ApproximateSurface` only elevates
//!   degrees below 3, so it never asks for that).
//! - **Subdivision rounds.** `2 * lSubdivisionLevel + 1` wraps around in upstream's
//!   `ULONG`; the port returns `InvalidInput` when it overflows `usize`.
//! - **Starter construction.** A failed `CreateCanonical` of the single-patch starter
//!   (a degenerate natural domain) is returned; upstream dereferences the `NULL`
//!   surface it leaves.
//! - **Ignored statuses.** As upstream: `Copy`, `GetKnots`, `GetControlPoint`,
//!   `SetControlPoint`, `DegreeElevate` and `RemoveKnots` (a failed elevation or
//!   removal leaves the surface unchanged); an unported dependency still stops the
//!   port.
//! - **Rational point writes.** Only the first write of a round converts missing
//!   weights across the net. Every patch point is written at weight one.
//! - **Memory and contexts.** `SmContext`, `SmNLibStackHandler` and `NL_STACKS` are
//!   dropped; the debug dumps and drawing (`SM_DEBUG_CODE`) are omitted.

use std::borrow::Cow;

use cad_geom::vector::max_dimension;

use crate::error::surface::SurfaceFailure;
use crate::error::{Result, SolidError};
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::geom::tol::ANG_TOL_RAD;
use crate::geom::vector2d::Point2;
use crate::geom::vector3d::{Point3, Vec3};
use crate::kernel::Kernel;
use crate::math::det::exp2;
use crate::nurbs::b_spline_curve::{ControlPointForm, KnotType};
use crate::nurbs::b_spline_surface::{
    BSplineSurface, BSplineSurfaceForm, CanonicalSurfaceData, SurfParamType,
};
use crate::nurbs::b_spline_surface_n_lib::p2::EvaluateFlags;
use crate::nurbs::knots::Side;
use crate::nurbs::srf_basic::Direction;
use crate::nurbs::srf_tool::p1::{insert_knot, insert_knots};
use crate::nurbs::srf_tool::p2::elevate_degree;
use crate::nurbs::srf_tool::p3::remove_all_knots;
use crate::nurbs::srf_tool::p4::remove_knots_constrained;

use super::p2::{Surface, SurfaceKind, B_SPLINE_SURFACE_TYPE, MAX_GEOMETRY_NESTING};

const OP_APPROX: &str = "surface::surface::approximate::approximate_surface";
const OP_ROOT: &str = "surface::surface::approximate::root_surface";
const OP_ELEVATE: &str = "surface::surface::approximate::degree_elevate";
const OP_INSERT: &str = "surface::surface::approximate::insert_knots";
const OP_INSERT_ONE: &str = "surface::surface::approximate::insert_one_knot";
const OP_REMOVE: &str = "surface::surface::approximate::remove_knots";

/// A bicubic Bezier patch (`SmCubicBezierSurface`): its 4x4 control points,
/// `points[v][u]` (`m_vP[v][u]`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CubicBezierSurface {
    /// `m_vP`: row `v`, column `u`.
    pub points: [[Point3; 4]; 4],
}

impl Default for CubicBezierSurface {
    fn default() -> Self {
        Self {
            points: [[Point3::ZERO; 4]; 4],
        }
    }
}

/// Where the surface's sides are farthest apart on the knot lines of one pass (the module's
/// notes, "Joints").
#[derive(Debug, Clone, Copy, Default)]
struct Joints {
    /// The radius of the smallest ball that holds the sides' points: what the nearest point
    /// to all of them is from the farthest, so what any continuous surface is from one of
    /// the surface's sides there at least. Half their distance for two sides.
    off: f64,
    /// The place's parameters.
    u: f64,
    v: f64,
}

impl Joints {
    /// The point nearest to all of `sides`, the surface's points at `uv` from each side of
    /// the knot lines through it (up to four), noting how far the farthest is from it: the
    /// centre of the smallest ball that holds them, and the first itself where all are the
    /// same.
    fn join(&mut self, sides: &[Point3], uv: Point2) -> Point3 {
        let first = sides.first().copied().unwrap_or(Point3::ZERO);
        if sides.iter().all(|side| *side == first) {
            return first;
        }
        let points: Vec<[f64; 3]> = sides.iter().map(|side| side.to_array()).collect();
        let Some((centre, off)) = cad_geom::simple_shape::enclosing_ball(&points) else {
            return first;
        };
        if off > self.off {
            (self.off, self.u, self.v) = (off, uv.x, uv.y);
        }
        Point3::from_array(centre)
    }
}

/// The parts a patch edge on a knot line is read in (the module's notes, "Joints").
const PARTS: u32 = 8;

/// Refuses points that are not all finite (the module's notes).
fn all_finite<'a>(points: impl IntoIterator<Item = &'a Point3>) -> Result<()> {
    let finite = |p: &Point3| p.x.is_finite() && p.y.is_finite() && p.z.is_finite();
    if points.into_iter().all(finite) {
        return Ok(());
    }
    Err(SolidError::surface(
        OP_APPROX,
        SurfaceFailure::ApproximationPointNotFinite,
    ))
}

/// The flags to read a point of a knot line (one of constant u when `along_v`) on the side
/// `across` it and the side `along` it.
fn on_sides(along_v: bool, across: Side, along: Side) -> EvaluateFlags {
    let (u_side, v_side) = if along_v {
        (across, along)
    } else {
        (along, across)
    };
    EvaluateFlags {
        u_side,
        v_side,
        only_upper_half: false,
        non_zero_tangents: false,
    }
}

/// The point midway between `a` and `b`: `a` itself where they are equal.
fn midway(a: Point3, b: Point3) -> Point3 {
    (a + b) * 0.5
}

/// The move of a control point, in units of `ε` of the largest coordinate of the three
/// points at the joint, up to which a kink across it is taken for rounding (the coordinates'
/// own, and that of the derivatives the control points are made from) and left as written.
const KINK_ULPS: f64 = 64.0;

/// How many patches the halvings that the jumps at the knots alone take may come to with both
/// sides of a knot read past it, as upstream reads them; a surface that would need more is read
/// on its own sides (the module's notes, "Corner sides"). The count is an estimate: each halving
/// across a line is taken to come with one of the span along it, the patches it adds across the
/// line are left out. A budget of work, not a tolerance, and no bound on the patches: a surface
/// that needs dividing for its shape as well can take more.
/// The control points of this many patches are 150 MB, and the pass that tests them, the knot
/// removal and every offset of the result walk all of them.
const MAX_PATCHES: usize = 1 << 19;

/// How far a cubic patch that ends on a knot line is from the surface at its quarters, at
/// most, when its end there is read past the line (the module's notes, "Corner sides"):
/// `step` is how far the surface jumps across the line, `turn` how far its derivative does,
/// times the patch's width. The last control point is `step` off and the one before it `step`
/// less a third of `turn`: at `t` that is `(t³ + 3 t² (1 - t)) step - t² (1 - t) turn`.
fn off_before_a_line(step: Vec3, turn: Vec3) -> f64 {
    [(10.0, 3.0), (32.0, 8.0), (54.0, 9.0)]
        .into_iter()
        .map(|(s, t)| ((step * s - turn * t) / 64.0).length())
        .fold(0.0, f64::max)
}

/// Half the angle by which the net turns across a knot line of the root at its control
/// point `on`, about the line's direction `along` there (a unit vector) and signed about
/// it: the angle between the planes through `along` that hold the control points `before`
/// and `after`, either side of `on` across the line, which at a patch corner are the two
/// sides' tangent planes (the module's notes, "Joints"). `None` where there is nothing to
/// turn out: a side runs along the line there, the angle is above [`ANG_TOL_RAD`] (a
/// crease), or turning it out would move no control point by more than [`KINK_ULPS`].
fn half_kink(before: Point3, on: Point3, after: Point3, along: Vec3) -> Option<f64> {
    let (la, ua) = (on - before).project_to_plane(along).length_and_unit()?;
    let (lb, ub) = (after - on).project_to_plane(along).length_and_unit()?;
    let kink = along.signed_unit_angle(ua, ub).ok()?;
    let size = [before, on, after]
        .map(|p| max_dimension(p.to_array()))
        .into_iter()
        .fold(0.0, f64::max);
    let rounding = KINK_ULPS * f64::EPSILON * size;
    let kinked = la.min(lb) > rounding && 0.5 * kink.abs() * la.max(lb) > rounding;
    (kinked && kink.abs() <= ANG_TOL_RAD).then_some(0.5 * kink)
}

/// The result of [`Surface::approximate_surface`].
#[derive(Debug, Clone)]
pub struct ApproximatedSurface {
    /// `rpNewBSplineSurface`: the approximating surface with the fewest subdivisions
    /// within the tolerance; `None` after a failure, which only
    /// [`Surface::approximate_surface_ignoring_status`] returns as a result (the
    /// finest allowed subdivision still out of the tolerance, among others).
    pub surface: Option<Surface>,
    /// `dAchievedTol`: the largest sampled distance of the last test, the joints' included
    /// and for a returned fit read on the net returned (the module's notes, "Joints"; `0`
    /// for a copied B-spline, `-1` when nothing was tested). A sample, no bound on the
    /// fit's distance from the surface.
    pub achieved_tol: f64,
    /// The status upstream returns and its caller ignores
    /// ([`Surface::approximate_surface_ignoring_status`]); always `None` from
    /// [`Surface::approximate_surface`], which returns it as `Err`.
    pub failure: Option<SolidError>,
}

impl Surface {
    /// A B-spline surface within `approx_tol_3d` (an `SmApproxTol3d` value:
    /// [`crate::geom::tol::approx_tol3d`] converts a caller's `double`) of this one
    /// (`ApproximateSurface`),
    /// splitting the spans up to `subdivision_level` times in each direction. With
    /// `just_copy_b_splines` a surface that is an `SmBSplineSurface` (a B-spline,
    /// plane, cone, sphere, torus or swept surface) is copied instead.
    ///
    /// # Errors
    ///
    /// `SM_ERR` when no subdivision level is within the tolerance
    /// ([`SurfaceFailure::ApproximationNotConverged`]), when a point read on a knot line
    /// is farther than twice the tolerance from a side of the surface, midway across its
    /// step or on the fitted net ([`SurfaceFailure::StepAtJoint`]), when the surface gives a point that is not finite
    /// where a patch or a joint reads it
    /// ([`SurfaceFailure::ApproximationPointNotFinite`]), or the starter
    /// surface's degree is above 3 (a Bezier patch past the starter's control net is
    /// `SM_ERR` too, a guard: the clamped starter with full inner knots has three
    /// control points per span and one more); those of the evaluations, of the
    /// starter surface's
    /// construction and of knot insertion; `InvalidInput` for a root surface chain
    /// deeper than [`MAX_GEOMETRY_NESTING`].
    pub fn approximate_surface(
        &self,
        k: &Kernel,
        approx_tol_3d: f64,
        subdivision_level: usize,
        just_copy_b_splines: bool,
    ) -> Result<ApproximatedSurface> {
        let mut achieved_tol = -1.0;
        let surface = self.approximate_surface_impl(
            k,
            approx_tol_3d,
            &mut achieved_tol,
            subdivision_level,
            just_copy_b_splines,
            MAX_PATCHES,
        )?;
        Ok(ApproximatedSurface {
            surface,
            achieved_tol,
            failure: None,
        })
    }

    /// [`Surface::approximate_surface`] for a caller that ignores its status, as
    /// `SmBrepData`'s B-spline writer does: the outputs as the call leaves them (no
    /// surface on failure; the achieved tolerance of the last test) and the failed
    /// status in [`ApproximatedSurface::failure`].
    ///
    /// # Errors
    ///
    /// [`SolidError::Unported`] and [`SolidError::PreparationRequired`] only.
    pub fn approximate_surface_ignoring_status(
        &self,
        k: &Kernel,
        approx_tol_3d: f64,
        subdivision_level: usize,
        just_copy_b_splines: bool,
    ) -> Result<ApproximatedSurface> {
        let mut achieved_tol = -1.0;
        let (surface, failure) = match self.approximate_surface_impl(
            k,
            approx_tol_3d,
            &mut achieved_tol,
            subdivision_level,
            just_copy_b_splines,
            MAX_PATCHES,
        ) {
            Ok(surface) => (surface, None),
            Err(e)
                if e.is_unported_or_cancelled()
                    || matches!(e, SolidError::PreparationRequired { .. }) =>
            {
                return Err(e);
            }
            Err(e) => (None, Some(e)),
        };
        Ok(ApproximatedSurface {
            surface,
            achieved_tol,
            failure,
        })
    }

    /// The body of `ApproximateSurface`, writing `dAchievedTol` as it goes.
    fn approximate_surface_impl(
        &self,
        k: &Kernel,
        approx_tol_3d: f64,
        achieved_tol: &mut f64,
        subdivision_level: usize,
        just_copy_b_splines: bool,
        budget: usize,
    ) -> Result<Option<Surface>> {
        const OP: &str = OP_APPROX;

        // init output
        *achieved_tol = -1.0;
        // the statuses SMLib drops here are passed on, as the fork does
        // (WR-663; tangency-labs/smlib 21dcf69)

        // low work - when asked, just copy BSplines
        if just_copy_b_splines && self.is_kind_of(B_SPLINE_SURFACE_TYPE)? {
            let surface = Some(self.copy(k)?);
            *achieved_tol = 0.0;
            return Ok(surface);
        }

        // arrive here when working with any surface not derived from SmBSplineSurface

        // get RootSurface - not every surface type has one, and make the starter
        // output surface
        let mut approx_surf: Option<BSplineSurface> = None;
        // Joints: the inner knots the root has at full multiplicity, `[u's, v's]`
        let mut c0_lines: [Vec<f64>; 2] = [Vec::new(), Vec::new()];
        if let Some(root) = self.root_surface(k)? {
            for (param, lines) in [SurfParamType::U, SurfParamType::V]
                .into_iter()
                .zip(&mut c0_lines)
            {
                let (knots, mult) = root.knots(param, None)?;
                let inner = knots
                    .iter()
                    .zip(&mult)
                    .take(knots.len().saturating_sub(1))
                    .skip(1);
                let deg = root.degree(param);
                lines.extend(inner.filter(|&(_, &m)| m >= deg).map(|(knot, _)| *knot));
            }
            // let starter ApproxSurf equal a copy of the SmBSplineSurface part of the
            // root surface, unless it has degree > 3 in either direction: our
            // algorithm requires cubic.
            let u_deg = root.degree(SurfParamType::U);
            let v_deg = root.degree(SurfParamType::V);
            if u_deg <= 3 && v_deg <= 3 {
                approx_surf = Some(root.copy());
            }
        }

        // If not a BSplineSurface of degree 3 or less:
        let mut approx_surf = if let Some(s) = approx_surf {
            s
        } else {
            // let starter ApproxSurf equal a degree 3x3 single patch with the same
            // domain as the RootSurface
            let uv_domain = self.natural_uv_domain_with_nurb(k)?;
            let mut control_points = [Point3::ZERO; 16];
            for (ii, row) in control_points.chunks_exact_mut(4).enumerate() {
                for (jj, p) in row.iter_mut().enumerate() {
                    *p = Point3::new(ii as f64, jj as f64, 1.0);
                }
            }
            let mults = [4, 4];
            let u_starter_knots = [uv_domain.u_min(), uv_domain.u_max()];
            let v_starter_knots = [uv_domain.v_min(), uv_domain.v_max()];
            BSplineSurface::create_canonical(&CanonicalSurfaceData {
                u_degree: 3,
                v_degree: 3,
                control_points: &control_points,
                form: BSplineSurfaceForm::Unspecified,
                u_multiplicities: &mults,
                v_multiplicities: &mults,
                u_knots: &u_starter_knots,
                v_knots: &v_starter_knots,
                knot_type: KnotType::UniformKnots,
                weights: None,
                uv_domain: None,
            })?
        };

        // Process u- and v-direction for each subD level, so iterate to 2x SubD level.
        let last_sub_d = subdivision_level
            .checked_mul(2)
            .and_then(|n| n.checked_add(1))
            .ok_or_else(|| SolidError::invalid_input(OP, "subdivision level too large"))?;

        // which side of the knots the patches are read on (the module's notes, "Corner sides")
        let own_sides = self.needs_own_sides(k, &approx_surf, approx_tol_3d, last_sub_d, budget)?;
        if !own_sides {
            c0_lines = [Vec::new(), Vec::new()];
        }

        // specify the control point form
        let form = if approx_surf.is_rational() {
            ControlPointForm::EuclideanRational
        } else {
            ControlPointForm::NonRational
        };
        let mut more_knots: Vec<f64> = Vec::new();
        let mut testing_u_dir = false; // We'll toggle this each big iteration.

        for sub_d in 0..=last_sub_d {
            testing_u_dir = !testing_u_dir; // Toggle

            let mut u_deg = approx_surf.degree(SurfParamType::U);
            let mut v_deg = approx_surf.degree(SurfParamType::V);

            // no work - high degree surfaces
            if u_deg > 3 || v_deg > 3 {
                return Err(SolidError::surface(
                    OP,
                    SurfaceFailure::Defect {
                        why: "the approximation's surface is above cubic, but its starter is at most cubic, every pass elevates it to cubic and knot insertion keeps the degree",
                    },
                ));
            }

            // elevate surface degrees to 3 (statuses passed on, fork 21dcf69)
            if u_deg < 3 {
                approx_surf.degree_elevate(SurfParamType::U, 3)?;
            }
            if v_deg < 3 {
                approx_surf.degree_elevate(SurfParamType::V, 3)?;
            }

            u_deg = approx_surf.degree(SurfParamType::U);
            v_deg = approx_surf.degree(SurfParamType::V);

            // Update pApproxSurf using cubic Bezier approximations to each patch.

            // WR-573: the patches below are the cubic Bezier pieces between knots, which
            // needs every inner knot of full multiplicity (control points 3 apart per
            // span). A starter copied from a root B-spline with simple inner knots is put
            // in that form first, exactly, by knot insertion; upstream uses it as it is.
            let params = [(SurfParamType::U, u_deg), (SurfParamType::V, v_deg)];
            for (param, deg) in params {
                let (knots, mult) = approx_surf.knots(param, None)?;
                more_knots.clear();
                for (knot, &m) in knots
                    .iter()
                    .zip(&mult)
                    .take(knots.len().saturating_sub(1))
                    .skip(1)
                {
                    for _ in m..deg {
                        more_knots.push(*knot);
                    }
                }
                if !more_knots.is_empty() {
                    approx_surf.insert_knots(param, &more_knots)?;
                }
            }

            // get knots of the subdivided surface (statuses passed on, fork 21dcf69)
            let (mut u_knots, _) = approx_surf.knots(SurfParamType::U, None)?;
            let (mut v_knots, _) = approx_surf.knots(SurfParamType::V, None)?;

            // For each surface patch, compute the cubic Bezier approximation from the
            // actual surface and copy those control Points into new approx surface.
            let num_ctrl_u = approx_surf.number_control_points(SurfParamType::U);
            let num_ctrl_v = approx_surf.number_control_points(SurfParamType::V);
            if form == ControlPointForm::EuclideanRational {
                k.work_counters.add_rational_surface_approximation_round();
            }
            let mut edit = approx_surf.edit_control_points(Some(&k.work_counters));
            // Joints: `beside` is the upper u column of each patch of the last column of
            // patches, `column` the same of this one, `below` the upper v row of the patch
            // before in this column.
            let mut joints = Joints::default();
            let [u_lines, v_lines] = &c0_lines;
            let mut beside: Vec<[Point3; 4]> = Vec::new();
            let mut column: Vec<[Point3; 4]> = Vec::new();
            for (iu, u_span) in u_knots.windows(2).enumerate() {
                let on_u_line = iu > 0 && u_span.first().is_some_and(|u0| u_lines.contains(u0));
                column.clear();
                let mut below: Option<[Point3; 4]> = None;
                for (iv, v_span) in v_knots.windows(2).enumerate() {
                    let (&[u0, u1], &[v0, v1]) = (u_span, v_span) else {
                        continue;
                    };
                    let dom = Extent2d::from_points(Point2::new(u0, v0), Point2::new(u1, v1));

                    // build cubic bezier approximation to this curve
                    let mut cb = self.bezier_patch(k, &dom, own_sides)?;

                    // join it to the patches before it, across u and across v
                    let own = cb.points;
                    let [own0, own1, own2, own3] = own;
                    let across_u = if own_sides && iu > 0 {
                        beside.get(iv).copied()
                    } else {
                        None
                    };
                    let diagonal = match iv.checked_sub(1) {
                        Some(before) if own_sides && iu > 0 => beside.get(before).map(|c| c[3]),
                        _ => None,
                    };
                    if own_sides {
                        let p = &mut cb.points;
                        // the corner at the patch's lower ends: every patch round it is built
                        let round = [across_u.map(|c| c[0]), below.map(|r| r[0]), diagonal];
                        let sides: Vec<Point3> =
                            [Some(own0[0])].into_iter().chain(round).flatten().collect();
                        p[0][0] = joints.join(&sides, Point2::new(u0, v0));
                        if let Some(c) = across_u {
                            // the knot line at the lower u end
                            p[1][0] = midway(own1[0], c[1]);
                            p[2][0] = midway(own2[0], c[2]);
                            // its upper corner: the patches above write it again with theirs
                            p[3][0] = joints.join(&[own3[0], c[3]], Point2::new(u0, v1));
                        }
                        if let Some(r) = below {
                            // the knot line at the lower v end
                            p[0][1] = midway(own0[1], r[1]);
                            p[0][2] = midway(own0[2], r[2]);
                            // its upper corner: the next column's patches write it again
                            p[0][3] = joints.join(&[own0[3], r[3]], Point2::new(u1, v0));
                        }
                    }
                    column.push([own0[3], own1[3], own2[3], own3[3]]);
                    below = own_sides.then_some(own3);
                    // the step between the corners, on a line of the root at the patch's
                    // lower ends
                    for (along_v, on_line) in [(true, on_u_line), (false, v_lines.contains(&v0))] {
                        for i in (1..PARTS).filter(|_| on_line) {
                            let t = f64::from(i) / f64::from(PARTS);
                            let uv = if along_v {
                                Point2::new(u0, v0 + t * (v1 - v0))
                            } else {
                                Point2::new(u0 + t * (u1 - u0), v0)
                            };
                            joints.join(&self.sides_at(k, uv, along_v, &[Side::Left])?, uv);
                        }
                    }

                    all_finite(cb.points.iter().flatten())?;

                    let u_min = iu * 3;
                    let v_min = iv * 3;

                    // copy span approximation control points into new approx surface
                    for iub in 0..=3 {
                        for ivb in 0..=3 {
                            if u_min + iub >= num_ctrl_u || v_min + ivb >= num_ctrl_v {
                                // WR-573: an error, where upstream returns SM_SUCCESS
                                // without surface
                                return Err(SolidError::surface(
                                    OP,
                                    SurfaceFailure::Defect {
                                        why: "a Bezier starter index is past the control net, but the inner knots were raised to full multiplicity (WR-573), so the net has three points per span and one more",
                                    },
                                ));
                            }
                            // (the point read is overwritten; statuses passed on)
                            let _ = edit.control_point(form, u_min + iub, v_min + ivb)?;
                            let weight = 1.0;
                            let p = cb
                                .points
                                .get(ivb)
                                .and_then(|row| row.get(iub))
                                .copied()
                                .ok_or_else(|| {
                                    SolidError::surface(
                                        OP,
                                        SurfaceFailure::Defect {
                                            why: "a Bezier starter control point is missing from its 4 x 4 patch, which is read at indices 0 to 3 only",
                                        },
                                    )
                                })?;
                            edit.set_control_point(form, u_min + iub, v_min + ivb, p, weight)?;
                        }
                    }
                } // end iter every V patch
                std::mem::swap(&mut beside, &mut column);
            } // end iter every U patch

            // Joints: a kink across a line of the root within the angle tolerance is
            // turned out of the net (the module's notes), the lines of u, then of v. At
            // each patch corner on the line the two sides' control points, and those of
            // the rows next to it, are turned about the line's direction there by half the
            // kink each.
            for (along_v, lines, knots, rows) in [
                (true, u_lines, &u_knots, num_ctrl_v),
                (false, v_lines, &v_knots, num_ctrl_u),
            ] {
                for (i, at) in knots.iter().enumerate().skip(1) {
                    if i + 1 == knots.len() || !lines.contains(at) {
                        continue;
                    }
                    let c = 3 * i;
                    let ix = |c: usize, r: usize| if along_v { (c, r) } else { (r, c) };
                    for r in (0..rows).step_by(3) {
                        let (below, above) =
                            (r.saturating_sub(1), (r + 1).min(rows.saturating_sub(1)));
                        let read = |c: usize, r: usize| -> Result<Point3> {
                            let (iu, iv) = ix(c, r);
                            Ok(edit.control_point(form, iu, iv)?.0)
                        };
                        let Some((_, along)) =
                            (read(c, above)? - read(c, below)?).length_and_unit()
                        else {
                            continue;
                        };
                        let Some(half) =
                            half_kink(read(c - 1, r)?, read(c, r)?, read(c + 1, r)?, along)
                        else {
                            continue;
                        };
                        let mut turned = Vec::with_capacity(3);
                        for row in below..=above {
                            let on = read(c, row)?;
                            let before =
                                on - (on - read(c - 1, row)?).rotate_vec_about_axis(along, half);
                            let after =
                                on + (read(c + 1, row)? - on).rotate_vec_about_axis(along, -half);
                            turned.push((row, before, after));
                        }
                        for (row, before, after) in turned {
                            let ((bu, bv), (au, av)) = (ix(c - 1, row), ix(c + 1, row));
                            edit.set_control_point(form, bu, bv, before, 1.0)?;
                            edit.set_control_point(form, au, av, after, 1.0)?;
                        }
                    }
                }
            }

            // Test the accuracy of this control polygon approx surface.
            // If good enough then we can stop here.

            // We'll test points at 1/4, 2/4, 3/4:
            let num_between: usize = 3;
            let fraction = (num_between + 1) as f64;
            // Joints: a step that would put the net farther than twice the tolerance from
            // its sides is refused (the module's notes)
            *achieved_tol = joints.off;
            if joints.off > 2.0 * approx_tol_3d {
                return Err(SolidError::surface(
                    OP,
                    SurfaceFailure::StepAtJoint {
                        off: joints.off,
                        limit: 2.0 * approx_tol_3d,
                        u: joints.u,
                        v: joints.v,
                    },
                ));
            }
            // WR-726: whether any row or column of this pass has failed
            let mut pass_failed = false;

            (u_knots, _) = approx_surf.knots(SurfParamType::U, None)?;
            (v_knots, _) = approx_surf.knots(SurfParamType::V, None)?;

            let mut ivl_inner = Extent1d::new();
            let mut ivl_outer = Extent1d::new();

            // init max value: what the net is from the surface's sides at the joints, set
            // above

            more_knots.clear();

            let (outer_knots, inner_knots) = if testing_u_dir {
                (&u_knots, &v_knots)
            } else {
                (&v_knots, &u_knots)
            };

            // for every surface patch
            for outer_span in outer_knots.windows(2) {
                let mut failed = false; // Starting over on a new row.
                let &[o0, o1] = outer_span else {
                    continue;
                };
                // (knots ascend: the status is ignored, as upstream)
                ivl_outer.set_min_max(o0, o1)?;

                // for every 'outer' dir sample point
                for jj in 1..=num_between {
                    let outer_param = ivl_outer.evaluate(jj as f64 / fraction);

                    // for every 'inner' dir patch
                    for inner_span in inner_knots.windows(2) {
                        let &[i0, i1] = inner_span else {
                            continue;
                        };
                        ivl_inner.set_min_max(i0, i1)?;

                        // for every 'inner' dir sample point
                        for kk in 1..=num_between {
                            let inner_param = ivl_inner.evaluate(kk as f64 / fraction);

                            let uv = if testing_u_dir {
                                Point2::new(outer_param, inner_param)
                            } else {
                                Point2::new(inner_param, outer_param)
                            };

                            // Eval points on both surfaces and check distance.
                            let pnt = self.evaluate_point(k, uv)?;
                            let approx_pnt = approx_surf.evaluate_point(uv)?;

                            let dist = pnt.distance(approx_pnt);

                            // save max achieved tol
                            if dist > *achieved_tol {
                                *achieved_tol = dist;
                            }

                            // check gap for failure
                            if dist > approx_tol_3d {
                                // mark the approx surface as no good and quit
                                failed = true;

                                // Add a U or V knot between existing knots, multiplicity
                                // lUDeg or lVDeg, into the 'outer' direction knots.
                                let deg = if testing_u_dir { u_deg } else { v_deg };
                                for _ in 0..deg {
                                    more_knots.push((o0 + o1) / 2.0);
                                }

                                break; // out of 'inner' dir samples into 'inner' dir patches
                            }
                        } // end iter every 'inner' dir sample point

                        if failed {
                            break; // out of 'inner' dir patches into 'outer' dir samples
                        }
                    } // end iter every 'inner' dir patch

                    if failed {
                        break; // out of 'outer' dir samples into 'outer' dir patches
                    }
                } // end iter every 'outer' patch sample point

                pass_failed |= failed;
                // ... continue on to the next 'outer' dir row/column of patches
            } // end iter every 'outer' dir patch

            // when the approx surface is good enough: every row and column of the pass
            // is within the tolerance (WR-726; upstream tests the flag of the last row
            // or column only)
            if !pass_failed {
                // Remove excess knots: the result does not have to be piecewise Bezier.
                // Joints: within what the net on the root's lines leaves of twice the
                // tolerance, and refused where it is read farther from a side than that,
                // before or after
                let knots: [&[f64]; 2] = [&u_knots, &v_knots];
                let mut on_net = self.farthest_on_lines(k, &approx_surf, knots, &c0_lines)?;
                if on_net.off <= 2.0 * approx_tol_3d {
                    let left = approx_tol_3d.min(2.0 * approx_tol_3d - on_net.off);
                    approx_surf.remove_knots(left, true, true, None, None)?;
                    on_net = self.farthest_on_lines(k, &approx_surf, knots, &c0_lines)?;
                }
                *achieved_tol = achieved_tol.max(on_net.off);
                if on_net.off > 2.0 * approx_tol_3d {
                    return Err(SolidError::surface(
                        OP,
                        SurfaceFailure::StepAtJoint {
                            off: on_net.off,
                            limit: 2.0 * approx_tol_3d,
                            u: on_net.u,
                            v: on_net.v,
                        },
                    ));
                }

                // all done
                return Ok(Some(Surface::from(approx_surf)));
            }

            // arrive here when current subdivision level is not within tolerance -
            // subdivide again
            // the last pass: no pass follows to look at a finer net
            if sub_d == last_sub_d {
                break;
            }
            if more_knots.is_empty() {
                // Can't happen? Infinite loop if it did.
                return Err(SolidError::surface(
                    OP,
                    SurfaceFailure::Defect {
                        why: "a pass outside the tolerance left no knots to subdivide at, but every failed row pushes a knot of full multiplicity",
                    },
                ));
            }
            let param = if testing_u_dir {
                SurfParamType::U
            } else {
                SurfParamType::V
            };
            approx_surf.insert_knots(param, &more_knots)?;
        } // end iter lSubD

        // arrive here when approximation failed to converge
        Err(SolidError::surface(
            OP,
            SurfaceFailure::ApproximationNotConverged {
                achieved: *achieved_tol,
                tolerance: approx_tol_3d,
            },
        ))
    }

    /// Whether the passes over `starter`'s patches, with both sides of a knot read past it
    /// (the module's notes, "Corner sides"), would never come within the tolerance for a step
    /// at a knot, or need more than `budget` patches, by estimate, for the jumps at the knots alone: read
    /// from how the surface and its derivative jump across each knot line at the quarters of
    /// its spans, before anything is fitted. The passes are 0 to `last_sub_d`: the even ones
    /// halve across the lines of u, the odd ones across those of v, the last none.
    fn needs_own_sides(
        &self,
        k: &Kernel,
        starter: &BSplineSurface,
        approx_tol_3d: f64,
        last_sub_d: usize,
        budget: usize,
    ) -> Result<bool> {
        let (u_knots, _) = starter.knots(SurfParamType::U, None)?;
        let (v_knots, _) = starter.knots(SurfParamType::V, None)?;
        let most_v = last_sub_d / 2;
        let most_u = last_sub_d - most_v;
        let mut divided = 1.0;
        for (along_v, across, along, most) in [
            (true, &u_knots, &v_knots, most_u),
            (false, &v_knots, &u_knots, most_v),
        ] {
            let mut spans = 0.0;
            for span in along.windows(2) {
                let &[a, b] = span else { continue };
                // the halvings of the patches before the lines along this span, at most: each
                // comes with one of the span
                let mut halvings = 0;
                for w in across.windows(3) {
                    let &[before, at, _] = w else { continue };
                    let mut jumps = [[Vec3::ZERO; 2]; 3];
                    for (t, jump) in [0.25, 0.5, 0.75].into_iter().zip(&mut jumps) {
                        let along = a + t * (b - a);
                        let uv = if along_v {
                            Point2::new(at, along)
                        } else {
                            Point2::new(along, at)
                        };
                        let [step, turn] = self.jumps_across(k, uv, along_v)?;
                        *jump = [step, turn * (at - before)];
                    }
                    let off = |&[step, turn]: &[Vec3; 2], n: usize| {
                        off_before_a_line(step, turn * exp2(-(n as f64)))
                    };
                    // the step alone is above the tolerance, and the derivative's part never
                    // makes up for it
                    let never = |jump: &[Vec3; 2]| {
                        off_before_a_line(jump[0], Vec3::ZERO) > approx_tol_3d
                            && (0..=most).all(|n| off(jump, n) > approx_tol_3d)
                    };
                    if jumps.iter().any(never) {
                        return Ok(true);
                    }
                    let needed = (0..most_v)
                        .find(|&n| jumps.iter().all(|jump| off(jump, n) <= approx_tol_3d));
                    halvings = halvings.max(needed.unwrap_or(most_v));
                }
                spans += exp2(halvings as f64);
            }
            divided *= spans;
        }
        Ok(divided > budget as f64)
    }

    /// The surface's point and its first derivative across a knot line at `uv`, a point of
    /// the line (along v, or along u): past the line less before it.
    fn jumps_across(&self, k: &Kernel, uv: Point2, along_v: bool) -> Result<[Vec3; 2]> {
        let mut sides = [[Vec3::ZERO; 2]; 2];
        for (side, read) in [Side::Left, Side::Right].into_iter().zip(&mut sides) {
            let flags = on_sides(along_v, side, Side::Left);
            let mut ds = [Vec3::UNDEF; 4];
            self.evaluate_on_sides_into(k, uv, 1, 1, flags, &mut ds)?;
            let [point, dv, du, _] = ds;
            *read = [point, if along_v { du } else { dv }];
        }
        let [[p_past, d_past], [p_before, d_before]] = sides;
        Ok([p_past - p_before, d_past - d_before])
    }

    /// Where `net` is farthest from a side of this surface on `lines` (the module's notes,
    /// "Joints"): read at every eighth of each span between `knots` (`[u's, v's]`) along
    /// each of `lines` that is among the knots, from both sides of the line (from all four
    /// sides at a span's ends).
    fn farthest_on_lines(
        &self,
        k: &Kernel,
        net: &BSplineSurface,
        knots: [&[f64]; 2],
        lines: &[Vec<f64>; 2],
    ) -> Result<Joints> {
        let [u_knots, v_knots] = knots;
        let [u_lines, v_lines] = lines;
        let mut far = Joints::default();
        for (along_v, on, own, spans) in [
            (true, u_lines, u_knots, v_knots),
            (false, v_lines, v_knots, u_knots),
        ] {
            for &at in on.iter().filter(|at| own.contains(at)) {
                for span in spans.windows(2) {
                    let &[a, b] = span else {
                        continue;
                    };
                    for i in 0..=PARTS {
                        let t = a + (b - a) * f64::from(i) / f64::from(PARTS);
                        let uv = if along_v {
                            Point2::new(at, t)
                        } else {
                            Point2::new(t, at)
                        };
                        let p = net.evaluate_point(uv)?;
                        let alongs: &[Side] = if i == 0 || i == PARTS {
                            &[Side::Left, Side::Right]
                        } else {
                            &[Side::Left]
                        };
                        for side in self.sides_at(k, uv, along_v, alongs)? {
                            let off = p.distance(side);
                            if off > far.off {
                                (far.off, far.u, far.v) = (off, uv.x, uv.y);
                            }
                        }
                    }
                }
            }
        }
        Ok(far)
    }

    /// This surface's points at `uv` on a knot line (one of constant u when `along_v`)
    /// from both sides across the line, each on every side of `alongs` along it; all
    /// finite, or refused (the module's notes).
    fn sides_at(
        &self,
        k: &Kernel,
        uv: Point2,
        along_v: bool,
        alongs: &[Side],
    ) -> Result<Vec<Point3>> {
        let mut sides = Vec::new();
        for across in [Side::Left, Side::Right] {
            for &along in alongs {
                let flags = on_sides(along_v, across, along);
                let mut side = Point3::ZERO;
                self.evaluate_on_sides_into(k, uv, 0, 0, flags, core::slice::from_mut(&mut side))?;
                sides.push(side);
            }
        }
        all_finite(&sides)?;
        Ok(sides)
    }

    /// The bicubic Bezier patch over `uv_domain` from this surface's positions, first
    /// derivatives and twists at the domain's corners, scaled to the domain
    /// (`ComputeCubicBezierApprox`), every corner on the span that starts there.
    ///
    /// # Errors
    ///
    /// Those of the evaluations.
    pub fn compute_cubic_bezier_approx(
        &self,
        k: &Kernel,
        uv_domain: &Extent2d,
    ) -> Result<CubicBezierSurface> {
        self.bezier_patch(k, uv_domain, false)
    }

    /// [`Self::compute_cubic_bezier_approx`], or with `own_sides` each corner on the domain's
    /// own side of it (the module's notes, "Corner sides"): at a knot across which the surface
    /// is only `C0`, the patch ends on the tangent of its own span.
    fn bezier_patch(
        &self,
        k: &Kernel,
        uv_domain: &Extent2d,
        own_sides: bool,
    ) -> Result<CubicBezierSurface> {
        // exact tangent values: the span that starts at a lower end, and at an upper end
        // that one too or the span that ends there
        let lower = Side::Left;
        let upper = if own_sides { Side::Right } else { Side::Left };
        let size = uv_domain.size();
        // `SmVector3d sMat[2][2]`: SM_UNDEF_DOUBLE at first (its members' default
        // initializers), then what each corner's evaluation writes; an entry an
        // evaluation does not write (the twist of an upper-half-only `EvaluateSTEP`)
        // keeps its value
        let mut s_mat = [Vec3::UNDEF; 4];
        let mut corner = |uv: Point2, u_side: Side, v_side: Side| -> Result<[[Vec3; 2]; 2]> {
            let flags = EvaluateFlags {
                u_side,
                v_side,
                only_upper_half: false,
                non_zero_tangents: false,
            };
            if own_sides {
                self.evaluate_on_sides_into(k, uv, 1, 1, flags, &mut s_mat)?;
            } else {
                self.evaluate_into(k, uv, 1, 1, flags, &mut s_mat)?;
            }
            let [d00, d01, d10, d11] = s_mat;
            Ok([[d00, d01], [d10, d11]])
        };
        let mut cb = CubicBezierSurface::default();
        let p = &mut cb.points;

        // Now load control polygon at corners using hermite information.
        {
            let mat = corner(uv_domain.min(), lower, lower)?;
            let p00 = mat[0][0];
            let du = mat[1][0] * size.x;
            let dv = mat[0][1] * size.y;
            let duv = mat[1][1] * size.x * size.y;
            let p01 = p00 + du / 3.0;
            let p10 = p00 + dv / 3.0;
            let p11 = p10 + p01 - p00 + duv / 9.0;
            p[0][0] = p00;
            p[0][1] = p01;
            p[1][0] = p10;
            p[1][1] = p11;
        }

        {
            let mat = corner(uv_domain.max(), upper, upper)?;
            let p00 = mat[0][0];
            let du = mat[1][0] * size.x;
            let dv = mat[0][1] * size.y;
            let duv = mat[1][1] * size.x * size.y;
            let p01 = p00 - du / 3.0;
            let p10 = p00 - dv / 3.0;
            let p11 = p10 + p01 - p00 + duv / 9.0;
            p[3][3] = p00;
            p[3][2] = p01;
            p[2][3] = p10;
            p[2][2] = p11;
        }

        {
            let mat = corner(uv_domain.evaluate(1.0, 0.0), upper, lower)?;
            let p00 = mat[0][0];
            let du = mat[1][0] * size.x;
            let dv = mat[0][1] * size.y;
            let duv = mat[1][1] * size.x * size.y;
            let p01 = p00 + dv / 3.0;
            let p10 = p00 - du / 3.0;
            let p11 = p10 + p01 - p00 - duv / 9.0;
            p[0][3] = p00;
            p[0][2] = p10;
            p[1][3] = p01;
            p[1][2] = p11;
        }

        {
            let mat = corner(uv_domain.evaluate(0.0, 1.0), lower, upper)?;
            let p00 = mat[0][0];
            let du = mat[1][0] * size.x;
            let dv = mat[0][1] * size.y;
            let duv = mat[1][1] * size.x * size.y;
            let p10 = p00 + du / 3.0;
            let p01 = p00 - dv / 3.0;
            let p11 = p10 + p01 - p00 - duv / 9.0;
            p[3][0] = p00;
            p[2][0] = p01;
            p[3][1] = p10;
            p[2][1] = p11;
        }

        Ok(cb)
    }

    /// `GetRootSurface`: the `SmBSplineSurface` part of this surface (a B-spline, plane,
    /// cone, sphere, torus or swept surface, its NURB made when missing), followed
    /// through offset, curve bounded and volume surfaces to their base; `None` for a
    /// STEP surface.
    ///
    /// # Errors
    ///
    /// `InvalidInput` for a chain deeper than [`MAX_GEOMETRY_NESTING`];
    /// [`SolidError::Unported`] from a NURB's make.
    fn root_surface(&self, k: &Kernel) -> Result<Option<Cow<'_, BSplineSurface>>> {
        let mut cur = self;
        for _ in 0..=MAX_GEOMETRY_NESTING {
            let next = match cur.kind() {
                SurfaceKind::OffsetSurface(s) => s.base_surface(),
                SurfaceKind::CurveBounded(s) => s.basis(),
                SurfaceKind::SrfInVolume(s) => s.surface(),
                SurfaceKind::Step(_) => return Ok(None),
                SurfaceKind::BSpline(s) => return Ok(Some(Cow::Borrowed(s))),
                SurfaceKind::ProceduralBlend(pb) => {
                    let s = pb.net();
                    return Ok(Some(Cow::Borrowed(s)));
                }
                SurfaceKind::BallPatch(bp) => {
                    let s = bp.net();
                    return Ok(Some(Cow::Borrowed(s)));
                }
                SurfaceKind::Plane(s) => return Ok(Some(s.base_for_query())),
                SurfaceKind::SurfOfExtrusion(_) => {
                    // a failed make leaves the surface without NURB (status ignored)
                    return match cur.extrusion_base_with_nurb(k) {
                        Ok(base) => Ok(Some(base)),
                        Err(e) if e.is_unported_or_cancelled() => Err(e),
                        Err(_) => match cur.kind() {
                            SurfaceKind::SurfOfExtrusion(s) => Ok(Some(Cow::Borrowed(s.base()))),
                            _ => Ok(None),
                        },
                    };
                }
                SurfaceKind::Cone(_)
                | SurfaceKind::Sphere(_)
                | SurfaceKind::Torus(_)
                | SurfaceKind::SurfOfRevolution(_) => {
                    let base = match cur.kind_with_nurb(k)? {
                        SurfaceKind::Cone(s) => s.rev().base(),
                        SurfaceKind::Sphere(s) => s.base().base(),
                        SurfaceKind::Torus(s) => s.base().base(),
                        SurfaceKind::SurfOfRevolution(s) => s.base(),
                        _ => {
                            return Err(SolidError::surface(
                                OP_ROOT,
                                SurfaceFailure::Defect {
                                    why: "the revolved surface's NURB-backed kind is not a revolved kind, but it is the kind matched as revolved just above",
                                },
                            ));
                        }
                    };
                    return Ok(Some(Cow::Borrowed(base)));
                }
            };
            cur = next;
        }
        Err(SolidError::invalid_input(
            OP_ROOT,
            "root surface chain deeper than MAX_GEOMETRY_NESTING",
        ))
    }
}

impl BSplineSurface {
    /// Raises the degree in `param`'s direction to `new_degree` (`DegreeElevate`).
    ///
    /// # Errors
    ///
    /// `NULL` pointer without NURB; `InvalidInput` for a new degree below the
    /// current one; those of the NLib elevation (the surface is then unchanged).
    pub fn degree_elevate(&mut self, param: SurfParamType, new_degree: usize) -> Result<()> {
        const OP: &str = OP_ELEVATE;
        let dir = if param == SurfParamType::V {
            Direction::V
        } else {
            Direction::U
        };
        let increm = new_degree
            .checked_sub(self.degree(param))
            .ok_or_else(|| SolidError::invalid_input(OP, "new degree below the degree"))?;
        let sur_p = self
            .nurb
            .as_ref()
            .ok_or_else(|| SolidError::surface(OP, SurfaceFailure::NoNurb))?;
        let sur = elevate_degree(sur_p, increm, dir).map_err(SolidError::nurbs_routine(OP))?;

        // place output sur in a temporary and swap the NURBs
        self.nurb = Self::from_gw_nurb(&sur).nurb;
        Ok(())
    }

    /// Refines the knot vector in `param`'s direction with `new_knots`, an ascending
    /// list (`InsertKnots`, the `SmTArray<double>&` form).
    ///
    /// # Errors
    ///
    /// `NULL` pointer without NURB; those of the NLib insertion (the surface is then
    /// unchanged).
    pub fn insert_knots(&mut self, param: SurfParamType, new_knots: &[f64]) -> Result<()> {
        const OP: &str = OP_INSERT;
        let dir = if param == SurfParamType::U {
            Direction::U
        } else {
            Direction::V
        };
        let sur_p = self
            .nurb
            .as_ref()
            .ok_or_else(|| SolidError::surface(OP, SurfaceFailure::NoNurb))?;

        // Make sur with the union of surP target knot vector and the new knots
        let sur = insert_knots(sur_p, new_knots, dir).map_err(SolidError::nurbs_routine(OP))?;

        // build a surface from it and swap the NURBs
        self.nurb = Self::from_gw_nurb(&sur).nurb;
        Ok(())
    }

    /// Inserts the interior knot `new_knot` `count` times in `param`'s direction (v for
    /// [`SurfParamType::V`], else u), its old and new multiplicities summing to at most
    /// the degree (`InsertOneKnot`).
    ///
    /// # Errors
    ///
    /// `NULL` pointer without NURB; those of the NLib insertion (the surface is then
    /// unchanged).
    pub fn insert_one_knot(
        &mut self,
        new_knot: f64,
        count: usize,
        param: SurfParamType,
    ) -> Result<()> {
        const OP: &str = OP_INSERT_ONE;
        let dir = if param == SurfParamType::V {
            Direction::V
        } else {
            Direction::U
        };
        let sur_p = self
            .nurb
            .as_ref()
            .ok_or_else(|| SolidError::surface(OP, SurfaceFailure::NoNurb))?;
        let sur =
            insert_knot(sur_p, new_knot, count, dir).map_err(SolidError::nurbs_routine(OP))?;

        // build a surface from it and swap the NURBs
        self.nurb = Self::from_gw_nurb(&sur).nurb;
        Ok(())
    }

    /// Removes the knots whose removal keeps the surface within `approx_tol_3d`, in u
    /// and/or v (both when neither is asked for), except the knots in `kept_u_knots` /
    /// `kept_v_knots` (`RemoveKnots`).
    ///
    /// # Errors
    ///
    /// `NULL` pointer without NURB; those of the NLib removal (the surface is then
    /// unchanged).
    pub fn remove_knots(
        &mut self,
        approx_tol_3d: f64,
        remove_u_knots: bool,
        remove_v_knots: bool,
        kept_u_knots: Option<&[f64]>,
        kept_v_knots: Option<&[f64]>,
    ) -> Result<()> {
        const OP: &str = OP_REMOVE;
        let dir = if remove_u_knots && remove_v_knots {
            Direction::UV
        } else if remove_u_knots {
            Direction::U
        } else if remove_v_knots {
            Direction::V
        } else {
            Direction::UV
        };
        let sur_p = self
            .nurb
            .as_ref()
            .ok_or_else(|| SolidError::surface(OP, SurfaceFailure::NoNurb))?;
        let sur = if kept_u_knots.is_some() || kept_v_knots.is_some() {
            remove_knots_constrained(sur_p, kept_u_knots, kept_v_knots, approx_tol_3d, dir)
        } else {
            remove_all_knots(sur_p, approx_tol_3d, dir)
        }
        .map_err(SolidError::nurbs_routine(OP))?;

        self.nurb = Self::from_gw_nurb(&sur).nurb;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::det;
    use crate::math::EFF_ZERO;
    use crate::surface::cone::Cone;
    use crate::surface::offset_surface::OffsetSurface;

    impl Surface {
        /// The fit read on its own sides whatever its size (a budget no net keeps): the
        /// joints' tests are on nets far below the budget.
        fn fit_on_own_sides(&self, k: &Kernel, tol: f64, level: usize) -> ApproximatedSurface {
            let mut achieved_tol = -1.0;
            let fit = self.approximate_surface_impl(k, tol, &mut achieved_tol, level, false, 0);
            ApproximatedSurface {
                achieved_tol,
                failure: fit.as_ref().err().cloned(),
                surface: fit.ok().flatten(),
            }
        }
    }

    fn kernel() -> Kernel {
        Kernel::default()
    }

    fn bilinear() -> BSplineSurface {
        let pts = [
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(0.0, 1.0, 0.2),
            Point3::new(1.0, 0.0, 0.1),
            Point3::new(1.0, 1.0, 0.0),
        ];
        BSplineSurface::create_canonical(&CanonicalSurfaceData {
            u_degree: 1,
            v_degree: 1,
            control_points: &pts,
            form: BSplineSurfaceForm::Unspecified,
            u_multiplicities: &[2, 2],
            v_multiplicities: &[2, 2],
            u_knots: &[0.0, 1.0],
            v_knots: &[0.0, 1.0],
            knot_type: KnotType::Unspecified,
            weights: None,
            uv_domain: None,
        })
        .unwrap()
    }

    #[test]
    fn copies_b_splines_when_asked() {
        let k = kernel();
        let s = Surface::from(bilinear());
        let r = s.approximate_surface(&k, 1e-3, 3, true).unwrap();
        assert_eq!(r.achieved_tol, 0.0);
        assert!(r.surface.is_some());
    }

    #[test]
    fn approximates_a_b_spline_exactly() {
        // a bilinear patch elevated to bicubic is reproduced by its Hermite data
        let k = kernel();
        let s = Surface::from(bilinear());
        let r = s.approximate_surface(&k, 1e-6, 3, false).unwrap();
        assert!(
            r.achieved_tol >= 0.0 && r.achieved_tol < 1e-12,
            "{}",
            r.achieved_tol
        );
        assert!(r.surface.is_some());
    }

    #[test]
    fn approximates_an_offset_quarter_cylinder() {
        // issue #1441: the offset of a quarter cylinder of radius 5
        let k = kernel();
        let cyl = Surface::from(Cone::new_cylinder_bounded(
            Vec3::ZERO,
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            5.0,
            0.0,
            90.0,
            10.0,
            false,
            false,
            false,
        ));
        let off = Surface::from(OffsetSurface::new(&k, 2.0, cyl, true, 0).unwrap());
        let tol = 1e-3;
        let r = off.approximate_surface(&k, tol, 3, false).unwrap();
        assert!(r.failure.is_none());
        assert!(
            r.achieved_tol >= 0.0 && r.achieved_tol <= tol,
            "{}",
            r.achieved_tol
        );
        let s = r.surface.unwrap();
        let uv = off.natural_uv_domain_with_nurb(&k).unwrap().mid();
        let p = s.evaluate_point(&k, uv).unwrap();
        let q = off.evaluate_point(&k, uv).unwrap();
        assert!(p.distance(q) <= 2.0 * tol, "{}", p.distance(q));
    }

    #[test]
    fn a_rational_offset_fit_converts_weights_once_per_round() {
        let k = kernel();
        let cylinder = Surface::from(Cone::new_cylinder_bounded(
            Vec3::ZERO,
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            4.0,
            0.0,
            60.0,
            8.0,
            false,
            false,
            false,
        ));
        let offset = Surface::from(OffsetSurface::new(&k, 0.2, cylinder, true, 0).unwrap());
        let tolerance = 1e-3;
        let subdivision_level = 3;
        let fit = offset
            .approximate_surface(&k, tolerance, subdivision_level, false)
            .unwrap();
        assert!(fit.failure.is_none());
        assert!(
            (0.0..=tolerance).contains(&fit.achieved_tol),
            "{}",
            fit.achieved_tol
        );
        let surface = fit.surface.unwrap();
        let SurfaceKind::BSpline(spline) = surface.kind() else {
            panic!("expected a B-spline fit");
        };
        assert!(spline.is_rational());
        let net = spline.control_point_net().unwrap();
        assert!(net.u_count >= 4 && net.v_count >= 4);
        assert_eq!(net.points.len(), net.u_count * net.v_count);
        assert_eq!(net.weights.len(), net.points.len());
        assert!(net
            .weights
            .iter()
            .all(|&weight| (weight - 1.0).abs() <= EFF_ZERO));

        let domain = offset.natural_uv_domain_with_nurb(&k).unwrap();
        for (u, v) in [(0.15, 0.8), (0.50, 0.5), (0.85, 0.2)] {
            let uv = domain.evaluate(u, v);
            let fitted = surface.evaluate_point(&k, uv).unwrap();
            let exact = offset.evaluate_point(&k, uv).unwrap();
            let distance = fitted.distance(exact);
            let radius = Point3::new(fitted.x, fitted.y, 0.0).length();
            assert!(distance <= 2.0 * tolerance, "{uv:?}: {distance}");
            assert!((radius - 4.2).abs() <= tolerance, "{uv:?}: {radius}");
        }

        // Two rounds per subdivision level, plus the initial u and v rounds.
        let max_rounds = 2 * subdivision_level as u64 + 2;
        let rounds = k.work_counters.rational_surface_approximation_rounds();
        assert!(rounds > 0 && rounds <= max_rounds, "{rounds} rounds");
        assert_eq!(k.work_counters.surface_control_net_weight_passes(), rounds);
    }

    /// Issue #1501 (WR-573): the offset 0.5 of a sheet on a cubic wave of 6 control
    /// points with simple inner knots (0 0 0 0 1/3 2/3 1 1 1 1), extruded 10 along y.
    fn offset_wave() -> Surface {
        let xz = [
            (0.0, 0.0),
            (2.0, 0.4),
            (4.0, -0.4),
            (6.0, 0.4),
            (8.0, -0.4),
            (10.0, 0.0),
        ];
        let pts: Vec<Point3> = xz
            .iter()
            .flat_map(|&(x, z)| [Point3::new(x, 0.0, z), Point3::new(x, 10.0, z)])
            .collect();
        let wave = BSplineSurface::create_canonical(&CanonicalSurfaceData {
            u_degree: 3,
            v_degree: 1,
            control_points: &pts,
            form: BSplineSurfaceForm::Unspecified,
            u_multiplicities: &[4, 1, 1, 4],
            v_multiplicities: &[2, 2],
            u_knots: &[0.0, 1.0 / 3.0, 2.0 / 3.0, 1.0],
            v_knots: &[0.0, 1.0],
            knot_type: KnotType::Unspecified,
            weights: None,
            uv_domain: None,
        })
        .unwrap();
        let k = kernel();
        Surface::from(OffsetSurface::new(&k, 0.5, Surface::from(wave), true, 0).unwrap())
    }

    #[test]
    fn wr726_every_row_checked_keeps_the_fit_within_the_tolerance() {
        // WR-573: the starter's simple inner knots are raised to full multiplicity, so
        // its patches stay on its control net and a surface comes back (upstream:
        // success with no surface). #2507 (WR-726): upstream accepts the pass at
        // 1.62e-3 for 1e-3 because only its last row is within `tol`; with every row
        // checked it is subdivided further
        let k = kernel();
        let off = offset_wave();
        let tol = 1e-3;
        let r = off.approximate_surface(&k, tol, 3, false).unwrap();
        let s = r.surface.unwrap();
        // pinned (the kernel is deterministic): a finer pass than the 1.62e-3 one
        let want = 0.000_918_397_590_365_747_8;
        assert!(
            (r.achieved_tol - want).abs() <= 1e-12 * want,
            "{}",
            r.achieved_tol
        );
        assert!(r.achieved_tol <= tol);
        let SurfaceKind::BSpline(b) = s.kind() else {
            panic!("not a B-spline");
        };
        assert_eq!(b.number_control_points(SurfParamType::U), 13);
        assert_eq!(b.number_control_points(SurfParamType::V), 4);
        let dom = off.natural_uv_domain_with_nurb(&k).unwrap();
        for (fu, fv) in [(0.1, 0.2), (0.5, 0.5), (0.83, 0.9)] {
            let uv = dom.evaluate(fu, fv);
            let p = s.evaluate_point(&k, uv).unwrap();
            let q = off.evaluate_point(&k, uv).unwrap();
            assert!(p.distance(q) <= 2.0 * tol, "{fu} {fv}: {}", p.distance(q));
        }
    }

    #[test]
    fn wr726_every_row_checked_refuses_when_the_last_subdivision_misses() {
        // subdivision level 0 (one pass in each direction) leaves the fit outside
        // `tol`: a failure the caller sees, with the achieved tolerance of the last
        // pass, above `tol`
        let k = kernel();
        let tol = 1e-3;
        let r = offset_wave()
            .approximate_surface_ignoring_status(&k, tol, 0, false)
            .unwrap();
        assert!(r.surface.is_none());
        assert_eq!(
            r.failure,
            Some(SolidError::surface(
                OP_APPROX,
                SurfaceFailure::ApproximationNotConverged {
                    achieved: r.achieved_tol,
                    tolerance: tol,
                }
            ))
        );
        assert!(r.achieved_tol > tol, "{}", r.achieved_tol);
    }

    /// A sheet over [0, 1]^2 of the control points `pts`, along v first: of degree `v_degree`
    /// along v and 1 along u, with the knot 0.5 where `joints` (`[u, v]`) says so, of full
    /// multiplicity (`C0`) as the degree is 1 there.
    fn sheet(v_degree: usize, joints: [bool; 2], pts: &[Point3]) -> BSplineSurface {
        let knots = |joint: bool, degree: usize| {
            let (mut at, mut m) = (vec![0.0, 1.0], vec![degree + 1; 2]);
            if joint {
                at.insert(1, 0.5);
                m.insert(1, 1);
            }
            (at, m)
        };
        let [(u_knots, u_mult), (v_knots, v_mult)] =
            [knots(joints[0], 1), knots(joints[1], v_degree)];
        BSplineSurface::create_canonical(&CanonicalSurfaceData {
            u_degree: 1,
            v_degree,
            control_points: pts,
            form: BSplineSurfaceForm::Unspecified,
            u_multiplicities: &u_mult,
            v_multiplicities: &v_mult,
            u_knots: &u_knots,
            v_knots: &v_knots,
            knot_type: KnotType::Unspecified,
            weights: None,
            uv_domain: None,
        })
        .unwrap()
    }

    fn offset(base: BSplineSurface, d: f64) -> Surface {
        let k = kernel();
        Surface::from(OffsetSurface::new(&k, d, Surface::from(base), true, 0).unwrap())
    }

    /// The net of a fit.
    fn net(fit: &Surface) -> &BSplineSurface {
        let SurfaceKind::BSpline(net) = fit.kind() else {
            panic!("not a B-spline");
        };
        net
    }

    /// How many control points the net of `fit` has along u and v.
    fn points(fit: &Surface) -> [usize; 2] {
        [SurfParamType::U, SurfParamType::V].map(|param| net(fit).number_control_points(param))
    }

    /// A sheet of two flat pieces from the points `at` to those 1 on along y, that meet along
    /// `u = 0.5`.
    fn hinge(at: [Point3; 3]) -> BSplineSurface {
        let pts = at.map(|p| [p, p + Vec3::new(0.0, 1.0, 0.0)]);
        sheet(1, [true, false], pts.as_flattened())
    }

    /// The [`hinge`] with its second piece turned up by `turn` about the joint. The first
    /// piece runs from `x = 0` to `1` and the second 3 on from there: the parameter runs at
    /// 2 before the joint and at 6 after it. Offset by `d`.
    fn offset_hinge(turn: f64, d: f64) -> Surface {
        let (c, s) = (det::cos(turn), det::sin(turn));
        let far = Point3::new(1.0 + 3.0 * c, 0.0, 3.0 * s);
        offset(hinge([Point3::ZERO, Point3::new(1.0, 0.0, 0.0), far]), d)
    }

    #[test]
    fn flat_pieces_that_meet_at_a_joint_fit_in_the_first_pass() {
        // Two flat sheets, so their offsets by 0.5 are the plane half a unit off, and a cubic
        // patch holds each piece exactly once it ends on its own tangent.
        // The first runs at 2 before the joint and at 6 after it. Read on the span past the
        // knot, as upstream does, the patch before the joint ends on the tangent 6 where its
        // own is 2: over its width 0.5 that puts it (6 - 2) * 0.5 * (3/4)^2 * (1/4) = 0.28125
        // off at three quarters, and half of that with every halving of its width: not within
        // 1e-3 by the last pass of level 3 (a patch 1/32 wide is 4 / 32 * (1/4)^2 * (3/4) =
        // 0.005859375 off at its first quarter already).
        // The lines of constant y of the second turn at the joint, in the sheet: after it they
        // run on along (1, 0.005, 0), less than the angle tolerance off those before it. The
        // tangent planes are one, so there is no kink to turn out. (Turned onto one direction
        // the control points next to the joint would move by 0.0025 of their distance 1/3.)
        let k = kernel();
        for (far, shift, tol) in [(4.0, 0.0, 1e-3), (2.0, 0.005, 1e-5)] {
            let at = [(0.0, 0.0), (1.0, 0.0), (far, shift)].map(|(x, y)| Point3::new(x, y, 0.0));
            let r = offset(hinge(at), 0.5).fit_on_own_sides(&k, tol, 3);
            assert_eq!(r.failure, None);
            assert!(
                r.achieved_tol >= 0.0 && r.achieved_tol < 1e-12,
                "{}",
                r.achieved_tol
            );
            let s = r.surface.unwrap();
            // the two cubic pieces and the joint between them, which the removal keeps:
            // 3 + 3 + 1 points along u, one piece along v
            assert_eq!(points(&s), [7, 4]);
            for (u, x, y) in [
                (0.25, 0.5, 0.3),
                (0.5, 1.0, 0.3),
                (0.75, 0.5 * (1.0 + far), 0.3 + 0.5 * shift),
            ] {
                let p = s.evaluate_point(&k, Point2::new(u, 0.3)).unwrap();
                assert!((p.x - x).abs() < 1e-12, "x({u}) = {}", p.x);
                assert!((p.y - y).abs() < 1e-12, "y({u}) = {}", p.y);
                assert!((p.z.abs() - 0.5).abs() < 1e-12, "z({u}) = {}", p.z);
            }
        }
    }

    /// The fit's first derivatives along u and v at `uv` on a joint (one of constant u when
    /// `along_v`), before it and after it.
    fn at_the_joint(fit: &Surface, uv: Point2, along_v: bool) -> [[Vec3; 2]; 2] {
        [Side::Right, Side::Left].map(|side| {
            let flags = on_sides(along_v, side, Side::Left);
            let mut d = [Vec3::UNDEF; 4];
            fit.evaluate_on_sides_into(&kernel(), uv, 1, 1, flags, &mut d)
                .unwrap();
            [d[2], d[1]]
        })
    }

    #[test]
    fn a_surface_is_read_on_its_own_sides_where_upstreams_reading_needs_more_than_the_budget() {
        // The flat hinge above: its two patches are 0.5 wide and the derivative goes from 2 to
        // 6 at the joint, which puts the patch before it 9/64 * 0.5 * 4 = 0.28125 off. Within
        // 1e-3 that is after 9 halvings (0.28125 / 512 = 5.5e-4), and each comes with one of
        // the span along the joint: 2 * 2^9 = 1024 patches. With 3 levels of subdivision
        // there are 3 halvings: 2 * 2^3 = 16.
        let k = kernel();
        let off = offset_hinge(0.0, 0.5);
        let root = off.root_surface(&k).unwrap().unwrap();
        for (level, patches) in [(12, 1024), (3, 16)] {
            let own = |budget| {
                off.needs_own_sides(&k, &root, 1e-3, 2 * level + 1, budget)
                    .unwrap()
            };
            assert!(own(patches - 1), "level {level}");
            assert!(!own(patches), "level {level}");
        }
        // Turned by 1e-3 and offset by 0.5 one way or the other the sides are also 5e-4 apart,
        // of which 27/32 = 4.2e-4 stay above 2e-4: upstream's reading never gets there. The
        // other way that is against the derivative's part, 0.28125 / 2^10 = 2.7e-4 after 10
        // halvings, and the patch is within 2e-4 there: 2 * 2^10 = 2048.
        let mut read = [0.5, -0.5].map(|d| {
            let off = offset_hinge(1e-3, d);
            let root = off.root_surface(&k).unwrap().unwrap();
            [2047, 2048, usize::MAX]
                .map(|budget| off.needs_own_sides(&k, &root, 2e-4, 25, budget).unwrap())
        });
        read.sort_unstable();
        assert_eq!(read, [[true, false, false], [true, true, true]]);
        // The far column's first point lifted by 1.25e-3 and the offset 2: the sides are
        // 2 * 1.25e-3 (1 - v)^3 apart, of which 27/32 stay: 8.9e-4 at a quarter of the span,
        // 2.6e-4 at the half. One quarter above the tolerance is enough.
        let lifted = offset_hinge_lifted(0, 1.25e-3, 2.0);
        let root = lifted.root_surface(&k).unwrap().unwrap();
        let read = [5e-4, 1e-3].map(|tol| lifted.needs_own_sides(&k, &root, tol, 25, usize::MAX));
        assert_eq!(read.map(Result::unwrap), [true, false]);
        // within the budget it is read as upstream, and ends outside the tolerance
        let r = off
            .approximate_surface_ignoring_status(&k, 1e-3, 3, false)
            .unwrap();
        let refused = r.failure.unwrap();
        assert!(
            matches!(
                refused.surface_failure(),
                Some(SurfaceFailure::ApproximationNotConverged { .. })
            ),
            "{refused}"
        );
    }

    #[test]
    fn a_line_of_v_is_halved_once_less_than_a_line_of_u() {
        // The hinge turned by 1e-3 and offset by 0.5 to one side is within 2e-4 after 10
        // halvings and not before (the half: 32/64 of the step 5e-4 less 8/64 of the
        // derivative's 2 / 2^n, 2.4e-4 after 9). Subdivided 9 times the passes halve across a
        // line of u 10 times and across one of v 9 times. With u and v swapped the normal turns
        // over, so the offset is by the other sign.
        let k = kernel();
        let far = Point3::new(1.0 + 3.0 * det::cos(1e-3), 0.0, 3.0 * det::sin(1e-3));
        let at = [Point3::ZERO, Point3::new(1.0, 0.0, 0.0), far];
        let along_u = [0.0, 1.0].map(|y| at.map(|p| p + Vec3::new(0.0, y, 0.0)));
        let along_u = sheet(1, [false, true], along_u.as_flattened());
        let never = |off: Surface, level: usize| {
            let root = off.root_surface(&k).unwrap().unwrap();
            off.needs_own_sides(&k, &root, 2e-4, 2 * level + 1, usize::MAX)
                .unwrap()
        };
        let d = if never(offset(hinge(at), 0.5), 12) {
            -0.5
        } else {
            0.5
        };
        let read = [8, 9, 10].map(|level| {
            [
                never(offset(hinge(at), d), level),
                never(offset(along_u.clone(), -d), level),
            ]
        });
        assert_eq!(read, [[true, true], [false, true], [false, false]]);
    }

    #[test]
    fn a_joint_turned_within_the_angle_tolerance_is_fitted_without_a_kink() {
        // The hinge turned by 1e-3 and offset by 0.5: the offset's sides are 2 * 0.5 *
        // sin(5e-4) apart at the joint, half of that, 2.5e-4, within the tolerance 1e-3.
        // Each patch ends on its own side's tangent, which would leave the net a crease
        // of the turn; with half of it turned out of each both run the same way there, each at
        // its own pace: 2 before the joint and 6 after it, but for what the joint's point
        // is from each side's end, half the step, over a third of the patch's width 0.5.
        let k = kernel();
        let (turn, d, tol) = (1e-3_f64, 0.5_f64, 1e-3_f64);
        let half = d * det::sin(0.5 * turn);
        let r = offset_hinge(turn, d).fit_on_own_sides(&k, tol, 3);
        assert_eq!(r.failure, None);
        let fit = r.surface.unwrap();
        for y in [0.0, 0.4, 1.0] {
            let [[before, _], [after, _]] = at_the_joint(&fit, Point2::new(0.5, y), true);
            let (pace_before, pace_after) = (before.length(), after.length());
            let sin = before.cross(after).length() / (pace_before * pace_after);
            assert!(sin <= 1e-12, "y = {y}: the sides turn by {sin}");
            assert!(before.dot(after) > 0.0);
            assert!((pace_before - 2.0).abs() <= 6.0 * half, "{pace_before}");
            assert!((pace_after - 6.0).abs() <= 6.0 * half, "{pace_after}");
        }
    }

    #[test]
    fn the_kink_at_a_joint_is_the_turn_about_its_line_within_the_angle_tolerance() {
        // a control point 1 before the joint's and one 3 after it, the line along y
        let half = |after: Point3| {
            let before = Point3::new(-1.0, 0.0, 0.0);
            half_kink(before, Point3::ZERO, after, Vec3::new(0.0, 1.0, 0.0))
        };
        let up = |turn: f64| Point3::new(3.0 * det::cos(turn), 0.0, 3.0 * det::sin(turn));
        // up out of the plane is about -y; half a degree is 0.0087266
        for turn in [0.0087, -0.0087, 1e-6] {
            let got = half(up(turn)).unwrap();
            assert!((got + 0.5 * turn).abs() <= 1e-15, "{turn}: {got}");
        }
        assert_eq!(half(up(0.0088)), None);
        // turned in the plane only
        assert_eq!(half(Point3::new(3.0, 0.02, 0.0)), None);
        // moved by 0.5 * 3 * turn, against 64 ε of 3: rounding below a turn of 2.8e-14
        assert_eq!(half(up(1e-14)), None);
        assert!(half(up(1e-13)).is_some());
        // a side that runs along the line, as at a pole
        assert_eq!(half(Point3::new(0.0, 1.0, 0.0)), None);
        assert_eq!(half(Point3::ZERO), None);
    }

    /// Four flat pieces, z = -(a |x - 1| + b |y - 1|) over [0, `far`]^2 with the knot 0.5 at 1
    /// both ways, offset by `d`.
    fn offset_roof(a: f64, b: f64, far: f64, d: f64) -> Surface {
        let pts = [0.0, 1.0, far].map(|x: f64| {
            [0.0, 1.0, far]
                .map(|y: f64| Point3::new(x, y, -(a * (x - 1.0).abs() + b * (y - 1.0).abs())))
        });
        offset(sheet(1, [true, true], pts.as_flattened()), d)
    }

    #[test]
    fn joints_that_cross_are_both_fitted_without_a_kink() {
        // A roof with turns of 2 a and 2 b, within the angle tolerance, and the pace goes
        // from 2 to 6 at each joint, so no knot is removed. Offset by 0.5 the four points at
        // the middle are at most sqrt(a^2 + b^2) from their centre, within the tolerance.
        let r = offset_roof(2e-3, 1e-3, 4.0, 0.5).fit_on_own_sides(&kernel(), 1e-2, 3);
        assert_eq!(r.failure, None);
        let fit = r.surface.unwrap();
        assert_eq!(points(&fit), [7, 7]);
        // the turn between the normals on the two sides of a joint
        let kink = |uv: Point2, along_v: bool| {
            let [n, m] = at_the_joint(&fit, uv, along_v).map(|[du, dv]| du.cross(dv));
            n.cross(m).length() / (n.length() * m.length())
        };
        // nothing at the corners, and between them 1.7e-9 at most (measured) of the turns of
        // 4e-3 and 2e-3
        for t in [0.0, 0.2, 0.5, 0.8, 1.0] {
            let across_u = kink(Point2::new(0.5, t), true);
            let across_v = kink(Point2::new(t, 0.5), false);
            assert!(
                across_u <= 5e-9 && across_v <= 5e-9,
                "{across_u:e} {across_v:e} at {t}"
            );
        }
    }

    /// The two sides of the hinge's offset at its joint, at `y`: the joint's point
    /// `(1, y, 0)` moved by `d` along each piece's normal, `(0, 0, 1)` before the joint and
    /// that turned by `turn` after it, both with the sign the offset itself has well
    /// before the joint (its z at `u = 0.25`).
    fn hinge_sides(off: &Surface, turn: f64, d: f64, y: f64) -> [Point3; 2] {
        let k = kernel();
        let sign = off
            .evaluate_point(&k, Point2::new(0.25, y))
            .unwrap()
            .z
            .signum();
        let before = Point3::new(1.0, y, sign * d);
        let after = Point3::new(
            1.0 - sign * d * det::sin(turn),
            y,
            sign * d * det::cos(turn),
        );
        [before, after]
    }

    #[test]
    fn a_step_is_refused_at_once_above_the_limit_and_followed_within_it() {
        // the hinge turned by 0.01 and offset by 2: its normals at the joint are 0.01
        // apart in angle, so the offset's two sides are 2 * 2 * sin(0.005) apart there,
        // and the point nearest to both is half of that from each
        let (turn, d) = (0.01_f64, 2.0_f64);
        let half = d * det::sin(0.5 * turn);
        let k = kernel();
        let off = offset_hinge(turn, d);

        // Half the step is a thousandth over twice the tolerance: the first pass refuses it
        // on the joint, the same at every subdivision level
        let tol = half / 2.002;
        for level in [0, 5] {
            let r = off.fit_on_own_sides(&k, tol, level);
            assert!(r.surface.is_none());
            let failure = r.failure.unwrap();
            let Some(&SurfaceFailure::StepAtJoint {
                off: got,
                limit,
                u,
                v,
            }) = failure.surface_failure()
            else {
                panic!("{failure}");
            };
            assert!((got - half).abs() <= 1e-9 * half, "{got} against {half}");
            assert_eq!(limit, 2.0 * tol);
            assert_eq!(u, 0.5);
            assert!((0.0..=1.0).contains(&v), "{v}");
            assert!(
                (r.achieved_tol - got).abs() <= 1e-9 * got,
                "{}",
                r.achieved_tol
            );
        }
        // and in words
        let e = off.fit_on_own_sides(&k, tol, 5).failure.unwrap();
        assert!(
            e.to_string()
                .contains("the surface steps at (u, v) = (5e-1, "),
            "{e}"
        );
        assert!(
            e.to_string()
                .contains(" is allowed, twice the tolerance asked for"),
            "{e}"
        );

        // Within twice the tolerance, a thousandth under it and a thousandth over the
        // tolerance itself: the net passes midway between the sides, half the step from
        // each, and that is what is reported (inside the patches the two flat pieces are
        // held exactly but for the joint's row, which puts the samples at most 27/64 of
        // half the step off). The removal has what the net on the joint, half the step
        // from its sides, leaves of twice the tolerance to move the net by, `left`, and the
        // two pieces with the joint's full knot stay: 3 + 3 + 1 points across, as without
        // a step.
        for tol in [half * 1.001 / 2.0, half / 1.001] {
            let left = tol.min(2.0 * tol - half);
            let r = off.fit_on_own_sides(&k, tol, 3);
            assert_eq!(r.failure, None, "{tol}");
            assert!(
                r.achieved_tol >= half * (1.0 - 1e-9) && r.achieved_tol <= half + left,
                "{} against {half}",
                r.achieved_tol
            );
            let s = r.surface.unwrap();
            assert_eq!(points(&s), [7, 4]);
            for y in [0.0, 0.3, 1.0] {
                let p = s.evaluate_point(&k, Point2::new(0.5, y)).unwrap();
                for side in hinge_sides(&off, turn, d, y) {
                    let from = p.distance(side);
                    assert!(
                        (from - half).abs() <= left,
                        "y = {y}: {from} from a side, against {half}"
                    );
                }
            }
            // a fifth of a piece from its far end the joint's row weighs 0.2^3 = 0.008: the
            // flat pieces are held there but for that much of half the step and the removal
            for (u, y) in [(0.1, 0.2), (0.9, 0.7)] {
                let uv = Point2::new(u, y);
                let p = s.evaluate_point(&k, uv).unwrap();
                let q = off.evaluate_point(&k, uv).unwrap();
                assert!(
                    p.distance(q) <= 0.008 * half + left + 1e-12,
                    "{u} {y}: {}",
                    p.distance(q)
                );
            }
        }
    }

    #[test]
    fn a_net_that_follows_one_side_of_a_joint_is_read_a_whole_step_from_the_other() {
        // nets that run along one of the two sides, as the removal of knots may leave them:
        // on that side the distance is 0, so a reading from it alone would see no step
        let (turn, d) = (0.01_f64, 2.0_f64);
        let step = 2.0 * d * det::sin(0.5 * turn);
        let off = offset_hinge(turn, d);
        for side in hinge_sides(&off, turn, d, 0.0) {
            let net = hinge([0.0, side.x, 4.0].map(|x| Point3::new(x, 0.0, side.z)));
            let far = off
                .farthest_on_lines(
                    &kernel(),
                    &net,
                    [&[0.0, 0.5, 1.0], &[0.0, 1.0]],
                    &[vec![0.5], Vec::new()],
                )
                .unwrap();
            assert!((far.off - step).abs() <= 1e-9 * step, "{}", far.off);
            assert_eq!(far.u, 0.5);
        }
    }

    #[test]
    fn a_corner_where_two_joints_cross_is_passed_through_its_middle_or_refused() {
        // A roof both ways: z = -(0.3 |x - 1| + 0.4 |y - 1|) over [0, 2]^2, degree 1 each
        // way with the knot 0.5 in both, so four flat pieces with the normals
        // (+-0.3, +-0.4, 1) / w, w = sqrt(1.25). Offset by 0.01, their four points at the
        // middle are the corners of a rectangle 6e-3 / w by 8e-3 / w: the nearest point to
        // all four is its centre, 5e-3 / w = 4.472e-3 from each. Along either joint off the
        // middle there are two sides only, at most 4e-3 / w = 3.578e-3 from the point
        // between them, so it is the corner that is refused first: as soon as twice the
        // tolerance is below 5e-3 / w.
        let (a, b, d) = (0.3_f64, 0.4_f64, 0.01_f64);
        let w = 1.25_f64.sqrt();
        let k = kernel();
        let off = offset_roof(a, b, 2.0, d);

        // just below, with twice the tolerance still above the steps along the joints:
        // refused at the middle
        let r = off.fit_on_own_sides(&k, 2.2e-3, 3);
        let failure = r.failure.unwrap();
        let Some(&SurfaceFailure::StepAtJoint { off: got, u, v, .. }) = failure.surface_failure()
        else {
            panic!("{failure}");
        };
        assert!((got - 5e-3 / w).abs() <= 1e-12, "{got}");
        assert_eq!((u, v), (0.5, 0.5));
        assert!(
            (r.achieved_tol - 5e-3 / w).abs() <= 1e-12,
            "{}",
            r.achieved_tol
        );

        // Twice the tolerance above it: fitted, its middle that far from each of the four
        // but for what the removal may move it by, 2 * 2.25e-3 - 5e-3 / w = 2.79e-5. The
        // four flat pieces are held but for their rows on the joints: a sample at three
        // quarters both ways is 27/64 of 5e-3 / w = 1.887e-3 off, within the tolerance, so
        // nothing is divided: each piece is one patch, 7 points each way.
        let tol = 2.25e-3;
        let left = 2.0 * tol - 5e-3 / w;
        let r = off.fit_on_own_sides(&k, tol, 3);
        assert_eq!(r.failure, None);
        assert!(
            (r.achieved_tol - 5e-3 / w).abs() <= left,
            "{}",
            r.achieved_tol
        );
        assert_eq!(points(r.surface.as_ref().unwrap()), [7, 7]);
        let p = r
            .surface
            .unwrap()
            .evaluate_point(&k, Point2::new(0.5, 0.5))
            .unwrap();
        let sign = p.z.signum();
        for (x, y) in [(a, b), (a, -b), (-a, b), (-a, -b)] {
            let side = Point3::new(1.0 + sign * d * x / w, 1.0 + sign * d * y / w, sign * d / w);
            let from = p.distance(side);
            assert!((from - 5e-3 / w).abs() <= left, "{from} from a side");
        }
    }

    /// A flat hinge, x = 0, 1 and 2 over y in [0, 1], degree 1 across with the knot 0.5
    /// and one span of degree 3 along, with control point `at` of the far column lifted by
    /// `lift`. The far piece is z = lift B(v) (x - 1) with B the cubic Bernstein polynomial
    /// `at`, so its normal turns from the near piece's by atan(lift B(v)) along the joint:
    /// for the first point B is (1 - v)^3, most at v = 0, the corner, and not at all at
    /// v = 1; for the second it is 3 v (1 - v)^2, nothing at either corner and most at
    /// v = 1/3. Offset by `d`, the sides at the joint are 2 d sin(turn / 2) apart.
    fn offset_hinge_lifted(at: usize, lift: f64, d: f64) -> Surface {
        let pts = [0.0, 1.0, 2.0].map(|x: f64| {
            [0, 1, 2, 3].map(|j| {
                let z = if x == 2.0 && j == at { lift } else { 0.0 };
                Point3::new(x, j as f64 / 3.0, z)
            })
        });
        offset(sheet(3, [true, false], pts.as_flattened()), d)
    }

    #[test]
    fn a_step_at_a_corner_alone_is_followed_or_refused_like_one_along_a_joint() {
        // Offset by 2 with the tolerance 1e-3. Lifted by 1.25e-3 the sides are 2 * 1.25e-3
        // apart at the corner (to 1e-9: the turn is 1.25e-3) and less all along the joint
        // (0.669921875 of that at the first eighth): half of it, 1.25e-3, is above the
        // tolerance and within twice it. Upstream samples no corner and fits this
        // (measured: its net is 2.5e-3 from the far side at the corner). The fit here
        // passes midway between the sides at the corner, and reports that.
        let k = kernel();
        let (d, tol) = (2.0, 1e-3);
        let off = offset_hinge_lifted(0, 1.25e-3, d);
        let r = off.fit_on_own_sides(&k, tol, 3);
        assert_eq!(r.failure, None);
        assert!(
            (r.achieved_tol - 1.25e-3).abs() <= 2e-9,
            "{}",
            r.achieved_tol
        );
        let p = r
            .surface
            .unwrap()
            .evaluate_point(&k, Point2::new(0.5, 0.0))
            .unwrap();
        // the near piece's normal is (0, 0, 1), the far piece's (-1.25e-3, 0, 1) / w
        let (sign, w) = (p.z.signum(), (1.0 + 1.25e-3_f64 * 1.25e-3).sqrt());
        let near = Point3::new(1.0, 0.0, sign * d);
        let far = Point3::new(1.0 - sign * d * 1.25e-3 / w, 0.0, sign * d / w);
        for side in [near, far] {
            let from = p.distance(side);
            assert!((from - 1.25e-3).abs() <= 1e-8, "{from} from a side");
        }

        // Lifted by 3e-3 half the step at the corner is 3e-3 (less 1.1e-8: the sides are
        // twice the sine of half the turn apart), above twice the tolerance, and
        // 0.669921875 * 3e-3 = 2.01e-3 at the first eighth, less: refused at the corner, in
        // the first pass.
        let off = offset_hinge_lifted(0, 3e-3, d);
        let r = off.fit_on_own_sides(&k, tol, 3);
        let failure = r.failure.unwrap();
        let Some(&SurfaceFailure::StepAtJoint { off: got, u, v, .. }) = failure.surface_failure()
        else {
            panic!("{failure}");
        };
        assert!((got - 3e-3).abs() <= 2e-8, "{got}");
        assert_eq!((u, v), (0.5, 0.0));
        assert!((r.achieved_tol - got).abs() <= 1e-12, "{}", r.achieved_tol);
    }

    #[test]
    fn a_step_largest_between_the_quarters_of_a_joint_is_read_at_the_eighths() {
        // The hinge with the second point of its far column lifted by 3e-3, offset by 2:
        // half the step along the joint is 3e-3 * 3 v (1 - v)^2 (to 1e-8), nothing at the
        // corners, 1.265625e-3 at a quarter, 1.125e-3 at the half, 0.421875e-3 at three
        // quarters and most where it is read, 1.318359375e-3, at three eighths. All are
        // within twice the tolerance 1e-3: fitted, the net midway between the sides along
        // the joint, and what is reported is read on that net at the eighths of the joint.
        // The near piece is flat and the far one twisted by the lift only, and the run
        // gives one patch each (4 + 3 points across); that count is observed, not derived.
        let k = kernel();
        let (d, tol) = (2.0, 1e-3);
        let off = offset_hinge_lifted(1, 3e-3, d);
        let r = off.fit_on_own_sides(&k, tol, 3);
        assert_eq!(r.failure, None);
        assert!(
            (r.achieved_tol - 1.318359375e-3).abs() <= 1e-8,
            "{}",
            r.achieved_tol
        );
        let s = r.surface.unwrap();
        assert_eq!(points(&s), [7, 4]);
        let p = s.evaluate_point(&k, Point2::new(0.5, 0.375)).unwrap();
        // the near piece's normal is (0, 0, 1), the far piece's (-m, 0, 1) / w
        let m = 3e-3 * 0.439453125_f64;
        let (sign, w) = (p.z.signum(), (1.0 + m * m).sqrt());
        let near = Point3::new(1.0, 0.375, sign * d);
        let far = Point3::new(1.0 - sign * d * m / w, 0.375, sign * d / w);
        for side in [near, far] {
            let from = p.distance(side);
            assert!((from - 1.318359375e-3).abs() <= 1e-8, "{from} from a side");
        }

        // Lifted by 4.6e-3 half the step is 1.940625e-3 at a quarter, within twice the
        // tolerance, and 4.6e-3 * 0.439453125 = 2.021484375e-3 at three eighths, above
        // it: refused there.
        let r = offset_hinge_lifted(1, 4.6e-3, d).fit_on_own_sides(&k, tol, 3);
        let failure = r.failure.unwrap();
        let Some(&SurfaceFailure::StepAtJoint { off: got, u, v, .. }) = failure.surface_failure()
        else {
            panic!("{failure}");
        };
        assert!((got - 2.021484375e-3).abs() <= 1e-8, "{got}");
        assert_eq!((u, v), (0.5, 0.375));
    }

    #[test]
    fn a_surface_with_a_point_that_is_no_number_is_refused() {
        // a patch of degree 1 by 5 (above cubic, so it is fitted and not copied) with one
        // control point that is no number
        let k = kernel();
        let pts = [0.0, 1.0].map(|x: f64| {
            [0.0, 0.2, 0.4, 0.6, 0.8, 1.0].map(|y: f64| {
                let z = if x == 1.0 && y == 0.4 { f64::NAN } else { 0.0 };
                Point3::new(x, y, z)
            })
        });
        let base = sheet(5, [false, false], pts.as_flattened());
        let e = Surface::from(base)
            .approximate_surface(&k, 1e-3, 3, false)
            .unwrap_err();
        assert_eq!(
            e.surface_failure(),
            Some(&SurfaceFailure::ApproximationPointNotFinite)
        );
    }

    #[test]
    fn a_starter_given_with_simple_end_knots_is_clamped_and_fits() {
        // a cubic whose end knots are simple too (0 1 .. 7, 4 control points): its NURB
        // is clamped to the valid span [3, 4], so with its inner knots raised to full
        // multiplicity its net has three points per span and one more, and no Bezier
        // patch runs past it (the overrun check is a guard)
        let pts: Vec<Point3> = (0..4)
            .flat_map(|i| {
                let x = f64::from(i);
                [
                    Point3::new(x, 0.0, 0.1 * x * x),
                    Point3::new(x, 1.0, 0.1 * x * x),
                ]
            })
            .collect();
        let s = BSplineSurface::create_canonical(&CanonicalSurfaceData {
            u_degree: 3,
            v_degree: 1,
            control_points: &pts,
            form: BSplineSurfaceForm::Unspecified,
            u_multiplicities: &[1; 8],
            v_multiplicities: &[2, 2],
            u_knots: &[0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0],
            v_knots: &[0.0, 1.0],
            knot_type: KnotType::Unspecified,
            weights: None,
            uv_domain: None,
        })
        .unwrap();
        let r = Surface::from(s)
            .approximate_surface(&kernel(), 1e-3, 3, false)
            .unwrap();
        // the cubic is reproduced by its Hermite data
        assert!(r.achieved_tol < 1e-12, "{}", r.achieved_tol);
        let s = r.surface.unwrap();
        let SurfaceKind::BSpline(b) = s.kind() else {
            panic!("not a B-spline");
        };
        assert_eq!(b.number_control_points(SurfParamType::U), 4);
    }

    #[test]
    fn degree_elevate_and_insert_keep_the_shape() {
        let mut s = bilinear();
        let before = s.evaluate_point(Point2::new(0.3, 0.7)).unwrap();
        s.degree_elevate(SurfParamType::U, 3).unwrap();
        s.degree_elevate(SurfParamType::V, 3).unwrap();
        assert_eq!(s.degree(SurfParamType::U), 3);
        s.insert_knots(SurfParamType::U, &[0.5, 0.5, 0.5]).unwrap();
        assert_eq!(s.number_control_points(SurfParamType::U), 7);
        let after = s.evaluate_point(Point2::new(0.3, 0.7)).unwrap();
        assert!(before.distance(after) < 1e-12);
        s.remove_knots(1e-9, true, true, None, None).unwrap();
        assert_eq!(s.number_control_points(SurfParamType::U), 4);
    }
}
