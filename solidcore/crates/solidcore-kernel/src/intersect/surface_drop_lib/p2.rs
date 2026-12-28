//! `SmSurfaceDropLib`, part 2: the drop point steps of `DropCurve`
//! ([`DropPt::set_properties`], [`DropPt::get_next_point`]) and the growing UV curve
//! of the dropped spans ([`add_to_curve`], [`flush_curve`]).
//!
//! Upstream: `source/SMLib/src/SmSurfaceDropLib.cpp`.
//!
//! | Rust                                  | Upstream                                  |
//! |---------------------------------------|-------------------------------------------|
//! | [`DropPt::set_properties`]            | `SmDropPt::SetProperties`                 |
//! | [`DropPt::get_next_point`]            | `SmDropPt::GetNextPoint`                  |
//! | [`flush_curve`]                       | `sm_FlushCrv` (static)                    |
//! | [`add_to_curve`]                      | `sm_AddToCurve` (static)                  |
//! | [`DropOffset`]                        | the `SmOffsetSurface` of `DropCurve` (`SmOffsetSurface(1.0, *this, FALSE, lSingularities)`) these steps take |
//! | [`SS_NONE`] .. [`SS_UNKNOWN`]         | `SM_SS_NONE` .. `SM_SS_UNKNOWN` (`SmTypes.h`) |
//!
//! Deviations:
//! - **Statuses.** The statuses these functions return by design are `Ok`
//!   [`PointOutcome`]s (success, not within tolerance, bad tangent drop, outside of
//!   domain, bad surface point and, for `GetNextPoint`'s last try, `SM_ERR`);
//!   `SetProperties`' two `SM_ERR` returns for a zero or normal-parallel curve tangent
//!   and every propagated callee failure (`SER`) are errors. `GetNextPoint` stores the
//!   outcome of `SetProperties` (and goes on with its second try): an error there
//!   becomes the outcome of its code, the `code` of a [`SolidError::Upstream`],
//!   `SM_ERR_INVALID_INPUT` for [`SolidError::InvalidInput`] and `SM_ERR` for any other
//!   variant (Rust errors do not carry every upstream code); [`SolidError::Unported`]
//!   always propagates.
//! - **Offset surface.** `DropCurve`'s `SmOffsetSurface` always offsets the drop
//!   surface itself, so it is a [`DropOffset`] (its offset distance and the
//!   singularities it was built with) next to that surface. `DropVectors` and
//!   `EvaluateDirectionalDerivs` run the `SmSurface` bodies on the ported
//!   [`OffsetSurface`] over an exact copy of that surface (upstream shares it), built
//!   at the first of them and kept with the [`DropOffset`], as upstream builds it
//!   once per `DropCurve`; [`DropOffset::set_offset_distance`] sets its distance.
//! - **Ignored statuses.** `GetNextPoint` ignores the status of its start
//!   `Evaluate2ndDerivatives` (upstream then goes on with what the failed evaluator
//!   left in its outputs): that failure path is not ported, the error propagates
//!   (the difftest shim rejects those inputs). `smgu_VecLinCombTwoVectors`' failure
//!   leaves the zero vector, `FindDegenParamForDirection`'s failures leave the UV
//!   point, `AngleBetween`'s failures the angle `0`, as upstream.
//! - **Owner.** `GetNextPoint`'s global solve nulls the surface's owner for the call
//!   (`SmTemporaryChangeValue`); here it runs on a copy, which has no owner.
//! - **Unused arguments** of `GetNextPoint` (`dUVTolX`, `dUVTolY`), `sm_FlushCrv`
//!   (`crContext`, `crSurface`, `cr3dCurve`) and `sm_AddToCurve` (`cr3dCurve`) are
//!   dropped. `rbFixBCChange` stays an in/out flag (only ever set,
//!   and kept set when the curve then cannot be made); the curves go to a
//!   `Vec<BSplineCurve>`.
//! - **Kernel.** `SmSurface::IsSingularity` and `SmSurface::LocalPointSolve` take the
//!   caller's [`Kernel`]; `sm_AddToCurve` takes it (for `IsSingularity`) in place of
//!   its unused `crContext`. `EvaluateGeometric`'s status is ignored, as upstream: a
//!   failed evaluation leaves the principal curvatures at their initial `0.0`. So is
//!   `SetProperties`' offset `EvaluateDirectionalDerivs` (it fails at a pole): the
//!   derivatives then stay `SM_UNDEF_DOUBLE` and the tangent drop tests bad.
//! - **Unported callees.** The offset surface evaluations (`surface.offset_surface`)
//!   return [`SolidError::Unported`].
//! - **C0 knot lines.** Not upstream: the [`DropOffset`] also carries the drop surface's
//!   `C0` knot lines ([`KnotLines`]). `SetProperties` puts a drop point within the
//!   parameter zero of one on it, where the surface is smooth across the line
//!   ([`KnotLines::settle`]; [`DropPt::on_knot_line`]), and, there, takes the side from
//!   the sign of the UV tangent's component across the line. Upstream takes it from the sign of `Su . C'`
//!   everywhere, which is that sign only where `Su` and `Sv` are perpendicular; off a
//!   line that is kept, where the side changes no first derivative. On a line the
//!   tangent is dropped onto the offset evaluated on the side asked for
//!   ([`OffsetSurface::evaluate_on_sides`]): the offset's own `Evaluate` answers from its
//!   base's default side whatever side is asked.
//! - **Pole on the seam.** Not upstream (WR-647): where the surface is closed in a
//!   pole's free parameter and `FindDegenParamForDirection`'s tangent match is on the
//!   seam (within the drop's UV tolerance, [`seam_uv_tols`]), `SetProperties`' pole
//!   adjustment and `GetNextPoint`'s span-end one take the other seam end (the same
//!   meridian and point) when only that end is in the drop domain, or when both are and
//!   the point the pole point continues (the drop point, the span's start) is on that
//!   end: upstream's in-domain image of the natural domain could put the point across
//!   the seam from its curve, out of a drop domain that ends there ([`keep_seam_side`]).
//! - **A point near a pole.** Not upstream (#29854): a drop point the singularity test
//!   reads as singular is on the pole only within the larger of the drop's tolerance and
//!   the intersection tolerance of it ([`only_at_a_pole`]).
//! - **Not ported here.** The `SM_DEBUG_CODE` blocks, the `SM_ASSERT`s and the
//!   messages (`MSG` at 2000 control points).

use crate::curve::curve::Curve;
use crate::error::intersect::IntersectFailure;
use crate::error::{
    ignored, Failure, Result, SolidError, SM_ERR, SM_ERR_NOT_CONVERGING, SM_ERR_NULL_POINTER,
};
use crate::geom::extent2d::Extent2d;
use crate::geom::geom_utility::p1::{
    directional_derivs, is_dog_leg, line_point_distance, vec_lin_comb_two_vectors,
};
use crate::geom::global_solver::{SolutionRequested, SolverOperation};
use crate::geom::solution_array::SolutionArray;
use crate::geom::tol::{scaled_zero2, ZONE_TOL_3D};
use crate::geom::vector2d::{Point2, Vec2};
use crate::geom::vector3d::{Point3, Vec3};
use crate::kernel::{Kernel, PoleReading};
use crate::math::{max2, max3, rad_to_deg, EFF_ZERO, EFF_ZERO_SQ, PI};
use crate::nurbs::b_spline_curve::p1::{BSplineCurveForm, CanonicalData, KnotType};
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::b_spline_surface::SurfParamType;
use crate::nurbs::b_spline_surface_n_lib::p2::EvaluateFlags;
use crate::nurbs::knots::Side;
use crate::surface::offset_surface::OffsetSurface;
use crate::surface::surface::p1::{map_to_2d_dir, zone_tol_3d};
use crate::surface::surface::p2::{drop_vectors, SurfaceKind};
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::p7::{approx_derivative_lengths, drop_vectors_at};
use crate::surface::surface::Surface;
use crate::topology::ObjectHandle;

use super::boundary_moves::{before, fix_boundary_curves_bounded, MoveBound};
use super::knot_lines::KnotLines;
use super::p1::{fix_boundary_curves, DropPt, SM_ERR_OUTSIDE_OF_DOMAIN, SM_SUCCESS};
use super::p3::start_at_a_pole;

/// `SM_ERR_INVALID_INPUT` (`SmMessages.h`).
pub use crate::error::SM_ERR_INVALID_INPUT;

/// `SM_ERR_NOT_WITHIN_TOLERANCE` (`SmMessages.h`): the curve point is not on the
/// surface normal line at its drop point.
pub use crate::error::SM_ERR_NOT_WITHIN_TOLERANCE;

/// `SM_ERR_BAD_SURFACE_POINT` (`SmMessages.h`): the span start is outside the domain.
pub use crate::error::SM_ERR_BAD_SURFACE_POINT;

/// `SM_ERR_BAD_TANGENT_DROP` (`SmMessages.h`): the curve tangent dropped to a surface
/// tangent that is not parallel to it.
pub use crate::error::SM_ERR_BAD_TANGENT_DROP;

/// `SM_SS_NONE`: the surface has no singularities.
pub const SS_NONE: u32 = 0;
/// `SM_SS_UMIN`: singular on the `u = UMin` boundary.
pub const SS_UMIN: u32 = 1;
/// `SM_SS_VMIN`: singular on the `v = VMin` boundary.
pub const SS_VMIN: u32 = 2;
/// `SM_SS_UMAX`: singular on the `u = UMax` boundary.
pub const SS_UMAX: u32 = 4;
/// `SM_SS_VMAX`: singular on the `v = VMax` boundary.
pub const SS_VMAX: u32 = 8;
/// `SM_SS_UNKNOWN`: singularities not yet tested.
pub const SS_UNKNOWN: u32 = 16;

/// `sm_AddToCurve` fails once the control polygon reaches this many points.
pub const MAX_CTRL_POINTS: usize = 10_000;

const OP_SET: &str = "intersect::surface_drop_lib::DropPt::set_properties";
const OP_NEXT: &str = "intersect::surface_drop_lib::DropPt::get_next_point";
const OP_ADD: &str = "intersect::surface_drop_lib::add_to_curve";

/// The offset of the drop surface `DropCurve` hands to these steps (its
/// `SmOffsetSurface(1.0, *this, FALSE, lSingularities)`): the base is always the drop
/// surface itself, so the offset distance (which [`DropPt::set_properties`] sets), the
/// singularities it was built with and, once a step evaluates it, the offset surface
/// are kept. One `DropOffset` serves one drop surface, as upstream's serves its
/// `DropCurve`.
#[derive(Debug)]
pub struct DropOffset {
    /// `m_dOffsetDistance`.
    pub offset_distance: f64,
    /// The `lSingularities` the offset was built with.
    pub singularities: u32,
    /// The offset surface, built at its first evaluation (see [`DropOffset::offset_of`]).
    surface: Option<Surface>,
    /// Not upstream: the drop surface's `C0` knot lines ([`KnotLines`]); none until
    /// [`DropOffset::set_knot_lines`].
    knot_lines: KnotLines,
    /// Not upstream (#29854): which points near a pole the steps take for the pole.
    reading: PoleReading,
    /// Not upstream (#29854): whether a point the singularity test reads as singular was
    /// taken as off the pole ([`DropOffset::on_pole`]).
    beside_pole: bool,
}

impl DropOffset {
    /// `SmOffsetSurface(dOffsetDistance, crSurface, FALSE, lSingularities)`.
    #[must_use]
    pub const fn new(offset_distance: f64, singularities: u32) -> Self {
        Self {
            offset_distance,
            singularities,
            surface: None,
            knot_lines: KnotLines::none(),
            reading: PoleReading::ByDistance,
            beside_pole: false,
        }
    }

    /// Not upstream (#29854): sets which points near a pole are taken for the pole.
    pub(super) const fn set_pole_reading(&mut self, reading: PoleReading) {
        self.reading = reading;
    }

    /// Not upstream (#29854): whether [`DropOffset::on_pole`] took a point the singularity
    /// test reads as singular as off the pole.
    pub(super) const fn passed_beside_pole(&self) -> bool {
        self.beside_pole
    }

    /// Not upstream (#29854): whether `uv`, for which the singularity test answered `found`,
    /// is on a pole by this drop's [`PoleReading`].
    fn on_pole(
        &mut self,
        k: &Kernel,
        surface: &Surface,
        uv: Point2,
        found: (bool, SurfParamType),
        poles: Option<(u32, &[Point3; 4])>,
        tol: f64,
    ) -> Result<bool> {
        let on_pole = match self.reading {
            PoleReading::ByDerivatives => found.0,
            PoleReading::ByDistance => only_at_a_pole(k, surface, uv, found, poles, tol)?,
        };
        self.beside_pole |= found.0 && !on_pole;
        Ok(on_pole)
    }

    /// Not upstream: gives the drop surface's `C0` knot lines, which
    /// [`DropPt::set_properties`] puts a drop point on ([`KnotLines::settle`]).
    pub fn set_knot_lines(&mut self, knot_lines: KnotLines) {
        self.knot_lines = knot_lines;
    }

    /// Not upstream: the drop surface's `C0` knot lines.
    #[must_use]
    pub const fn knot_lines(&self) -> &KnotLines {
        &self.knot_lines
    }

    /// `SetOffsetDistance`.
    pub fn set_offset_distance(&mut self, offset_distance: f64) {
        // (the kept offset surface takes it at its next evaluation)
        self.offset_distance = offset_distance;
    }

    /// The `SmOffsetSurface` this stands for over `surface` (not owning it, with the
    /// stored singularities and offset distance), built at the first call and kept: its
    /// constructor's `IsPeriodic` (and, for [`SS_UNKNOWN`], `GetSingularities`) depend
    /// only on `surface`, which is the same drop surface at every call.
    ///
    /// Upstream's base is `surface` itself (`m_pSurface(&rSurface)`), so the stand-in is
    /// an exact evaluation copy that keeps its owner: [`Clone`] runs the copy
    /// constructor's knot fix-up, which moves near-coincident knots and changes the
    /// base's derivatives (bottle edge 29 at r=0.1: `DropVectors` at a 7e-10 first knot
    /// span).
    fn offset_of(&mut self, k: &Kernel, surface: &Surface) -> Result<&Surface> {
        let built = match self.surface.take() {
            Some(built) => built,
            None => Surface::from(OffsetSurface::new(
                k,
                self.offset_distance,
                surface.clone_for_evaluation()?,
                false,
                self.singularities,
            )?),
        };
        if let SurfaceKind::OffsetSurface(off) = built.kind() {
            off.set_offset_distance(self.offset_distance);
        }
        Ok(self.surface.insert(built))
    }

    /// `rOffset.DropVectors(uv, bFromLeftU, bFromLeftV, 1, &vector, &duv)` on the
    /// offset of `surface` (the `SmSurface` body: `SmOffsetSurface` does not override
    /// it).
    fn drop_vectors(
        offset: &mut Self,
        k: &Kernel,
        surface: &Surface,
        uv: Point2,
        from_left_u: bool,
        from_left_v: bool,
        vector: Vec3,
        on_knot_line: bool,
    ) -> Result<Vec2> {
        let off = offset.offset_of(k, surface)?;
        let dropped = if on_knot_line {
            // not upstream: on a C0 knot line the offset is that of the side asked for
            let derivs = on_sides(k, off, uv, from_left_u, from_left_v, true)?;
            match derivs.as_slice() {
                [_, dv, du, ..] => drop_vectors(*du, *dv, &[vector])?,
                _ => Vec::new(),
            }
        } else {
            drop_vectors_at(k, off, uv, side(from_left_u), side(from_left_v), &[vector])?
        };
        dropped.first().copied().ok_or_else(|| {
            SolidError::intersect(
                OP_SET,
                IntersectFailure::Defect {
                    why: "the offset surface's first-order evaluation on the knot line's sides \
                          returned fewer than three rows, though it returns the point and both \
                          first derivatives (the vector drop returns one vector per vector \
                          given)",
                },
            )
        })
    }

    /// `rOffset.EvaluateDirectionalDerivs(uv, uv_dir, 1, pd, bFromLeftU, bFromLeftV)`
    /// on the offset of `surface`: the point and first directional derivative (the
    /// `SmSurface` body: `SmOffsetSurface` does not override it).
    fn evaluate_directional_derivs(
        offset: &mut Self,
        k: &Kernel,
        surface: &Surface,
        uv: Point2,
        uv_dir: Vec2,
        from_left_u: bool,
        from_left_v: bool,
        on_knot_line: bool,
    ) -> Result<[Point3; 2]> {
        let off = offset.offset_of(k, surface)?;
        let d = if on_knot_line {
            // not upstream: on a C0 knot line the offset is that of the side asked for
            // (`SmSurface::EvaluateDirectionalDerivs`' body on that evaluation)
            let derivs = on_sides(k, off, uv, from_left_u, from_left_v, false)?;
            directional_derivs(uv_dir, 1, 1, &derivs)?
        } else {
            off.evaluate_directional_derivs(k, uv, uv_dir, 1, from_left_u, from_left_v)?
        };
        match d.as_slice() {
            [p, d1, ..] => Ok([*p, *d1]),
            _ => Err(SolidError::intersect(
                OP_SET,
                IntersectFailure::Defect {
                    why: "the offset surface's directional evaluation to first order returned \
                          fewer than two vectors, though it returns the point and the \
                          derivative asked for",
                },
            )),
        }
    }
}

/// Not upstream: `Evaluate` of the drop's offset `off` at `uv` to first order, row by row
/// (`[P, Dv, Du, Duv]`), with its base evaluated on the sides asked for
/// ([`OffsetSurface::evaluate_on_sides`]). The drop reads it on a `C0` knot line of its
/// surface, where the offset's own `Evaluate` answers from the base's default side
/// whatever side is asked.
fn on_sides(
    k: &Kernel,
    off: &Surface,
    uv: Point2,
    from_left_u: bool,
    from_left_v: bool,
    non_zero_tangents: bool,
) -> Result<Vec<Vec3>> {
    let SurfaceKind::OffsetSurface(offset) = off.kind() else {
        return Err(Failure::new(
            OP_SET,
            IntersectFailure::Defect {
                why: "the drop's stand-in surface is not an offset surface, though the drop \
                      builds it as one",
            },
        )
        .with_status(SM_ERR_NULL_POINTER)
        .into_error());
    };
    let flags = EvaluateFlags {
        u_side: side(from_left_u),
        v_side: side(from_left_v),
        only_upper_half: true,
        non_zero_tangents,
    };
    Ok(offset
        .evaluate_on_sides(k, uv, 1, 1, flags)?
        .into_iter()
        .flatten()
        .collect())
}

/// `SM_DEG2RAD(a)` = `a * (SM_PI / 180.0)`.
fn deg_to_rad(a: f64) -> f64 {
    a * (PI / 180.0)
}

/// The upstream `bFromLeft` flag as a span side (`TRUE` is [`Side::Left`]).
const fn side(from_left: bool) -> Side {
    if from_left {
        Side::Left
    } else {
        Side::Right
    }
}

/// `SM_IS_BETWEEN(c, a, b)`: `c` strictly inside the open interval between `a` and
/// `b` shrunk by their scaled zero.
fn is_between(c: f64, a: f64, b: f64) -> bool {
    let z = scaled_zero2(&a, &b);
    ((a + z) < c && c < (b - z)) || ((b + z) < c && c < (a - z))
}

/// `crSurface.IsSingularity(uv, eSingularDirection, dTol3d)` (virtual: the plane
/// override, the base body otherwise; `bPtTestOnly` defaults to `FALSE`).
fn is_singularity(
    k: &Kernel,
    surface: &Surface,
    uv: Point2,
    tol: f64,
) -> Result<(bool, SurfParamType)> {
    let r = surface.is_singularity(k, uv, tol, false)?;
    Ok((r.singular, r.direction))
}

/// `crSurface.IsSingularity(uv, lSingularities, pPolePoints, eSingularDirection,
/// dTol3d)` (virtual: the plane override, the base body otherwise).
fn is_singularity_with_poles(
    k: &Kernel,
    surface: &Surface,
    uv: Point2,
    singularities: u32,
    pole_points: &[Point3],
    tol: f64,
) -> Result<(bool, SurfParamType)> {
    let r = surface.is_singularity_with_poles(
        k,
        uv,
        u64::from(singularities),
        Some(pole_points),
        tol,
        false,
    )?;
    Ok((r.singular, r.direction))
}

/// Not upstream (#29854): whether the singularity test's answer `found` for `uv` stands: only
/// where the surface point lies within the larger of `tol` and the intersection tolerance (twice
/// the zone tolerance) of a pole, to the rounding of the pole's coordinates
/// ([`start_at_a_pole`] measures it, as at a drop's start). A boolean joins a corner that near
/// a pole to the pole's vertex, so the curve ends on the pole there. `poles` are the surface's
/// singular sides and their points, when known.
///
/// The test also reads a point as singular by its derivatives alone, in a band that grows
/// with the surface: on a sphere of radius 100 it holds points 1.5e-4 from the pole. The
/// drop gives a point on a pole the parameter of its curve's tangent, as the pole is one
/// point; off the pole that moves it: the end of a circle passing 3e-5 beside a sphere's
/// pole went to the longitude of its tangent, a quarter turn and 4.2e-5 away.
///
/// # Errors
///
/// Those of the singularities and the surface evaluation: [`SolidError::Unported`] and
/// cancellation.
fn only_at_a_pole(
    k: &Kernel,
    surface: &Surface,
    uv: Point2,
    found: (bool, SurfParamType),
    poles: Option<(u32, &[Point3; 4])>,
    tol: f64,
) -> Result<bool> {
    let (singular, direction) = found;
    if !singular || direction == SurfParamType::Neither {
        return Ok(singular);
    }
    let known = if poles.is_some() {
        None
    } else {
        ignored(surface.get_singularities(k, true, false))?
    };
    let found_poles = known
        .as_ref()
        .and_then(|s| s.pole_points.as_ref().map(|points| (s.singular, points)));
    let Some((sides, points)) = poles.or(found_poles).filter(|(sides, _)| *sides != SS_NONE) else {
        // no pole to measure from: the answer stands
        return Ok(true);
    };
    let far = [SS_UMIN, SS_VMIN, SS_UMAX, SS_VMAX]
        .into_iter()
        .zip(points)
        .filter(|(side, _)| sides & side != 0)
        .fold(0.0, |m, (_, pole)| max2(m, pole.max_dimension()));
    let reach = max2(tol, 2.0 * ZONE_TOL_3D) + EFF_ZERO * (1.0 + far);
    start_at_a_pole(k, surface, uv, sides, points, reach)
}

/// `crSurface.IsOnSeam(uv, &dTol3d)` (virtual: the plane override, never on a seam;
/// the base body otherwise).
fn is_on_seam(k: &Kernel, surface: &Surface, uv: Point2, tol: f64) -> Result<bool> {
    match surface.kind() {
        SurfaceKind::Plane(p) => Ok(p.is_on_seam().0),
        _ => Ok(surface.is_on_seam(k, uv, Some(tol))?.on_seam),
    }
}

/// `crSurface.LocalPointSolve(domain, SM_SO_MINIMIZE, point, guess, bFound, sol)`:
/// whether a solution was found and its UV point.
fn local_point_solve(
    k: &Kernel,
    surface: &Surface,
    uv_domain: &Extent2d,
    point: Point3,
    guess: Point2,
) -> Result<(bool, Point2)> {
    let r = surface.local_point_solve::<ObjectHandle>(
        k,
        uv_domain,
        SolverOperation::Minimize,
        point,
        guess,
    )?;
    let s = &r.solution.start;
    Ok((
        r.found,
        Point2::new(
            s.parameters.first().copied().unwrap_or(0.0),
            s.parameters.get(1).copied().unwrap_or(0.0),
        ),
    ))
}

/// `SmSurface::EvaluateGeometric(uv, bFromLeftU, bFromLeftV, ..)`: the two principal
/// curvatures. Upstream ignores the status; the caller's locals start at `0.0`, so a
/// failed evaluation gives `(0.0, 0.0)`.
fn evaluate_principal_curvatures(
    k: &Kernel,
    surface: &Surface,
    uv: Point2,
    from_left_u: bool,
    from_left_v: bool,
) -> Result<(f64, f64)> {
    Ok(
        ignored(surface.evaluate_geometric(k, uv, side(from_left_u), side(from_left_v)))?
            .map_or((0.0, 0.0), |g| {
                (g.principle_curvature1, g.principle_curvature2)
            }),
    )
}

/// `crSurface.FindDegenParamForDirection(uv, dir, bDirFromPole, eDir, 0.0001)` with
/// its status ignored: the moved point, or `uv` when the call fails before moving it.
fn find_degen_param(
    k: &Kernel,
    surface: &Surface,
    uv: Point2,
    dir: Vec3,
    dir_from_pole: bool,
    singular_dir: SurfParamType,
) -> Result<Point2> {
    match surface.find_degen_param_for_direction(k, uv, dir, dir_from_pole, singular_dir, 0.0001) {
        Ok(d) => Ok(d.uv),
        Err(e) if e.is_unported_or_cancelled() => Err(e),
        Err(_) => Ok(uv),
    }
}

/// The drop's UV tolerances over the natural domain `natural` of `surface` (`dUVTolX`,
/// `dUVTolY` of `DropCurve`): `approx_tol_3d` over one plus the approximate first
/// derivative lengths. Within them a drop point is on the domain's ends (the seam of a
/// closed surface).
///
/// # Errors
///
/// Those of [`approx_derivative_lengths`].
pub(crate) fn seam_uv_tols(
    k: &Kernel,
    surface: &Surface,
    natural: &Extent2d,
    approx_tol_3d: f64,
) -> Result<(f64, f64)> {
    let project_size = approx_derivative_lengths(k, surface, natural)?;
    Ok((
        approx_tol_3d / (project_size.x + 1.0),
        approx_tol_3d / (project_size.y + 1.0),
    ))
}

/// The pole point `found` (the tangent match of [`find_degen_param`]) on the side of
/// the seam its curve is on (not upstream, WR-647). Where `surface` is closed in the
/// pole's free parameter (`singular_dir`, as `FindDegenParamForDirection` reads it) and
/// `found` is on one end of that interval within the drop's UV tolerance
/// ([`seam_uv_tols`]), it is on the seam, and the other end is the same meridian (the
/// same tangent direction and the same 3D point, the pole). The parameter is then the
/// other end when that end is in the drop domain `uv_domain` (within the tolerance) and
/// `found`'s end is not, or when both are and `reference` (the point the pole point
/// continues: the drop point, or the span's start) is on the other end within the
/// tolerance. Otherwise `found` unchanged.
///
/// # Errors
///
/// Those of the natural domain, [`seam_uv_tols`] and [`Surface::is_closed`]
/// ([`SolidError::Unported`] and cancellation; its other failures count as not
/// closed, as in `FindDegenParamForDirection`).
fn keep_seam_side(
    k: &Kernel,
    surface: &Surface,
    uv_domain: &Extent2d,
    reference: Point2,
    found: Point2,
    singular_dir: SurfParamType,
    approx_tol_3d: f64,
) -> Result<Point2> {
    let singular_u = singular_dir == SurfParamType::U;
    // (the free parameter as `FindDegenParamForDirection` takes it: u for a singular
    // u direction, else v)
    let free = |e: &Extent2d| {
        if singular_u {
            e.u_interval()
        } else {
            e.v_interval()
        }
    };
    let (s_ref, s_found) = if singular_u {
        (reference.x, found.x)
    } else {
        (reference.y, found.y)
    };
    let natural = surface.natural_uv_domain_with_nurb(k)?;
    let ivl = free(&natural);
    let (lo, hi) = (ivl.min(), ivl.max());
    let closed =
        ignored(surface.is_closed(k, &natural, singular_dir, None, true))?.is_some_and(|(c, _)| c);
    if !closed {
        return Ok(found);
    }
    let (tol_u, tol_v) = seam_uv_tols(k, surface, &natural, approx_tol_3d)?;
    let tol = if singular_u { tol_u } else { tol_v };
    let near = |s: f64, end: f64| (s - end).abs() <= tol;
    let (at, other) = if near(s_found, lo) && !near(s_found, hi) {
        (lo, hi)
    } else if near(s_found, hi) && !near(s_found, lo) {
        (hi, lo)
    } else {
        return Ok(found);
    };
    let drop = free(uv_domain);
    let inside = |s: f64| drop.min() - tol <= s && s <= drop.max() + tol;
    let to_other = if inside(other) {
        !inside(at) || (near(s_ref, other) && !near(s_ref, at))
    } else {
        false
    };
    if !to_other {
        return Ok(found);
    }
    Ok(if singular_u {
        Point2::new(other, found.y)
    } else {
        Point2::new(found.x, other)
    })
}

/// How dropping one curve point to the surface ended ([`DropPt::set_properties`],
/// [`DropPt::get_next_point`] and the drop loop's endpoint checks).
///
/// Each named variant is one upstream status; [`PointOutcome::Other`] keeps any other
/// status a failed callee carried (or a stale [`DropPt::drop_deriv_rtn`]), because the
/// drop records the status it gave up with in its failure record (`DropStop::Step`).
/// [`PointOutcome::from_status`] and [`PointOutcome::status`] are exact inverses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PointOutcome {
    /// The point dropped (`SM_SUCCESS`).
    Success,
    /// A general failure (`SM_ERR`).
    Failed,
    /// A callee refused its input (`SM_ERR_INVALID_INPUT`).
    InvalidInput,
    /// The start is on the boundary and leaving, an endpoint left the domain or is on
    /// an interior pole, or a seam correction is out of tolerance
    /// (`SM_ERR_OUTSIDE_OF_DOMAIN`).
    OutsideOfDomain,
    /// The curve point is not on the surface normal line within the tolerance
    /// (`SM_ERR_NOT_WITHIN_TOLERANCE`).
    NotWithinTolerance,
    /// A solve did not converge (`SM_ERR_NOT_CONVERGING`).
    NotConverging,
    /// The span start is outside the domain (`SM_ERR_BAD_SURFACE_POINT`).
    BadSurfacePoint,
    /// The curve tangent dropped to a bad surface tangent (`SM_ERR_BAD_TANGENT_DROP`).
    BadTangentDrop,
    /// Any other status, kept as its number (never one of the statuses above).
    Other(i32),
}

impl PointOutcome {
    /// The outcome an upstream status names.
    pub fn from_status(status: i32) -> Self {
        match status {
            SM_SUCCESS => Self::Success,
            SM_ERR => Self::Failed,
            SM_ERR_INVALID_INPUT => Self::InvalidInput,
            SM_ERR_OUTSIDE_OF_DOMAIN => Self::OutsideOfDomain,
            SM_ERR_NOT_WITHIN_TOLERANCE => Self::NotWithinTolerance,
            SM_ERR_NOT_CONVERGING => Self::NotConverging,
            SM_ERR_BAD_SURFACE_POINT => Self::BadSurfacePoint,
            SM_ERR_BAD_TANGENT_DROP => Self::BadTangentDrop,
            other => Self::Other(other),
        }
    }

    /// The upstream status of this outcome (the inverse of [`PointOutcome::from_status`]).
    pub fn status(self) -> i32 {
        match self {
            Self::Success => SM_SUCCESS,
            Self::Failed => SM_ERR,
            Self::InvalidInput => SM_ERR_INVALID_INPUT,
            Self::OutsideOfDomain => SM_ERR_OUTSIDE_OF_DOMAIN,
            Self::NotWithinTolerance => SM_ERR_NOT_WITHIN_TOLERANCE,
            Self::NotConverging => SM_ERR_NOT_CONVERGING,
            Self::BadSurfacePoint => SM_ERR_BAD_SURFACE_POINT,
            Self::BadTangentDrop => SM_ERR_BAD_TANGENT_DROP,
            Self::Other(status) => status,
        }
    }

    /// Whether the point dropped.
    pub fn is_success(self) -> bool {
        self == Self::Success
    }

    /// Whether the drop ended only off the normal line or unconverged: the outcomes an
    /// approximation recovery may keep.
    pub(crate) fn is_approximate(self) -> bool {
        matches!(self, Self::NotConverging | Self::NotWithinTolerance)
    }
}

/// The outcome upstream would store for a failed callee (see the module notes).
fn status_of(e: &SolidError) -> PointOutcome {
    if let Some(code) = e.upstream_status() {
        return PointOutcome::from_status(code);
    }
    match e {
        SolidError::InvalidInput { .. } | SolidError::PortInvariant { .. } => {
            PointOutcome::InvalidInput
        }
        _ => PointOutcome::Failed,
    }
}

impl DropPt {
    /// Sets every drop point property from `uv_pd[0]` (the surface drop point) and
    /// `crv_pd` (the curve point and derivatives) (`SetProperties`): the from-left
    /// flags, the surface point, normal and drop deviation, the boundary, seam and
    /// pole state, the UV tangent (the curve tangent dropped to the offset through
    /// the curve point, `offset`'s distance is set to that) and its quality. With
    /// `adjust_pole_pt`, a drop point on a pole first slides along the pole to match
    /// the curve tangent.
    ///
    /// Returns [`PointOutcome::Success`], [`PointOutcome::NotWithinTolerance`] (the
    /// curve point is not on the normal line within the tolerance) or
    /// [`PointOutcome::BadTangentDrop`] (or the outcome of a stale
    /// [`DropPt::drop_deriv_rtn`] when the tangent is not dropped again).
    ///
    /// # Errors
    ///
    /// `SM_ERR` for a zero curve tangent or one within 3 degrees of the normal
    /// (`good_drop` is cleared when it was set); those of the surface evaluations, the
    /// zone tolerance and `IsOnSeam`; [`SolidError::Unported`] (see the module notes).
    pub fn set_properties(
        &mut self,
        k: &Kernel,
        surface: &Surface,
        offset: &mut DropOffset,
        singularities: u32,
        approx_tol_3d: f64,
        uv_domain: &Extent2d,
        adjust_pole_pt: bool,
    ) -> Result<PointOutcome> {
        // param is on a pole - change it's UV pos so that the Crv1stDeriv lines up with
        // the sole SrfTangent
        let mut singular_direction = SurfParamType::U;
        self.beside_pole = false;
        let on_pole = singularities != SS_NONE && {
            let uv = self.uv_pd[0];
            let found = is_singularity(k, surface, uv, approx_tol_3d)?;
            singular_direction = found.1;
            let on_pole = offset.on_pole(k, surface, uv, found, None, approx_tol_3d)?;
            self.beside_pole = found.0 && !on_pole;
            on_pole
        };
        self.on_pole = Some(on_pole);
        if on_pole && self.degen_curve != Some(true) && adjust_pole_pt {
            // find degenParam value at a singularity that matches the dropCurve UV
            // direction
            let found = find_degen_param(
                k,
                surface,
                self.uv_pd[0],
                self.crv_pd[1],
                true,
                singular_direction,
            )?;
            // not upstream (WR-647): on the seam, on the side the drop point is on
            self.uv_pd[0] = keep_seam_side(
                k,
                surface,
                uv_domain,
                self.uv_pd[0],
                found,
                singular_direction,
                approx_tol_3d,
            )?;
        }

        // not upstream: a drop point within the parameter zero of a C0 knot line across
        // which the surface is smooth is on the line, where the evaluations below
        // answer from the side asked
        (self.uv_pd[0], self.on_knot_line) = offset.knot_lines.settle(k, surface, self.uv_pd[0])?;

        // Surface pos and Srf U and V Derivs
        let (mut p3d, mut srf_du, mut srf_dv) =
            surface.evaluate_1st_derivatives(k, self.uv_pd[0], true, true)?;

        // set m_bFromLeftU and m_bFromLeftV
        let mut from_left_u = srf_du.dot(self.crv_pd[1]) >= 0.0;
        let mut from_left_v = srf_dv.dot(self.crv_pd[1]) >= 0.0;

        // not upstream: on a C0 knot line the side is the one the UV curve runs to, the
        // sign of its u' (or v'). The sign of Su . C' above is that sign only where Su
        // and Sv are perpendicular.
        let [on_u_line, on_v_line] = self.on_knot_line;
        let on_knot_line = on_u_line || on_v_line;
        if on_knot_line {
            let uv_tangent = ignored(drop_vectors(srf_du, srf_dv, &[self.crv_pd[1]]))?
                .and_then(|d| d.first().copied());
            if let Some(uv_tangent) = uv_tangent {
                if on_u_line {
                    from_left_u = uv_tangent.x >= 0.0;
                }
                if on_v_line {
                    from_left_v = uv_tangent.y >= 0.0;
                }
            }
        }
        self.from_left_u = Some(from_left_u);
        self.from_left_v = Some(from_left_v);
        self.pd_3d[0] = p3d;

        // reevaluate when on knot boundaries as needed
        if !from_left_u || !from_left_v {
            (p3d, srf_du, srf_dv) =
                surface.evaluate_1st_derivatives(k, self.uv_pd[0], from_left_u, from_left_v)?;
            self.pd_3d[0] = p3d;
        }

        // SurfaceNormal at DropPoint
        self.srf_normal =
            surface.evaluate_normal(k, self.uv_pd[0], side(from_left_u), side(from_left_v))?;
        let start_gap = self.crv_pd[0] - self.pd_3d[0];

        // UDir tolerance
        let interval_u = uv_domain.u_interval();
        let interval_v = uv_domain.v_interval();
        let zone_tol = zone_tol_3d(k, surface)?;
        let zone_tol_2d_u =
            map_to_2d_dir(k, zone_tol, self.uv_pd[0], Vec2::new(1.0, 0.0), surface)?;
        let zone_tol_2d_v =
            map_to_2d_dir(k, zone_tol, self.uv_pd[0], Vec2::new(0.0, 1.0), surface)?;
        let limit_rad = deg_to_rad(30.0);

        // Classify DropPoint against UVDomain
        self.on_boundary = Some(false);
        self.leaving_domain = Some(false);
        self.entering_domain = Some(false);
        self.on_seam = Some(false);

        // When on U Boundary - set DropPoint Boundary State
        if self.uv_pd[0].x < interval_u.min() + zone_tol_2d_u
            || self.uv_pd[0].x > interval_u.max() - zone_tol_2d_u
        {
            // remember on boundary
            self.on_boundary = Some(true);
            let seam = is_on_seam(k, surface, self.uv_pd[0], approx_tol_3d)?;
            self.on_seam = Some(self.on_seam == Some(true) || seam);

            // Crv and Srf 1st derivative lengths
            let srf_len_sq = srf_du.length_squared();
            let crv_len_sq = self.crv_pd[1].length_squared();

            // when 1st derivs are nonZero
            if !(on_pole && (singularities & (SS_VMIN | SS_VMAX)) != 0)
                && (srf_len_sq * crv_len_sq > EFF_ZERO_SQ)
            {
                let mut ccw_rad = self.srf_normal.ccw_angle_between(srf_dv, self.crv_pd[1])?;
                if ccw_rad < 0.0 {
                    // This returns [-Pi, Pi]. [B260]
                    ccw_rad += 2.0 * PI;
                }

                // when on min boundary (dU points into surf)
                if self.uv_pd[0].x < interval_u.min() + zone_tol_2d_u {
                    self.leaving_domain = Some(is_between(ccw_rad, limit_rad, PI - limit_rad));
                    self.entering_domain =
                        Some(is_between(ccw_rad, PI + limit_rad, 2.0 * PI - limit_rad));
                } else {
                    // on max boundary (dU points out of surf)
                    self.leaving_domain =
                        Some(is_between(ccw_rad, PI + limit_rad, 2.0 * PI - limit_rad));
                    self.entering_domain = Some(is_between(ccw_rad, limit_rad, PI - limit_rad));
                }
            }
        }

        // When On V Boundary - set DropPoint Boundary State
        if (self.uv_pd[0].y < interval_v.min() + zone_tol_2d_v)
            || (self.uv_pd[0].y > interval_v.max() - zone_tol_2d_v)
        {
            // remember on boundary
            self.on_boundary = Some(true);
            let seam = is_on_seam(k, surface, self.uv_pd[0], approx_tol_3d)?;
            self.on_seam = Some(self.on_seam == Some(true) || seam);

            // Crv and Srf 1st derivative lengths
            let srf_len_sq = srf_dv.length_squared();
            let crv_len_sq = self.crv_pd[1].length_squared();

            if !(on_pole && (singularities & (SS_UMIN | SS_UMAX)) != 0)
                && (srf_len_sq * crv_len_sq > EFF_ZERO_SQ)
            {
                let mut ccw_rad = self.srf_normal.ccw_angle_between(srf_du, self.crv_pd[1])?;
                if ccw_rad < 0.0 {
                    // This returns [-Pi, Pi]. [B260]
                    ccw_rad += 2.0 * PI;
                }

                // when on min boundary (dV points into surf)
                if self.uv_pd[0].y < interval_v.min() + zone_tol_2d_v {
                    self.leaving_domain =
                        Some(is_between(ccw_rad, PI + limit_rad, 2.0 * PI - limit_rad));
                    self.entering_domain = Some(is_between(ccw_rad, limit_rad, PI - limit_rad));
                } else {
                    // on max boundary (dV points out of surf)
                    self.leaving_domain = Some(is_between(ccw_rad, limit_rad, PI - limit_rad));
                    self.entering_domain =
                        Some(is_between(ccw_rad, PI + limit_rad, 2.0 * PI - limit_rad));
                }
            }
        }
        let on_boundary = self.on_boundary == Some(true);

        // save the curve/Surface drop distance and deviation (distance from
        // SurfNormalLine to CurvePoint)
        let (approx_dev, drop_param) =
            line_point_distance(self.pd_3d[0], self.srf_normal, self.crv_pd[0]);
        self.approx_dev = approx_dev;
        self.drop_to_surf = drop_param; // was:   sStartGap.Length()   [B488]

        // A drop is good if the original point being dropped is within a tolerant shape
        // of the SrfNormalLine
        let scaled_tol = (if self.drop_to_surf < 1.0 {
            1.0
        } else {
            self.drop_to_surf
        }) * approx_tol_3d;
        let mut good_drop = self.approx_dev < scaled_tol;

        // when the Drop is not good and not on the boundary
        if !on_boundary && !good_drop {
            // when drop deviation is huge - don't bother with this check
            if self.approx_dev < 1000.0 * scaled_tol {
                // get the surface principle curvatures (status ignored upstream)
                let (curv1, curv2) = evaluate_principal_curvatures(
                    k,
                    surface,
                    self.uv_pd[0],
                    from_left_u,
                    from_left_v,
                )?;

                // center of curvature for both principle curvatures
                let center1 = self.pd_3d[0] + self.srf_normal * curv1;
                let center2 = self.pd_3d[0] + self.srf_normal * curv2;
                let pt_to_center1 = (center1 - self.crv_pd[0]).length();
                let pt_to_center2 = (center2 - self.crv_pd[0]).length();

                // get max scaling due to surface curvature
                let curv_scaling = max3(
                    curv1.abs() * pt_to_center1,
                    curv2.abs() * pt_to_center2,
                    5.0,
                );

                // reevaluate the quality of the drop
                good_drop = self.approx_dev < curv_scaling * approx_tol_3d;
            }
        }
        self.good_drop = Some(good_drop);

        // can't drop zero length Crv1stDeriv vectors when m_bDegenCurve is FALSE
        let crv_speed = self.crv_pd[1].length();
        if crv_speed < EFF_ZERO && self.degen_curve == Some(false) {
            // inform the public (when the drop was good) either way it is SM_ERR
            self.good_drop = Some(false);
            return Err(SolidError::intersect(
                OP_SET,
                IntersectFailure::DegenerateTangent,
            ));
        }

        // when m_bDegenCurve != TRUE
        if self.degen_curve != Some(true) {
            // can't drop Crv1stDeriv vectors parallel to m_SrfNormal (degenerate case)
            // (no angle: a zero tangent or normal, which upstream reads as 0 degrees; the
            // angle's error stays the cause, rule 6)
            let stop = match self.srf_normal.angle_between(self.crv_pd[1]) {
                Ok(rad) => Some(rad_to_deg(rad))
                    .filter(|degrees| *degrees < 3.0)
                    .map(|degrees| {
                        Failure::new(OP_SET, IntersectFailure::TangentAlongNormal { degrees })
                    }),
                Err(e) => {
                    Some(Failure::new(OP_SET, IntersectFailure::DegenerateTangent).caused_by(e))
                }
            };
            if let Some(stop) = stop {
                self.good_drop = Some(false);
                return Err(stop.into_error());
            }
        }

        // Set rOffset.OffsetDist = crv/srf startSpan gap size in m_SrfNormal direction
        let offset_dist = start_gap.dot(self.srf_normal);
        offset.set_offset_distance(offset_dist);

        // Get SrfSpanStart 1stDeriv - drop CrvSpanStart 1stDeriv to OffsetSurface
        // TangentPlane at m_UVPD (For NonDegenCurve)
        if self.degen_curve == Some(false) {
            self.uv_pd[0] = uv_domain.clamp_point(self.uv_pd[0]); // note: perhaps no longer needed. [061001]
            self.uv_pd[1] = DropOffset::drop_vectors(
                offset,
                k,
                surface,
                self.uv_pd[0],
                from_left_u,
                from_left_v,
                self.crv_pd[1],
                on_knot_line,
            )?;
        }

        // when DropPoint is on a pole - set DropPoint[UV 1stDeriv] Degen Param to 0
        if on_pole {
            // Just set undef param to 0: no 'sideways' movement at singularity.
            if singular_direction == SurfParamType::U {
                self.uv_pd[1].x = 0.0;
            } else {
                self.uv_pd[1].y = 0.0;
            }
        }

        // report the quality of the drop - compare the surface directions tangent with
        // the curve tangent
        if self.degen_curve != Some(true) {
            if !self.uv_pd[1].is_zero(EFF_ZERO) {
                // (status ignored upstream: a failed evaluation, e.g. the offset at a
                // pole, leaves `sOffsetPD` at its default `SM_UNDEF_DOUBLE` values)
                let [_, mut offset_d1] = ignored(DropOffset::evaluate_directional_derivs(
                    offset,
                    k,
                    surface,
                    self.uv_pd[0],
                    self.uv_pd[1],
                    from_left_u,
                    from_left_v,
                    on_knot_line,
                ))?
                .unwrap_or([Point3::UNDEF; 2]);
                let uv_speed = self.uv_pd[1].length();
                offset_d1 = uv_speed * offset_d1;

                // project Crv1stDir to plane perp to SurfaceNormal vector
                let crv_proj_1st_deriv = self.crv_pd[1].project_to_plane(self.srf_normal);

                // angle between Crv and SrfNormal
                let normal_to_crv_ang_rad =
                    self.crv_pd[1].angle_between(self.srf_normal).unwrap_or(0.0);
                self.normal_to_crv_ang_deg = rad_to_deg(normal_to_crv_ang_rad);

                // angle between Crv and Srf 1stDerivs
                let offset_to_crv_ang_rad =
                    crv_proj_1st_deriv.angle_between(offset_d1).unwrap_or(0.0);
                self.srf_to_crv_ang_deg = rad_to_deg(offset_to_crv_ang_rad);

                // size ratios
                let srf_speed = offset_d1.length();
                let proj_crv_speed = crv_proj_1st_deriv.length();
                self.srf_to_crv_speed_ratio = if proj_crv_speed > EFF_ZERO {
                    srf_speed / proj_crv_speed
                } else if srf_speed < EFF_ZERO {
                    1.0
                } else {
                    10000.0
                };

                // now project the UV vector to 3d through the surface
                self.pd_3d[1] = srf_du * self.uv_pd[1].x + srf_dv * self.uv_pd[1].y;
            }

            self.drop_deriv_rtn = if self.is_good_tangent_drop(Some(on_pole)) {
                SM_SUCCESS
            } else {
                SM_ERR_BAD_TANGENT_DROP
            };
        }

        // all done
        Ok(if good_drop {
            PointOutcome::from_status(self.drop_deriv_rtn)
        } else {
            PointOutcome::NotWithinTolerance
        })
    }

    /// Finds the span end drop point `end` at curve parameter `end_t` from this span
    /// start drop point while respecting seams and poles (`GetNextPoint`): a quadratic
    /// Taylor guess, a local drop of the curve point (then a global one when the first
    /// fails its tests), a seam-side correction and [`DropPt::set_properties`] with the
    /// curve tangent reversed (so the from-left flags look into the span). `end` is
    /// reset first; `pole_points` are the surface's pole points when known.
    ///
    /// Returns [`PointOutcome::Success`], [`PointOutcome::BadSurfacePoint`] (the start
    /// is outside `uv_domain`), [`PointOutcome::OutsideOfDomain`] (the start is on the
    /// boundary and leaving, or a seam correction is out of tolerance),
    /// [`PointOutcome::NotWithinTolerance`], [`PointOutcome::BadTangentDrop`], or the
    /// outcome of the last [`DropPt::set_properties`] (see the module notes).
    ///
    /// # Errors
    ///
    /// Those of the curve evaluation and the point solves (`SM_ERR` when the local
    /// solve finds nothing), the start surface evaluation (ignored upstream, see the
    /// module notes) and the seam check's evaluations; [`SolidError::Unported`].
    pub fn get_next_point(
        &self,
        k: &Kernel,
        surface: &Surface,
        offset: &mut DropOffset,
        singularities: u32,
        pole_points: Option<&[Point3]>,
        uv_domain: &Extent2d,
        srf_closure: SurfParamType,
        curve: &Curve,
        approx_tol_3d: f64,
        end_t: f64,
        end: &mut Self,
    ) -> Result<PointOutcome> {
        // Not upstream: a drop that subdivides without end is stopped by the caller's token
        // (a work limit, or a cancelled job); upstream has no such check.
        k.check_cancelled(OP_NEXT)?;
        let start = self;

        // init return values
        let mut ret = PointOutcome::Failed;
        end.set_uninitialized();
        end.t = end_t;
        end.degen_curve = start.degen_curve;

        // UDir tolerance
        let interval_u = uv_domain.u_interval();
        let interval_v = uv_domain.v_interval();
        let scaled_zero_u = EFF_ZERO * (1.0 + interval_u.length());
        let scaled_zero_v = EFF_ZERO * (1.0 + interval_v.length());

        // quit when rStart.m_UVPD[0] is not in UVDomain
        if !uv_domain.contains_point(start.uv_pd[0], max2(scaled_zero_u, scaled_zero_v)) {
            return Ok(PointOutcome::BadSurfacePoint);
        }

        // quit when rStart is on boundary and DropCurve is walking out of domain
        if start.on_boundary != Some(false) && start.leaving_domain != Some(false) {
            return Ok(PointOutcome::OutsideOfDomain);
        }

        // get StartPoint Surf DU, DV, DUU, DVV, DUV values (status ignored upstream)
        let [_, srf_u, srf_v, srf_uv, srf_uu, srf_vv] = surface.evaluate_2nd_derivatives(
            k,
            start.uv_pd[0],
            start.from_left_u != Some(false),
            start.from_left_v != Some(false),
        )?;

        // Guess SpanEnd[UV] with quadratic Taylor step
        let ut = start.uv_pd[1].x; // just renaming...
        let vt = start.uv_pd[1].y;

        // solve for UVtt from: Su*UVtt.x + Sv*UVtt.y = Ctt - [ Suu*Ut^2 + 2*Suv*Ut*Vt + Svv*Vt^2 ]
        let second_deriv_quantity = srf_uu * ut * ut + 2.0 * srf_uv * ut * vt + srf_vv * vt * vt;
        let rhs = start.crv_pd[2] - second_deriv_quantity;
        let uv_tt = vec_lin_comb_two_vectors(srf_u, srf_v, rhs).unwrap_or(Vec2::new(0.0, 0.0));

        // calc GuessSpanEnd[UV] with Taylor step from SpanStart[UV UV1stDeriv UV2ndDeriv]
        let delta_t = end.t - start.t;
        end.uv_pd[0] = start.uv_pd[0] + delta_t * start.uv_pd[1]; // first-order Taylor
        end.uv_pd[0] += uv_tt * (delta_t * delta_t / 2.0); // add second-order Taylor

        // Avoid bad SpanEnd[UV] guesses (common near poles with rapidly changing Surf
        // Deriv values).
        let delta_uv = end.uv_pd[0] - start.uv_pd[0];
        let uv_size = uv_domain.size();
        if delta_uv.x.abs() > 1.5 * uv_size.x || delta_uv.y.abs() > 1.5 * uv_size.y {
            end.uv_pd[0] = start.uv_pd[0];
        }

        // clamp GuessSpanEnd[UV]
        end.uv_pd[0] = uv_domain.clamp_point(end.uv_pd[0]);

        // get SpanEnd[CrvPt Crv1stDeriv]
        let crv = curve.evaluate(k, end.t, 2, false, true)?;
        for (dst, src) in end.crv_pd.iter_mut().zip(crv.iter()) {
            *dst = *src;
        }

        // find SpanEnd[UV] by dropping SpanEnd[CrvPt] to Surface starting iter at
        // GuessSpanEnd[UV].
        let (found_answer, local_uv) =
            local_point_solve(k, surface, uv_domain, end.crv_pd[0], end.uv_pd[0])?;

        // MINIMIZE should always find some solution (none found: rule 7).
        if !found_answer {
            return Err(SolidError::intersect(OP_NEXT, IntersectFailure::NoFoot));
        }

        // load SpanEnd[UV] from DropPoint(SpandEnd[CrvPt]) solution
        let mut solution = local_uv;
        end.uv_pd[0] = solution;

        let mut ii = 0;
        while ii < 2 && !ret.is_success() {
            // if iter 2: try again with GlobalPointSolve DropPoint
            if ii == 1 {
                // temporarily set owner to null to prevent solver from seeing Face edges.
                // (upstream nulls the owner of the surface itself: an exact evaluation
                // copy, since `Clone` runs the copy constructor's knot fix-up)
                let mut unowned = surface.clone_for_evaluation()?;
                let _ = unowned.set_owner(None);

                // drop sCrvSpanEndPt to surface with GlobalPointSolve
                let solutions: SolutionArray<NoObject> = unowned.global_point_solve(
                    k,
                    Some(NoObject),
                    uv_domain,
                    SolverOperation::Minimize,
                    end.crv_pd[0],
                    EFF_ZERO,
                    None,
                    SolutionRequested::All,
                )?;

                // save best solution (closest to orig parameterSpace estimate)
                let mut small_diff = 0.0;
                for (jj, tmp_sol) in solutions.as_slice().iter().enumerate() {
                    let su = tmp_sol.start.parameters.first().copied().unwrap_or(0.0);
                    let sv = tmp_sol.start.parameters.get(1).copied().unwrap_or(0.0);

                    // distance between this solution and orig parameter estimate
                    let diff = (su - end.uv_pd[0].x).abs() + (sv - end.uv_pd[0].y).abs();

                    // save best solution
                    if jj == 0
                        || (diff < small_diff && tmp_sol.start.solution_value < approx_tol_3d)
                    {
                        small_diff = diff;
                        solution = Point2::new(su, sv);
                    }
                }

                // quit when Global Drop was no different than local drop
                if end.uv_pd[0].closer_than(EFF_ZERO, solution) {
                    break;
                }
            }

            // set SpanEnd[UV] = drop SpanEnd[CrvPt] to Surface
            end.uv_pd[0] = solution;

            // When SpanEnd[UV] is on a pole - adjust it's singular param value [061001]
            let found = match pole_points {
                Some(poles) => is_singularity_with_poles(
                    k,
                    surface,
                    end.uv_pd[0],
                    singularities,
                    poles,
                    approx_tol_3d,
                )?,
                None => is_singularity(k, surface, end.uv_pd[0], approx_tol_3d)?,
            };
            let singular_direction = found.1;
            // not upstream (#29854): only at the pole
            let poles = pole_points
                .and_then(|p| <&[Point3; 4]>::try_from(p).ok())
                .map(|p| (singularities, p));
            if offset.on_pole(k, surface, end.uv_pd[0], found, poles, approx_tol_3d)? {
                let found = find_degen_param(
                    k,
                    surface,
                    end.uv_pd[0],
                    end.crv_pd[1],
                    false,
                    singular_direction,
                )?;
                // not upstream (WR-647): on the seam, on the span start's side
                end.uv_pd[0] = keep_seam_side(
                    k,
                    surface,
                    uv_domain,
                    start.uv_pd[0],
                    found,
                    singular_direction,
                    approx_tol_3d,
                )?;
            }

            // Correct an ambiguous seam-side choice only within the 3D tolerance.
            // A larger correction rejects this candidate without moving the endpoint.
            match start.check_seam_jump(k, surface, srf_closure, approx_tol_3d, end) {
                Ok(()) => {}
                Err(e) if e.upstream_status() == Some(SM_ERR_OUTSIDE_OF_DOMAIN) => {
                    return Ok(PointOutcome::OutsideOfDomain)
                }
                Err(e) => return Err(e),
            }

            // get SpanEnd[OtherValues] from SpanEnd[CrvPD and UV[0]]
            end.crv_pd[1] = -end.crv_pd[1];
            ret = match end.set_properties(
                k,
                surface,
                offset,
                singularities,
                approx_tol_3d,
                uv_domain,
                false,
            ) {
                Ok(code) => code,
                Err(e) if e.is_unported_or_cancelled() => return Err(e),
                Err(e) => status_of(&e),
            };

            // when Properties are set - negate the tangent direction a second time
            if ret != PointOutcome::Failed {
                end.crv_pd[1] = -end.crv_pd[1];
                end.uv_pd[1] = -end.uv_pd[1];
                // gwc: why not rEnd.m_3dPD[1] as well?
                if end.on_boundary != Some(false) {
                    // negate entering/leaving when leaving or entering domain - leave
                    // alone when running along domain
                    if end.leaving_domain != Some(false) {
                        end.leaving_domain = Some(false);
                        end.entering_domain = Some(true);
                    } else if end.entering_domain != Some(false) {
                        end.leaving_domain = Some(true);
                        end.entering_domain = Some(false);
                    }
                }
            }
            ii += 1;
        }

        // all done
        Ok(ret)
    }
}

/// Makes a degree 3 piecewise Bezier UV curve (knot multiplicities `[4 3 .. 3 4]`) of
/// the control polygon `ctrl_poly` and the breakpoints `knots`, adds it to `curves`
/// and empties both arrays (`sm_FlushCrv`); does nothing without knots. The polygon is
/// first fixed up against `uv_domain` ([`fix_boundary_curves`]); when that changes it,
/// `fix_bc_change` is set (`rbFixBCChange`, only ever set, also when the curve then
/// cannot be made).
///
/// # Errors
///
/// Those of [`fix_boundary_curves`] and [`BSplineCurve::create_canonical`] (the arrays
/// are then kept).
pub fn flush_curve(
    uv_domain: &Extent2d,
    ctrl_poly: &mut Vec<Point3>,
    knots: &mut Vec<f64>,
    uv_tol_x: f64,
    uv_tol_y: f64,
    curves: &mut Vec<BSplineCurve>,
    fix_bc_change: &mut bool,
) -> Result<()> {
    flush_curve_bounded(
        uv_domain,
        ctrl_poly,
        knots,
        uv_tol_x,
        uv_tol_y,
        curves,
        fix_bc_change,
        None,
    )
}

/// [`flush_curve`] with the polygon fixed up by
/// [`super::boundary_moves::fix_boundary_curves_bounded`] where `bound` is given (not
/// upstream: a B-spline surface's drop, with the kernel whose cancel token it polls), by
/// [`fix_boundary_curves`] otherwise.
///
/// # Errors
///
/// As [`flush_curve`]; those of [`super::boundary_moves::fix_boundary_curves_bounded`].
#[allow(clippy::too_many_arguments)] // `sm_FlushCrv` and the bound
pub fn flush_curve_bounded(
    uv_domain: &Extent2d,
    ctrl_poly: &mut Vec<Point3>,
    knots: &mut Vec<f64>,
    uv_tol_x: f64,
    uv_tol_y: f64,
    curves: &mut Vec<BSplineCurve>,
    fix_bc_change: &mut bool,
    bound: Option<(&Kernel, &MoveBound)>,
) -> Result<()> {
    flush_curve_with_policy(
        uv_domain,
        ctrl_poly,
        knots,
        uv_tol_x,
        uv_tol_y,
        curves,
        fix_bc_change,
        bound.map_or(BoundaryPolicy::Unbounded, |(k, b)| {
            BoundaryPolicy::Bounded(k, b)
        }),
    )
}

/// How a traced UV polynomial may be changed before it is stored.
#[derive(Clone, Copy)]
pub(crate) enum BoundaryPolicy<'a> {
    /// The original boundary fix-up, for surfaces without a procedural definition.
    Unbounded,
    /// Boundary moves enclosed on the surface's net.
    Bounded(&'a Kernel, &'a MoveBound),
    /// The fix-ups for a curve the others refuse ([`before`]), bounded where a bound is given.
    Before(Option<(&'a Kernel, &'a MoveBound)>),
    /// Keep the Hermite jets and prove the whole polynomial stays in the domain.
    Preserve,
}

/// A cubic lies in the convex hull of its four control points. Testing every point
/// of the piecewise cubic polygon therefore proves containment of every span,
/// without snapping its endpoints or changing its tangents (#17016).
fn prove_uv_domain(polygon: &[Point3], domain: &Extent2d) -> Result<()> {
    let lo = domain.min();
    let hi = domain.max();
    if ![lo.x, lo.y, hi.x, hi.y].iter().all(|x| x.is_finite())
        || polygon.iter().any(|p| {
            !p.x.is_finite()
                || !p.y.is_finite()
                || !p.z.is_finite()
                || !domain.contains_point(Point2::new(p.x, p.y), 0.0)
        })
    {
        return Err(SolidError::intersect_uv_polygon_not_in_domain(OP_ADD));
    }
    Ok(())
}

#[cfg(test)]
thread_local! {
    pub(crate) static REFUSE_AFTER_PIECE: std::cell::Cell<Option<(usize,IntersectFailure)>> = const {std::cell::Cell::new(None)};
}

/// Flush with an explicit construction policy, including an unchanged, domain-proved
/// Hermite polynomial for a surface evaluated from its procedural definition.
pub(crate) fn flush_curve_with_policy(
    uv_domain: &Extent2d,
    ctrl_poly: &mut Vec<Point3>,
    knots: &mut Vec<f64>,
    uv_tol_x: f64,
    uv_tol_y: f64,
    curves: &mut Vec<BSplineCurve>,
    fix_bc_change: &mut bool,
    policy: BoundaryPolicy<'_>,
) -> Result<()> {
    // no work: no knots
    let num_knots = knots.len();
    if num_knots == 0 {
        return Ok(());
    }

    #[cfg(test)]
    if let Some((_, reason)) = REFUSE_AFTER_PIECE
        .get()
        .filter(|(count, _)| *count == curves.len())
    {
        REFUSE_AFTER_PIECE.set(None);
        return Err(SolidError::intersect(OP_ADD, reason));
    }

    // postprocess the curve (not upstream: bounded moves where the surface allows it)
    let fixed = match policy {
        BoundaryPolicy::Bounded(k, b) => {
            let fixed =
                fix_boundary_curves_bounded(k, ctrl_poly, knots, uv_domain, uv_tol_x, uv_tol_y, b)?;
            b.clear_proved_span();
            fixed
        }
        BoundaryPolicy::Unbounded => fix_boundary_curves(ctrl_poly, uv_domain, uv_tol_x, uv_tol_y)?,
        BoundaryPolicy::Before(Some((k, b))) => {
            let fixed = before::fix_boundary_curves_bounded(
                k, ctrl_poly, knots, uv_domain, uv_tol_x, uv_tol_y, b,
            )?;
            b.clear_proved_span();
            fixed
        }
        BoundaryPolicy::Before(None) => {
            before::fix_boundary_curves(ctrl_poly, uv_domain, uv_tol_x, uv_tol_y)?
        }
        BoundaryPolicy::Preserve => {
            prove_uv_domain(ctrl_poly, uv_domain)?;
            false
        }
    };
    if fixed {
        *fix_bc_change = true;
    }

    // for every knot - set knot multiplicy = [ 4 3 3 ... 4]
    let mut knot_mult: Vec<usize> = knots.iter().map(|_| 3).collect();
    if let Some(m) = knot_mult.first_mut() {
        *m = 4;
    }
    if let Some(m) = knot_mult.last_mut() {
        *m = 4;
    }

    // create degree 3 piecewise BSpline (C1 at a knot whose two spans share their
    // tangent; a corner where they do not, on a C0 knot line of the surface)
    let new_bsp = BSplineCurve::create_canonical(&CanonicalData {
        dim: 2,
        degree: 3,
        control_points: ctrl_poly,
        form: BSplineCurveForm::Unspecified,
        knot_multiplicities: &knot_mult,
        knots,
        knot_type: KnotType::Unspecified,
        weights: None,
        trim: None,
    })?;

    // set output
    curves.push(new_bsp);
    knots.clear();
    ctrl_poly.clear();

    // all done
    Ok(())
}

/// Adds the cubic Bezier UV span from `start` to `end` (the Hermite span of their UV
/// points and tangents scaled to the parameter step) to the growing control polygon
/// `ctrl_poly` and breakpoints `knots` (`sm_AddToCurve`). A span that is not
/// continuous with the growing curve (in parameter or in UV) or of zero length first
/// flushes it ([`flush_curve`]); a zero length span is then skipped. At a pole, a
/// dog-legged span is straightened along the singular boundary. A flush that changes
/// the polygon sets `fix_bc_change` (`rbFixBCChange`, only ever set).
///
/// # Errors
///
/// `SM_ERR` once the polygon has [`MAX_CTRL_POINTS`] points (the span is added);
/// those of [`flush_curve`]; [`SolidError::Unported`] for the singular direction of a
/// non-planar pole.
pub fn add_to_curve(
    k: &Kernel,
    surface: &Surface,
    uv_domain: &Extent2d,
    start: &DropPt,
    end: &DropPt,
    ctrl_poly: &mut Vec<Point3>,
    knots: &mut Vec<f64>,
    approx_tol_3d: f64,
    uv_tol_x: f64,
    uv_tol_y: f64,
    curves: &mut Vec<BSplineCurve>,
    fix_bc_change: &mut bool,
) -> Result<()> {
    add_to_curve_bounded(
        k,
        surface,
        uv_domain,
        start,
        end,
        ctrl_poly,
        knots,
        approx_tol_3d,
        uv_tol_x,
        uv_tol_y,
        curves,
        fix_bc_change,
        None,
    )
}

/// A candidate for a nearly collapsed side whose tiny derivative produces an
/// out-of-domain interior control. The caller must check its image against the
/// input curve before using it: a control off the pole can move in 3D.
pub(crate) fn near_pole_polygon(
    k: &Kernel,
    surface: &Surface,
    uv_domain: &Extent2d,
    start: &DropPt,
    end: &DropPt,
    approx_tol_3d: f64,
) -> Result<Option<[Point2; 4]>> {
    let scale = end.t - start.t;
    if scale < EFF_ZERO {
        return Ok(None);
    }
    let p1 = start.uv_pd[0];
    let p4 = end.uv_pd[0];
    let p2 = p1 + (start.uv_pd[1] * scale) / 3.0;
    let p3 = p4 - (end.uv_pd[1] * scale) / 3.0;
    // The established dog-leg construction handles ends already traced as poles.
    if (start.on_pole != Some(false) || end.on_pole != Some(false))
        && is_dog_leg(p1, p2, p3, p4, 35.0, 45.0)
    {
        return Ok(None);
    }
    let (min, max) = (uv_domain.min(), uv_domain.max());
    for (at_start, end_pt, inner, beside_pole) in [
        (true, p1, p2, start.beside_pole),
        (false, p4, p3, end.beside_pole),
    ] {
        // not upstream (#29854): off the pole, moving the end along the side moves it on the
        // surface
        if beside_pole || uv_domain.contains_point(inner, 0.0) {
            continue;
        }
        let (singular, direction) = is_singularity(k, surface, end_pt, approx_tol_3d)?;
        let out_along = match direction {
            SurfParamType::U => inner.x < min.x || inner.x > max.x,
            SurfParamType::V => inner.y < min.y || inner.y > max.y,
            _ => false,
        };
        if singular && out_along {
            return Ok(Some(straighten_pole([p1, p2, p3, p4], at_start, direction)));
        }
    }
    Ok(None)
}

/// Line up the endpoint on the pole and its adjacent control with the controls
/// at the other end, along the varying coordinate of the pole.
pub(crate) fn straighten_pole(
    [mut p1, mut p2, mut p3, mut p4]: [Point2; 4],
    at_start: bool,
    direction: SurfParamType,
) -> [Point2; 4] {
    if direction == SurfParamType::U {
        if at_start {
            p1.x = p4.x;
            p2.x = p3.x;
        } else {
            p4.x = p1.x;
            p3.x = p2.x;
        }
    } else if at_start {
        p1.y = p4.y;
        p2.y = p3.y;
    } else {
        p4.y = p1.y;
        p3.y = p2.y;
    }
    [p1, p2, p3, p4]
}

/// [`add_to_curve`] whose flush fixes the polygon up as [`flush_curve_bounded`] does with
/// `bound` (not upstream). The span's own pole straightening (a span starting or ending on
/// a pole whose polygon is a dog-leg moves its pole end along the pole, upstream's code
/// below) happens before the polygon is fixed up and is not bounded: `bound` covers only
/// the boundary moves of [`super::boundary_moves::fix_boundary_curves_bounded`].
///
/// # Errors
///
/// As [`add_to_curve`].
#[allow(clippy::too_many_arguments)] // `sm_AddToCurve` and the bound
pub fn add_to_curve_bounded(
    k: &Kernel,
    surface: &Surface,
    uv_domain: &Extent2d,
    start: &DropPt,
    end: &DropPt,
    ctrl_poly: &mut Vec<Point3>,
    knots: &mut Vec<f64>,
    approx_tol_3d: f64,
    uv_tol_x: f64,
    uv_tol_y: f64,
    curves: &mut Vec<BSplineCurve>,
    fix_bc_change: &mut bool,
    bound: Option<&MoveBound>,
) -> Result<()> {
    add_to_curve_with_policy(
        k,
        surface,
        uv_domain,
        start,
        end,
        ctrl_poly,
        knots,
        approx_tol_3d,
        uv_tol_x,
        uv_tol_y,
        curves,
        fix_bc_change,
        bound.map_or(BoundaryPolicy::Unbounded, |b| BoundaryPolicy::Bounded(k, b)),
    )
}

/// Add the tested Hermite span with the same policy used by every intermediate
/// and final flush. The preserve policy also forbids the pole dog-leg edit and
/// endpoint clamping: every emitted point belongs to the tested polynomial.
pub(crate) fn add_to_curve_with_policy(
    k: &Kernel,
    surface: &Surface,
    uv_domain: &Extent2d,
    start: &DropPt,
    end: &DropPt,
    ctrl_poly: &mut Vec<Point3>,
    knots: &mut Vec<f64>,
    approx_tol_3d: f64,
    uv_tol_x: f64,
    uv_tol_y: f64,
    curves: &mut Vec<BSplineCurve>,
    fix_bc_change: &mut bool,
    policy: BoundaryPolicy<'_>,
) -> Result<()> {
    add_span_with_policy(
        k,
        surface,
        uv_domain,
        start,
        end,
        end.t - start.t,
        None,
        ctrl_poly,
        knots,
        approx_tol_3d,
        uv_tol_x,
        uv_tol_y,
        curves,
        fix_bc_change,
        policy,
    )
}

/// [`add_to_curve_with_policy`] with the tangents scaled by `tangent_scale` where that
/// scales them by the span's length `end.t - start.t`. Not upstream: a span stretched
/// over a clamped sliver (`clamped_sliver`) keeps its neighbour's polygon, made by the
/// same operations from the neighbour's length, over the longer knot range.
#[allow(clippy::too_many_arguments)] // add_to_curve_with_policy's, and the tangent scale
pub(crate) fn add_span_with_policy(
    k: &Kernel,
    surface: &Surface,
    uv_domain: &Extent2d,
    start: &DropPt,
    end: &DropPt,
    tangent_scale: f64,
    pole_polygon: Option<[Point2; 4]>,
    ctrl_poly: &mut Vec<Point3>,
    knots: &mut Vec<f64>,
    approx_tol_3d: f64,
    uv_tol_x: f64,
    uv_tol_y: f64,
    curves: &mut Vec<BSplineCurve>,
    fix_bc_change: &mut bool,
    policy: BoundaryPolicy<'_>,
) -> Result<()> {
    let scale = end.t - start.t;
    let preserve = matches!(policy, BoundaryPolicy::Preserve);
    let [mut p1, p2, p3, mut p4] = if let Some(polygon) = pole_polygon {
        // The trace checked these exact controls against the input curve.
        polygon
    } else {
        let p1 = start.uv_pd[0];
        let p4 = end.uv_pd[0];
        let p2 = p1 + (start.uv_pd[1] * tangent_scale) / 3.0;
        let p3 = p4 - (end.uv_pd[1] * tangent_scale) / 3.0;
        let start_on_pole = start.on_pole != Some(false);
        if !preserve
            && (start_on_pole || end.on_pole != Some(false))
            && is_dog_leg(p1, p2, p3, p4, 35.0, 45.0)
        {
            let pole = if start_on_pole { p1 } else { p4 };
            let (_, direction) = is_singularity(k, surface, pole, approx_tol_3d)?;
            straighten_pole([p1, p2, p3, p4], start_on_pole, direction)
        } else {
            [p1, p2, p3, p4]
        }
    };

    // when span is zero length or discontinuous with the growing curve arrays,
    // output current controlPoint and knot lists as a curve.
    if let (Some(&last_knot), Some(&last_pt)) = (knots.last(), ctrl_poly.last()) {
        let p1_3d = Vec3::from(p1);
        if (scale < EFF_ZERO) // zero length span
            || ((last_knot - start.t).abs() > EFF_ZERO // next segment discontinuous in param space
                || p1_3d.distance(last_pt) > EFF_ZERO
                || (pole_polygon.is_some() && p1_3d != last_pt))
        // next segment discontinuous in image space
        {
            // span is notC0 or zeroLength - create current curve, restart lists, and
            // carry on.
            flush_curve_with_policy(
                uv_domain,
                ctrl_poly,
                knots,
                uv_tol_x,
                uv_tol_y,
                curves,
                fix_bc_change,
                policy,
            )?;
        }
    } else if !knots.is_empty() {
        // knots without a polygon (upstream would read past the empty polygon)
        return Err(SolidError::invalid_input(
            OP_ADD,
            "knots without control points",
        ));
    }

    // skip zero length spans
    if scale < EFF_ZERO {
        return Ok(());
    }

    if preserve {
        prove_uv_domain(&[p1.into(), p2.into(), p3.into(), p4.into()], uv_domain)?;
    } else {
        // Clamp points into parameter space.
        p1 = uv_domain.clamp_point(p1);
        p4 = uv_domain.clamp_point(p4);
    }

    // when adding 1st segment - add start CtrlPoint and start knot value
    if knots.is_empty() {
        knots.push(start.t);
        ctrl_poly.push(Vec3::from(p1));
    }

    // for all segments - add mid and end CtrlPts and end knot value
    knots.push(end.t);
    ctrl_poly.push(Vec3::from(p2));
    ctrl_poly.push(Vec3::from(p3));
    ctrl_poly.push(Vec3::from(p4));

    if let (Some(_), BoundaryPolicy::Bounded(_, bound) | BoundaryPolicy::Before(Some((_, bound)))) =
        (pole_polygon, policy)
    {
        bound.note_proved_span();
    }

    // return error for huge drop point counts
    if ctrl_poly.len() >= MAX_CTRL_POINTS {
        return Err(SolidError::intersect(
            OP_ADD,
            IntersectFailure::TooManyControlPoints {
                limit: MAX_CTRL_POINTS,
            },
        ));
    }

    // all done
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::extent2d::Extent2d;
    use crate::math::det;
    use crate::surface::plane::Plane;

    fn plane() -> Surface {
        Surface::from(Plane::new(
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            Vec2::new(1.0, 1.0),
            &Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0),
        ))
    }

    fn pt(t: f64, uv: Point2, duv: Vec2) -> DropPt {
        let mut p = DropPt::new(t, Some(false));
        p.uv_pd = [uv, duv];
        p.on_pole = Some(false);
        p
    }

    #[test]
    fn add_to_curve_builds_and_flushes() {
        let s = plane();
        let d = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let mut poly = Vec::new();
        let mut knots = Vec::new();
        let mut curves = Vec::new();
        let mut ch = false;
        let a = pt(0.0, Point2::new(0.1, 0.1), Vec2::new(0.5, 0.0));
        let b = pt(1.0, Point2::new(0.6, 0.1), Vec2::new(0.5, 0.0));
        let c = pt(2.0, Point2::new(0.6, 0.6), Vec2::new(0.0, 0.5));
        let mut add = |p: &DropPt, q: &DropPt, poly: &mut Vec<Point3>, knots: &mut Vec<f64>| {
            add_to_curve(
                &Kernel::default(),
                &s,
                &d,
                p,
                q,
                poly,
                knots,
                1e-6,
                1e-9,
                1e-9,
                &mut curves,
                &mut ch,
            )
        };
        add(&a, &b, &mut poly, &mut knots).unwrap();
        assert_eq!(poly.len(), 4);
        assert_eq!(knots, vec![0.0, 1.0]);
        add(&b, &c, &mut poly, &mut knots).unwrap();
        assert_eq!(poly.len(), 7);
        // a discontinuous span flushes the curve
        add(&a, &b, &mut poly, &mut knots).unwrap();
        assert_eq!(poly.len(), 4);
        // a zero length span flushes and is skipped
        add(&b, &b, &mut poly, &mut knots).unwrap();
        assert!(poly.is_empty() && knots.is_empty());
        assert_eq!(curves.len(), 2);
        assert!(!ch);
    }

    #[test]
    fn preserving_a_near_boundary_uv_drop_keeps_the_transverse_tangent() {
        let k = Kernel::default();
        let surface = plane();
        let domain = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        // The exact line v = 1 - 2^-20 u approaches the boundary obliquely.
        // Its whole polygon is inside, including the endpoint on v = 1.
        let slope = det::powi(2.0_f64, -20);
        let tangent = Vec2::new(1.0, -slope);
        let a = pt(0.0, Point2::new(0.0, 1.0), tangent);
        let b = pt(0.5, Point2::new(0.5, 1.0 - slope / 2.0), tangent);
        let c = pt(1.0, Point2::new(1.0, 1.0 - slope), tangent);
        let mut polygon = Vec::new();
        let mut knots = Vec::new();
        let mut curves = Vec::new();
        let mut changed = false;
        // The last span starts a second curve, exercising the intermediate flush.
        for (start, end) in [(&a, &b), (&b, &c), (&a, &b)] {
            add_to_curve_with_policy(
                &k,
                &surface,
                &domain,
                start,
                end,
                &mut polygon,
                &mut knots,
                slope,
                slope,
                slope,
                &mut curves,
                &mut changed,
                BoundaryPolicy::Preserve,
            )
            .unwrap();
        }
        assert_eq!(curves.len(), 1);
        flush_curve_with_policy(
            &domain,
            &mut polygon,
            &mut knots,
            slope,
            slope,
            &mut curves,
            &mut changed,
            BoundaryPolicy::Preserve,
        )
        .unwrap();
        assert_eq!(curves.len(), 2);
        assert!(!changed);
        for curve in curves {
            for fraction in [0.0, 0.25, 0.5, 0.75, 1.0] {
                let t = curve.natural_interval().evaluate(fraction);
                let jet = curve.evaluate(t, 1, false, false).unwrap();
                // Cubic evaluation has rounding; it must retain the line and its
                // nonzero cross-boundary derivative, including at the shared knot.
                assert!((jet[0].y - (1.0 - slope * t)).abs() <= 32.0 * f64::EPSILON);
                assert!((jet[1].y + slope).abs() <= 32.0 * f64::EPSILON);
            }
        }
    }

    #[test]
    fn preserving_a_uv_drop_refuses_an_unproved_span_instead_of_snapping_it() {
        let k = Kernel::default();
        let surface = plane();
        let domain = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        for derivative in [1.0, f64::NAN] {
            let a = pt(0.0, Point2::new(0.0, 1.0), Vec2::new(1.0, derivative));
            let b = pt(1.0, Point2::new(1.0, 0.5), Vec2::new(1.0, 0.0));
            let mut polygon = Vec::new();
            let mut knots = Vec::new();
            let mut curves = Vec::new();
            let mut changed = false;
            assert!(add_to_curve_with_policy(
                &k,
                &surface,
                &domain,
                &a,
                &b,
                &mut polygon,
                &mut knots,
                1.0,
                1.0,
                1.0,
                &mut curves,
                &mut changed,
                BoundaryPolicy::Preserve,
            )
            .is_err());
            assert!(polygon.is_empty() && knots.is_empty() && curves.is_empty());
            assert!(!changed);
        }
    }

    #[test]
    fn flush_without_knots_is_a_no_op() {
        let d = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let mut curves = Vec::new();
        let mut ch = false;
        flush_curve(
            &d,
            &mut Vec::new(),
            &mut Vec::new(),
            0.0,
            0.0,
            &mut curves,
            &mut ch,
        )
        .unwrap();
        assert!(curves.is_empty() && !ch);
    }

    /// The two-span polygon about the knot point `k` with neighbours `a` and `b` (its end
    /// knot points well inside `[0, 1]^2`), flushed with UV tolerances 0.01 through the
    /// fix-up `bound` gives (upstream's without): the result, the stored curves, the
    /// `fix_bc_change` flag and the breakpoints left behind.
    fn flush_about(
        a: (f64, f64),
        k: (f64, f64),
        b: (f64, f64),
        knots: [f64; 3],
        bound: Option<&MoveBound>,
    ) -> (Result<()>, Vec<BSplineCurve>, bool, Vec<f64>) {
        let kernel = Kernel::default();
        let domain = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let mut polygon: Vec<Point3> = [(0.2, 0.3), (0.3, 0.2), a, k, b, (0.7, 0.2), (0.8, 0.3)]
            .iter()
            .map(|&(u, v)| Point3::new(u, v, 0.0))
            .collect();
        let mut knots = knots.to_vec();
        let (mut curves, mut changed) = (Vec::new(), false);
        let r = flush_curve_bounded(
            &domain,
            &mut polygon,
            &mut knots,
            0.01,
            0.01,
            &mut curves,
            &mut changed,
            bound.map(|m| (&kernel, m)),
        );
        (r, curves, changed, knots)
    }

    /// The stored curve's control points, asserted in `[0, 1]^2`, and the sine of its turn at
    /// the knot `t` (from its left first derivative to its right one, asserted not reversed).
    fn stored_turn(curve: &BSplineCurve, t: f64) -> (Vec<Point3>, f64) {
        let (points, _) = curve.control_polygon().unwrap();
        let inside = |c: f64| (0.0..=1.0).contains(&c);
        assert!(
            points.iter().all(|p| inside(p.x) && inside(p.y)),
            "{points:?}"
        );
        let left = curve.evaluate(t, 1, true, false).unwrap()[1];
        let right = curve.evaluate(t, 1, false, false).unwrap()[1];
        assert!(left.dot(right) > 0.0, "{left:?} {right:?}");
        let sin = (left.x * right.y - left.y * right.x) / (left.length() * right.length());
        (points, sin)
    }

    /// #35013: at an interior knot within the UV tolerance of v = 0 that the curve crosses
    /// (mostly across it, so not flattened), a handle outside the domain is shortened towards
    /// the knot onto v = 0, and the stored curve keeps its tangent there. The review's polygon
    /// (knot spans 3 and 1, both derivatives (0.003, 0.012) at the knot) had only its v
    /// clamped: (0.003, 0.005) in, a 17 degree corner (sine 0.29). Controls: handles inside
    /// are stored as traced. At an exact contact and a crossing near a corner, the
    /// shorter legs would create tight bends. The longer controls flatten at the
    /// contact and preserve the 4:3 direction at the crossing.
    #[test]
    fn a_flush_shortens_a_crossing_handle_into_the_domain_keeping_its_tangent() {
        let k = (0.5, 0.005);
        // the review's counterexample: 5/12 of the handle kept, (0.49875, 0)
        let (r, curves, changed, knots) =
            flush_about((0.497, -0.007), k, (0.501, 0.009), [0.0, 3.0, 4.0], None);
        r.unwrap();
        assert!(changed && knots.is_empty() && curves.len() == 1);
        let (p, sin) = stored_turn(&curves[0], 3.0);
        assert!(sin.abs() < 1e-9, "{sin}");
        assert_eq!(p[2].y, 0.0);
        assert!((p[2].x - 0.49875).abs() < 1e-12, "{:?}", p[2]);
        assert_eq!((p[4].x, p[4].y), (0.501, 0.009));

        // control: both handles inside (the same direction, shorter) are stored as traced
        let (a, b) = ((0.49925, 0.002), (0.50025, 0.006));
        let (r, curves, changed, _) = flush_about(a, k, b, [0.0, 3.0, 4.0], None);
        r.unwrap();
        assert!(!changed);
        let (p, sin) = stored_turn(&curves[0], 3.0);
        assert!(sin.abs() < 1e-9, "{sin}");
        assert_eq!([(p[2].x, p[2].y), (p[4].x, p[4].y)], [a, b]);

        // Exact contact would flatten both handles onto V = 0.
        let (r, curves, changed, _) = flush_about(
            (0.497, -0.012),
            (0.5, 0.0),
            (0.501, 0.004),
            [0.0, 3.0, 4.0],
            None,
        );
        assert_eq!(
            r.unwrap_err().intersect_failure(),
            Some(&IntersectFailure::UvPolygonNotInDomain)
        );
        assert!(curves.is_empty() && !changed);
        // Flattening the short legs above puts both end radii below
        // 1e-4. Longer legs allow the same contact.
        let (r, curves, changed, _) = flush_about(
            (0.47, -0.012),
            (0.5, 0.0),
            (0.51, 0.004),
            [0.0, 3.0, 4.0],
            None,
        );
        r.unwrap();
        assert!(changed);
        let (p, sin) = stored_turn(&curves[0], 3.0);
        assert!(sin.abs() < 1e-9, "{sin}");
        assert_eq!(
            [(p[2].x, p[2].y), (p[4].x, p[4].y)],
            [(0.47, 0.0), (0.51, 0.0)]
        );

        // Clipping to U = 0 would leave only 1/400 of the leg and create a tight bend.
        let b = (0.00401, 0.004);
        let (r, curves, changed, _) =
            flush_about((-0.00399, -0.002), (1e-5, 0.001), b, [0.0, 1.0, 2.0], None);
        assert_eq!(
            r.unwrap_err().intersect_failure(),
            Some(&IntersectFailure::UvPolygonNotInDomain)
        );
        assert!(curves.is_empty() && !changed);
        // Keep the 4:3 direction with more room before U reaches zero.
        let b = (0.007, 0.007);
        let (r, curves, changed, _) =
            flush_about((-0.001, 0.001), (0.003, 0.004), b, [0., 1., 2.], None);
        r.unwrap();
        assert!(changed);
        let (p, sin) = stored_turn(&curves[0], 1.0);
        assert!(sin.abs() < 1e-9, "{sin}");
        assert_eq!(p[2].x, 0.0);
        assert!(p[2].y > 0.0, "{:?}", p[2]);
        assert_eq!((p[4].x, p[4].y), b);
    }

    /// #35013 through the bounded fix-up, on the plane `(u, v, 0)` (both partials of length
    /// 1): the review's handle shortened onto v = 0 moves by (0.00175, 0.007), a span bound of
    /// 4/9 0.00875 = 0.0039. Within a 0.01 budget the curve is stored with its tangent and
    /// that bound counted. With 0.0035 left, keep the contained original,
    /// even though clamping V alone would fit and create a 17 degree corner.
    /// Lowering the knot makes the clipped bend too tight. A longer
    /// crossing clears the bend test but exceeds the movement budget.
    #[test]
    fn a_bounded_flush_shortens_a_crossing_handle_or_refuses_the_curve() {
        use crate::nurbs::b_spline_surface::p1::BSplineSurface;
        use crate::nurbs::math::CPoint;
        let plane = |budget: f64| {
            let w = |u: f64, v: f64| CPoint::new(u, v, 0.0, 1.0);
            let pw = vec![
                vec![w(0.0, 0.0), w(0.0, 1.0)],
                vec![w(1.0, 0.0), w(1.0, 1.0)],
            ];
            let kn = [0.0, 0.0, 1.0, 1.0];
            let s = BSplineSurface::from_data(1, 1, 1, 1, 3, 3, &pw, &kn, &kn).unwrap();
            MoveBound::of(&Kernel::default(), &Surface::from(s), budget).unwrap()
        };
        let (a, k, b) = ((0.497, -0.007), (0.5, 0.005), (0.501, 0.009));
        let knots = [0.0, 3.0, 4.0];

        let ample = plane(0.01);
        let (r, curves, changed, left) = flush_about(a, k, b, knots, Some(&ample));
        r.unwrap();
        assert!(changed && left.is_empty() && !ample.refused());
        let (p, sin) = stored_turn(&curves[0], 3.0);
        assert!(sin.abs() < 1e-9, "{sin}");
        assert_eq!(p[2].y, 0.0);
        let spent = ample.spent();
        assert!((0.0038..0.004).contains(&spent), "{spent}");

        let short = plane(0.0035);
        let (r, curves, changed, left) = flush_about(a, k, b, knots, Some(&short));
        r.unwrap();
        assert!(!changed && left.is_empty() && !short.refused());
        assert_eq!(short.spent(), 0.);
        let (p, _) = curves[0].control_polygon().unwrap();
        assert_eq!((p[2].x, p[2].y), a);
        assert_eq!((p[4].x, p[4].y), b);

        // At t = 0.98 the first span of the lower crossing is below V = 0.
        let lower = |(x, y): (f64, f64)| (x, y - 0.0049);
        let short = plane(0.0035);
        let (r, curves, changed, left) =
            flush_about(lower(a), lower(k), lower(b), knots, Some(&short));
        assert_eq!(
            r.unwrap_err().intersect_failure(),
            Some(&IntersectFailure::UvPolygonNotInDomain)
        );
        assert!(curves.is_empty() && !changed && short.refused());
        assert_eq!(left, knots);
        // At the original height, extend the incoming leg on the same
        // line. Its clip preserves the radius but exceeds the budget.
        let short = plane(0.0035);
        let (r, curves, changed, left) = flush_about((0.48875, -0.04), k, b, knots, Some(&short));
        assert_eq!(
            r.unwrap_err().intersect_failure(),
            Some(&IntersectFailure::MoveNotProved { budget: 0.0035 })
        );
        assert!(curves.is_empty() && !changed && short.refused());
        assert_eq!(left, knots);
    }

    /// The review's corner through the flush (tolerances 0.01, breakpoints 0, 1, 2): `A =
    /// (-0.0003, -0.000199)`, outside u = 0 and v = 0 at `K = (0.0001, 0.000001)`, and `B =
    /// (0.0005, 0.000201)`, slope 0.5 through K. Flattened, A and B were stored on K's v: left
    /// and right derivatives (0.0003, 0) and (0.0012, 0), slope 0 with no turn. Now A is kept at
    /// (0.000098, 0) on its own direction: left (6e-6, 3e-6), right (0.0012, 0.0006), by
    /// upstream's fix-up and the bounded one alike (its bound 4/9 0.000597 counted); the same
    /// mirrored to the corner (1, 1) with u and v swapped and the curve reversed. Past a small
    /// budget nothing is stored and the breakpoints are kept.
    #[test]
    fn a_flush_keeps_the_tangent_of_a_corner_handle_outside_both_coordinates() {
        use crate::nurbs::b_spline_surface::p1::BSplineSurface;
        use crate::nurbs::math::CPoint;
        type Uv = (f64, f64);
        type Frame = fn(Uv) -> Uv;
        let plane = |budget: f64| {
            let w = |u: f64, v: f64| CPoint::new(u, v, 0.0, 1.0);
            let pw = vec![
                vec![w(0.0, 0.0), w(0.0, 1.0)],
                vec![w(1.0, 0.0), w(1.0, 1.0)],
            ];
            let kn = [0.0, 0.0, 1.0, 1.0];
            let s = BSplineSurface::from_data(1, 1, 1, 1, 3, 3, &pw, &kn, &kn).unwrap();
            MoveBound::of(&Kernel::default(), &Surface::from(s), budget).unwrap()
        };
        // (the frame, whether the curve runs from B to A)
        let frames: [(Frame, bool); 2] =
            [(|p: Uv| p, false), (|(u, v): Uv| (1.0 - v, 1.0 - u), true)];
        let knots = [0.0, 1.0, 2.0];
        for (to, reversed) in frames {
            let (a, k, b) = (
                to((-0.0003, -0.000199)),
                to((0.0001, 0.000001)),
                to((0.0005, 0.000201)),
            );
            let kept = to((0.000098, 0.0));
            // the handles in the curve's order, as traced and as stored
            let (prev, next, prev_kept, next_kept) = if reversed {
                (b, a, b, kept)
            } else {
                (a, b, kept, b)
            };
            for budget in [None, Some(0.1)] {
                let bound = budget.map(plane);
                let (r, curves, changed, left) = flush_about(prev, k, next, knots, bound.as_ref());
                r.unwrap();
                assert!(
                    changed && left.is_empty() && curves.len() == 1,
                    "{budget:?}"
                );
                let (p, sin) = stored_turn(&curves[0], 1.0);
                assert!(sin.abs() < 1e-8, "{budget:?}: {sin}");
                for (i, (x, y)) in [(2, prev_kept), (4, next_kept)] {
                    let off = det::hypot(p[i].x - x, p[i].y - y);
                    assert!(off <= 1e-12, "{budget:?} {i}: {:?}", p[i]);
                }
                // the full one-sided derivatives at K: 3 (K - P2) arriving and 3 (P4 - K)
                // leaving. `from_left` is upstream's NL_LEFT, the span starting at the knot,
                // so `true` is the limit from the right (as p3's `ahead` and `leaving`).
                let d = |from_left: bool| curves[0].evaluate(1.0, 1, from_left, false).unwrap()[1];
                let (arriving, leaving) = (d(false), d(true));
                // the traced direction through K, in the curve's order
                let along = (next.0 - prev.0, next.1 - prev.1);
                for (got, (x, y)) in [
                    (
                        arriving,
                        (3.0 * (k.0 - prev_kept.0), 3.0 * (k.1 - prev_kept.1)),
                    ),
                    (
                        leaving,
                        (3.0 * (next_kept.0 - k.0), 3.0 * (next_kept.1 - k.1)),
                    ),
                ] {
                    // each expected derivative is non-zero and forward along the traced
                    // direction, so neither a reversed nor a collapsed one is within the bound
                    let (len, chord) = (det::hypot(x, y), det::hypot(along.0, along.1));
                    assert!(
                        x * along.0 + y * along.1 > 0.0
                            && (x * along.1 - y * along.0).abs() <= 1e-8 * len * chord,
                        "{budget:?}: ({x}, {y}) against {along:?}"
                    );
                    let err = det::hypot(got.x - x, got.y - y);
                    assert!(err <= 1e-8 * len, "{budget:?}: {got:?} against ({x}, {y})");
                }
                if let Some(m) = &bound {
                    assert!(!m.refused());
                    let spent = m.spent();
                    assert!((2.65e-4..2.66e-4).contains(&spent), "{spent}");
                }
            }
            let short = plane(1e-4);
            let (r, curves, changed, left) = flush_about(prev, k, next, knots, Some(&short));
            assert_eq!(
                r.unwrap_err().intersect_failure(),
                Some(&IntersectFailure::MoveNotProved { budget: 1e-4 })
            );
            assert!(curves.is_empty() && !changed && short.refused());
            assert_eq!(left, knots);
        }
    }

    /// #35013's band inside a trim across the plane `(u, v, 0)` over `[0, 1]^2` (a bilinear
    /// net), with UV tolerances 1e-6: a synthetic drop, not a traced one. Its UV curve comes
    /// down at slope 1/15 from (0.000955, 0.0333) to Q0 = (0.499955, 1.2e-6), turns in one span
    /// to P0 = (0.499991, 6e-7) (v quadratic, a radius of 3.6e-4 at least), runs at slope 1/30
    /// through K = (0.5, 9e-7) in two spans of 9e-6 to (0.500009, 1.2e-6), and on to
    /// (0.999, 0.0166): unit speed in u but in the last span, knots over [0, 1]. P0 and K are
    /// within the tolerance of v = 0. The trace's tangent fix-up keeps every span (the two in
    /// the band are monotone crossings), and the polygon the drop adds passes Test #13 as it is
    /// (its mapped box's diagonal is 0.9986, a tolerance of 9.99e-5). The cusp estimate at P0
    /// and at K is 1.35e-4, over the scale of 1e-4, so both were flattened: the span between
    /// them became a step of 3e-7 over 9e-6, of radius 4.5e-5 at its ends, failing Test #13.
    /// Each flattening would leave 6.75e-5 at its knot: both fix-ups keep the crossing, store
    /// the polygon as traced, report no change and spend nothing.
    #[test]
    fn a_flush_keeps_a_crossing_whose_flattening_fails_test_13() {
        use crate::geom::assert_array::{AssertArray, ObjectKey};
        use crate::nurbs::b_spline_surface::p1::BSplineSurface;
        use crate::nurbs::math::CPoint;
        // `polygon` over `knots` flushed with `policy`: the stored curve and `fix_bc_change`
        fn flush(
            polygon: &[Point3],
            knots: &[f64],
            policy: BoundaryPolicy<'_>,
        ) -> (BSplineCurve, bool) {
            let domain = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
            let (mut polygon, mut knots) = (polygon.to_vec(), knots.to_vec());
            let (mut curves, mut changed) = (Vec::new(), false);
            flush_curve_with_policy(
                &domain,
                &mut polygon,
                &mut knots,
                1e-6,
                1e-6,
                &mut curves,
                &mut changed,
                policy,
            )
            .unwrap();
            assert!(knots.is_empty() && curves.len() == 1);
            (curves.pop().unwrap(), changed)
        }
        let kernel = Kernel::default();
        let w = |u: f64, v: f64| CPoint::new(u, v, 0.0, 1.0);
        let net = vec![
            vec![w(0.0, 0.0), w(0.0, 1.0)],
            vec![w(1.0, 0.0), w(1.0, 1.0)],
        ];
        let kn = [0.0, 0.0, 1.0, 1.0];
        let net = BSplineSurface::from_data(1, 1, 1, 1, 3, 3, &net, &kn, &kn).unwrap();
        let surface = Surface::from(net);
        let domain = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let on = Some(&surface);
        // the real grade of a UV trim on its face's surface
        let fails_13 = |c: &BSplineCurve| {
            let mut list = AssertArray::new();
            c.assert_valid_on(&kernel, Some(&mut list), true, ObjectKey(1), on)
                .unwrap();
            list.reports().iter().any(|r| r.test_index == 13)
        };

        // the knots and, at each, the UV point and tangent (d/dt) the drop gives
        let t = [0.0, 0.499, 0.499_036, 0.499_045, 0.499_054, 1.0];
        let (down, up) = (Vec2::new(1.0, -1.0 / 15.0), Vec2::new(1.0, 1.0 / 30.0));
        let knot = Point2::new(0.5, 9e-7);
        let p0 = knot - up * (t[3] - t[2]);
        // u linear over the turn and v quadratic: from Q0 to P0 v falls by the mean of the
        // two slopes, 1/60, per unit of u
        let q0 = Point2::new(p0.x - (t[2] - t[1]), p0.y + (t[2] - t[1]) / 60.0);
        let p6 = knot + up * (t[4] - t[3]);
        let ends = [
            (q0 - down * (t[1] - t[0]), down),
            (q0, down),
            (p0, up),
            (knot, up),
            (p6, up),
            (p6 + up * (0.999 - p6.x), up),
        ];
        let pts: Vec<DropPt> = t
            .iter()
            .zip(ends)
            .map(|(&ti, (p, d))| pt(ti, p, d))
            .collect();
        // the trace's tangent fix-up keeps every span as it is
        for s in pts.windows(2) {
            let (mut start, mut end) = (s[0], s[1]);
            assert!(!start.fix_boundary_tangents(&domain, &mut end, 1e-6, 1e-6, 2e-6));
        }
        // the polygon the drop adds span by span (each the Hermite one of its ends)
        let (mut polygon, mut knots, mut curves, mut changed) = (vec![], vec![], vec![], false);
        for s in pts.windows(2) {
            add_to_curve_with_policy(
                &kernel,
                &surface,
                &domain,
                &s[0],
                &s[1],
                &mut polygon,
                &mut knots,
                2e-6,
                1e-6,
                1e-6,
                &mut curves,
                &mut changed,
                BoundaryPolicy::Preserve,
            )
            .unwrap();
        }
        assert!(curves.is_empty() && !changed && knots == t);

        // as traced (stored unchanged, as the drop stores it on a procedural surface) it passes
        let (traced, _) = flush(&polygon, &t, BoundaryPolicy::Preserve);
        assert!(!fails_13(&traced));
        // flattened at P0 and at K, as the estimate let both fix-ups do, it fails Test #13
        let mut flat = polygon.clone();
        for i in [6, 9] {
            flat[i - 1].y = polygon[i].y;
            flat[i + 1].y = polygon[i].y;
        }
        let (flattened, _) = flush(&flat, &t, BoundaryPolicy::Preserve);
        assert!(fails_13(&flattened));
        // both fix-ups keep the crossing as traced, report no change and spend nothing
        let bound = MoveBound::of(&kernel, &surface, 1e-6).unwrap();
        for policy in [
            BoundaryPolicy::Unbounded,
            BoundaryPolicy::Bounded(&kernel, &bound),
        ] {
            let (stored, changed) = flush(&polygon, &t, policy);
            assert!(!fails_13(&stored), "Test #13 fails as stored");
            assert!(!changed);
            assert_eq!(stored.control_polygon().unwrap().0, polygon);
        }
        assert_eq!(bound.spent(), 0.0);
        assert!(!bound.refused());
    }

    #[test]
    fn next_point_early_returns() {
        let k = Kernel::default();
        let s = plane();
        let d = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let c = Curve::from(crate::curve::line::Line::from_points(
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            3,
        ));
        let mut off = DropOffset::new(1.0, SS_NONE);
        let mut end = DropPt::new(0.0, None);
        let outside = pt(0.0, Point2::new(2.0, 0.5), Vec2::new(1.0, 0.0));
        let r = outside
            .get_next_point(
                &k,
                &s,
                &mut off,
                SS_NONE,
                None,
                &d,
                SurfParamType::Neither,
                &c,
                1e-6,
                0.5,
                &mut end,
            )
            .unwrap();
        assert_eq!(r, PointOutcome::BadSurfacePoint);
        assert_eq!(end.t, 0.5);
        assert_eq!(end.degen_curve, Some(false));
        let mut leaving = pt(0.0, Point2::new(0.0, 0.5), Vec2::new(1.0, 0.0));
        leaving.on_boundary = Some(true);
        leaving.leaving_domain = Some(true);
        let r = leaving
            .get_next_point(
                &k,
                &s,
                &mut off,
                SS_NONE,
                None,
                &d,
                SurfParamType::Neither,
                &c,
                1e-6,
                0.5,
                &mut end,
            )
            .unwrap();
        assert_eq!(r, PointOutcome::OutsideOfDomain);
    }

    #[test]
    fn set_properties_degenerate_curve() {
        let k = Kernel::default();
        let s = plane();
        let d = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let mut p = DropPt::new(0.0, Some(true));
        p.uv_pd = [Point2::new(0.5, 0.5), Vec2::new(0.0, 0.0)];
        p.crv_pd = [
            Vec3::new(0.5, 0.5, 2.0),
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(0.0, 0.0, 0.0),
        ];
        let mut off = DropOffset::new(1.0, SS_NONE);
        let r = p
            .set_properties(&k, &s, &mut off, SS_NONE, 1e-6, &d, true)
            .unwrap();
        assert_eq!(r, PointOutcome::from_status(p.drop_deriv_rtn));
        assert_eq!(off.offset_distance, 2.0);
        assert_eq!(p.good_drop, Some(true));
        assert_eq!(p.on_boundary, Some(false));
        assert_eq!(p.drop_to_surf, 2.0);
    }

    #[test]
    fn set_properties_tangent_along_normal_is_sm_err() {
        let k = Kernel::default();
        let s = plane();
        let d = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let mut p = DropPt::new(0.0, Some(false));
        p.uv_pd = [Point2::new(0.5, 0.5), Vec2::new(0.0, 0.0)];
        p.crv_pd = [
            Vec3::new(0.5, 0.5, 0.0),
            Vec3::new(0.0, 0.0, 1.0),
            Vec3::new(0.0, 0.0, 0.0),
        ];
        let mut off = DropOffset::new(1.0, SS_NONE);
        assert!(p
            .set_properties(&k, &s, &mut off, SS_NONE, 1e-6, &d, true)
            .is_err());
        assert_eq!(p.good_drop, Some(false));
    }

    /// A zero tangent with the curve's degeneracy unknown has no angle to the normal: the
    /// stop is a degenerate tangent (`SM_ERR`) that keeps the angle's error as its cause.
    #[test]
    fn set_properties_zero_tangent_keeps_the_angle_error() {
        let k = Kernel::default();
        let s = plane();
        let d = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let mut p = DropPt::new(0.0, None);
        p.uv_pd = [Point2::new(0.5, 0.5), Vec2::new(0.0, 0.0)];
        p.crv_pd = [
            Vec3::new(0.5, 0.5, 0.0),
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(0.0, 0.0, 0.0),
        ];
        let mut off = DropOffset::new(1.0, SS_NONE);
        let e = p
            .set_properties(&k, &s, &mut off, SS_NONE, 1e-6, &d, true)
            .unwrap_err();
        assert_eq!(
            e.intersect_failure(),
            Some(&IntersectFailure::DegenerateTangent)
        );
        assert_eq!(crate::error::upstream_status(&e), Some(SM_ERR));
        assert!(
            matches!(
                e.cause(),
                Some(SolidError::InvalidInput {
                    operation: "geom::vector3d::Vec3::angle_between",
                    ..
                })
            ),
            "{:?}",
            e.cause()
        );
        assert_eq!(p.good_drop, Some(false));
    }

    /// A sphere of radius 10 about the origin, `degrees` of longitude round its axis
    /// (u), pole to pole (v); with `swap` its parameters swapped (the poles on u ends).
    fn sphere(k: &Kernel, degrees: f64, swap: bool) -> Surface {
        use crate::surface::sphere::{Sphere, SphereOptions};
        let mut sp = Sphere::new(
            k,
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::X,
            Vec3::Y,
            Extent2d::from_bounds(0.0, -90.0, degrees, 90.0),
            10.0,
            SphereOptions::default(),
        )
        .unwrap();
        sp.make_nurb(k).unwrap();
        let mut s = Surface::from(sp);
        if swap {
            s.swap_uv(k).unwrap();
        }
        s
    }

    /// WR-647: at a pole on the seam, the tangent match `found` on a seam end outside
    /// the drop domain takes the other end when that one is inside; in a domain with
    /// both ends, it takes the end the point it continues is on. The same at either end
    /// and with the poles on u ends (free parameter v).
    #[test]
    fn a_pole_point_on_the_seam_keeps_its_side() {
        let k = Kernel::default();
        let tol = 1e-6;
        let eps = 1e-9;
        for swap in [false, true] {
            let s = sphere(&k, 360.0, swap);
            let d = s.natural_uv_domain_with_nurb(&k).unwrap();
            let dir = if swap {
                SurfParamType::V
            } else {
                SurfParamType::U
            };
            let (lo, hi, other) = if swap {
                (d.v_min(), d.v_max(), d.u_max())
            } else {
                (d.u_min(), d.u_max(), d.v_max())
            };
            let mid = 0.5 * (lo + hi);
            // (the free parameter `f` and the other one `o` as a UV point; a drop domain
            // `a..b` in the free parameter)
            let at = |f: f64, o: f64| {
                if swap {
                    Point2::new(o, f)
                } else {
                    Point2::new(f, o)
                }
            };
            let dom = |a: f64, b: f64| {
                let (p, q) = (
                    at(a, if swap { d.u_min() } else { d.v_min() }),
                    at(b, other),
                );
                Extent2d::from_bounds(p.x, p.y, q.x, q.y)
            };
            for (domain, from, to, want) in [
                // only one end in the drop domain, whatever the reference
                (dom(mid, hi), hi, lo + eps, hi),
                (dom(mid, hi), mid, lo + eps, hi),
                (dom(lo, mid), lo, hi - eps, lo),
                (dom(lo, mid), mid, hi - eps, lo),
                // both ends: the reference's end
                (dom(lo, hi), hi, lo + eps, hi),
                (dom(lo, hi), lo, hi - eps, lo),
            ] {
                let got = keep_seam_side(&k, &s, &domain, at(from, other), at(to, other), dir, tol)
                    .unwrap();
                assert_eq!(got, at(want, other), "swap {swap}: from {from}, found {to}");
            }
        }
    }

    /// WR-647: `found` stays as `FindDegenParamForDirection` gave it unless it is on the
    /// seam of a closed free parameter and the other end is the drop domain's side:
    /// in a domain with both ends, a reference off the seam (a span start far from it)
    /// or on its own end; an answer off the seam; an answer whose end is the only one in
    /// the domain; and a sphere open round its axis.
    #[test]
    fn a_pole_point_off_the_seam_or_on_an_open_surface_is_unchanged() {
        let k = Kernel::default();
        let tol = 1e-6;
        let eps = 1e-9;
        let s = sphere(&k, 360.0, false);
        let d = s.natural_uv_domain_with_nurb(&k).unwrap();
        let (lo, hi, v) = (d.u_min(), d.u_max(), d.v_max());
        let mid = 0.5 * (lo + hi);
        let q = 0.25 * (hi - lo);
        let dom = |a: f64, b: f64| Extent2d::from_bounds(a, d.v_min(), b, v);
        for (domain, from, to) in [
            (dom(lo, hi), hi - q, lo + eps),
            (dom(lo, hi), lo + q, hi - eps),
            (dom(lo, hi), lo, lo + eps),
            (dom(lo, hi), hi, hi - eps),
            (dom(lo, hi), hi, lo + 10.0 * tol),
            (dom(mid, hi), hi, hi - q),
            (dom(mid, hi), hi, hi - eps),
            (dom(lo, mid), hi, lo + eps),
        ] {
            let found = Point2::new(to, v);
            let got = keep_seam_side(
                &k,
                &s,
                &domain,
                Point2::new(from, v),
                found,
                SurfParamType::U,
                tol,
            )
            .unwrap();
            assert_eq!(got, found, "from {from}, found {to}");
        }
        let open = sphere(&k, 180.0, false);
        let d = open.natural_uv_domain_with_nurb(&k).unwrap();
        let found = Point2::new(d.u_min() + eps, d.v_max());
        let got = keep_seam_side(
            &k,
            &open,
            &d,
            Point2::new(d.u_max(), d.v_max()),
            found,
            SurfParamType::U,
            tol,
        )
        .unwrap();
        assert_eq!(got, found, "open sphere");
    }
}
