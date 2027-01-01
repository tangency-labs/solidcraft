//! `SmEdgeuse`, part 2: the radial sector tests (`IsTangentSector`,
//! `IsConvexRadialSector`), the step-off binormal, the UV trim curve checks
//! (`CheckAndSetUVTrimCurve`, `RebuildUVTrimCurve`) and the edge use's notification
//! handler.
//!
//! Upstream: `source/SMLib/src/SmEdgeuse.cpp`, `source/SMLib/inc/SmEdgeuse.h`.
//!
//! | Rust                                   | Upstream                                         |
//! |----------------------------------------|--------------------------------------------------|
//! | [`crate::topology::Edgeuse`] (`Default`, `Drop`) | `SmEdgeuse::SmEdgeuse`, `SmEdgeuse::~SmEdgeuse` |
//! | [`is_tangent_sector`]                  | `SmEdgeuse::IsTangentSector`                     |
//! | [`evaluate_binormal_step_off`], [`StepOffOptions`], [`BinormalEval`] | `SmEdgeuse::EvaluateBinormalStepOff` |
//! | [`evaluate_binormal_step_off_into`]   | `SmEdgeuse::EvaluateBinormalStepOff` (out-params in place) |
//! | [`is_convex_radial_sector`]            | `SmEdgeuse::IsConvexRadialSector`                |
//! | [`rebuild_uv_trim_curve`]              | `SmEdgeuse::RebuildUVTrimCurve`                  |
//! | [`check_and_set_uv_trim_curve`], [`CheckAndSetUvTrimCurve`] | `SmEdgeuse::CheckAndSetUVTrimCurve` |
//! | [`notify`]                             | `SmEdgeuse::Notify`                              |
//! | [`is_edgeuse_side_in_surface`], [`EdgeuseSide`] | `SmEdgeuse::IsEdgeuseSideInSurface`     |
//! | [`has_dog_leg_near_pole`], [`DogLeg`]  | `SmEdgeuse::HasDogLegNearPole`                   |
//! | `is_contained` (private)               | `SM_IS_CONTAINED` (`SmMath.h`)                   |
//!
//! Deviations:
//! - **Object model.** As [`super::p1`]: an edge use is a record in the [`Brep`]'s
//!   arenas and the methods are free functions taking the B-rep and its id. The
//!   constructor is `Edgeuse::default()` (members in the constructor's state); the
//!   destructor is `Drop` (the trim curve and drop-curve record are owned by the
//!   record). Their `Notify` calls (`SM_NO_CONSTRUCTION`, `SM_NO_DESTRUCTION`) are not
//!   modelled, as in [`super::p1`].
//! - **Null pointers.** Where upstream dereferences a null pointer the port returns
//!   [`SolidError::InvalidInput`]; `NER` is [`SolidError::null_pointer`].
//! - **Out-params.** `EvaluateBinormalStepOff` returns all its outputs in a
//!   [`BinormalEval`]; its optional inputs are a [`StepOffOptions`].
//!   [`evaluate_binormal_step_off_into`] writes them in place for callers that read
//!   them after a failed call, as upstream's out-params.
//!   `CheckAndSetUVTrimCurve` takes the curve by value (upstream deletes it on every
//!   path except an error return before the restore: either it stays attached, or the
//!   restoring `SetUVTrimCurve(old, 0.0, TRUE)` deletes it, although the header says
//!   the caller keeps it; WR-85) and returns
//!   `rdMaxDistToSurf` as an `Option` (upstream leaves the caller's value when the
//!   curve is not good enough) with `rbTrimReplaced`. Its returned status (that of the
//!   first sampled distance measurement) is the `Err` returned after the old curve is
//!   restored.
//! - **Ignored statuses.** `IsTangentSector` ignores (`SE`) the statuses of
//!   `EvaluateBinormal` and `Unitize`. A failed `Unitize` stores `(0, 0, 1)`
//!   ([`Vec3::unitize_or_z`]), as upstream. A failed `EvaluateBinormal` leaves its
//!   outputs unset, which upstream reads as uninitialised locals
//!   (`SmVector3d() = default`); the port uses the `SM_UNDEF_DOUBLE` defaults
//!   (`binormal_ignoring_status`).
//!   `IsConvexRadialSector` likewise ignores its `Unitize` statuses. Upstream returns a
//!   failing `EvaluateBinormalStepOff` status through `SER` from an `SmBoolean`
//!   function, i.e. as `TRUE`; the port propagates it as `Err` (`WR-84`): an edge use
//!   outside a loop (a wire's, or one with no owner) has no faces and no sector, and is
//!   refused with `EvaluateBinormal`'s status 1007.
//! - **Unported callees.** `SmEdgeuse::EvaluateBinormal` and
//!   `SmEdgeuse::CreateUVTrimCurve` (unit `topology.edgeuse_p3`, ported: only their
//!   own deferred callees remain) and
//!   `SmVertex::SetTolerance` (unit `topology.vertex`, reached through
//!   `SmEdge::SetTolerance`) return [`SolidError::Unported`].
//!   `SmCrvOnSurf` preserves the face surface's concrete dispatch in
//!   `CheckAndSetUVTrimCurve`.
//! - **Notification.** [`notify`] runs the edge use's own part and then
//!   [`topo::notify`] (`SmTopology::Notify`) with the caller's records, attribute
//!   store and context; it propagates errors upstream does not report (`Notify`
//!   returns `void`).
//! - **No evidence (WR-663).** `IsEdgeuseSideInSurface` answers `true` at a sample
//!   whose point or drop fails and `HasDogLegNearPole` shows no dog-leg without the
//!   polygon, as the fork (tangency-labs/smlib 666242b); upstream reads the unset
//!   values. A control point whose angles cannot be measured (a zero polygon segment)
//!   is skipped and the scan goes on, where the fork ends it with no dog-leg.
//! - **Narrow domains (WR-18540).** `IsEdgeuseSideInSurface` takes a sample within the
//!   side band of two opposite sides of the face's domain to lie on the nearer of them (on
//!   neither when midway). Upstream keeps both, and its direction test then holds every
//!   edge of a domain narrower than twice the band (a sliver triangle's plane, fitted to
//!   the face) to U-min or V-min, failing a correctly turned edge along the other side.
//! - **Knife-edge cusps.** At zero angular tolerance without step-off, when two faces meet
//!   tangentially with binormals pointing the same way (a 0-degree cusp), the first-order
//!   normal/binormal dot products vanish and upstream's `IsConvexRadialSector` returns
//!   `false` regardless of which way the faces curve. The port resolves the cusp from the
//!   second-order normal curvatures along the binormal (matching `sector_sides`) in a
//!   blend of a concave knife edge ([`CuspScope`]), so that one reports `true` there while
//!   a convex knife edge continues to report `false`.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;

use crate::curve::crv_on_surf::CrvOnSurf;
use crate::curve::curve::Curve;
use crate::error::topology::TopologyFailure;
use crate::error::{ignored, Result, SolidError};
use crate::geom::attribute::AttributeStore;
use crate::geom::context::Context;
use crate::geom::extent1d::{Extent1d, ExtentNd};
use crate::geom::global_solver::{SolutionRequested, SolverOperation};
use crate::geom::local_solve_nd::{BoundaryHandler, LocalSolveNd};
use crate::geom::object::{NotifyOperation, ObjectRef};
use crate::geom::solution_array::SolutionEnd;
use crate::geom::tol::{contact_tol_3d, zone_reach_3d};
use crate::kernel::Kernel;
use crate::math::det;
use crate::math::{Point2, Point3, Vec2, Vec3, EFF_ZERO, EFF_ZERO_SQRT, PI};
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::nurbs::knots::Side;
use crate::query::brep::LazyBrep;
use crate::surface::surface::p2::DropCurveFail;
use crate::surface::surface::p3::SurfaceNormalSection;
use crate::surface::surface::p7::drop_points_to_tangent_plane;
use crate::surface::surface::Surface;
use crate::topology::edgeuse::p1::{
    brep_handle, drop_curve_fail, edge, edge_brep, edge_is_lamina, face, faceuse, mate,
    orientation, radial, set_uv_trim_curve, uv_trim_curve, FindStepOff, UvTrimCurveArg,
};
use crate::topology::edgeuse::p3::{
    create_uv_trim_curve, evaluate_binormal, evaluate_binormal_in, evaluate_binormal_uv,
    BinormalOptions,
};
use crate::topology::face::p2::surface as face_surface;
use crate::topology::topology::{self as topo, TopologyRecords};
use crate::topology::{Brep, BrepEdit, EdgeuseId, ObjectHandle};

const OP: &str = "topology::edgeuse::p2";

fn null(reason: &'static str) -> SolidError {
    SolidError::invalid_input(OP, reason)
}

// ---- unported callees -------------------------------------------------------------------

/// The outputs of `SmEdgeuse::EvaluateBinormal` / `EvaluateBinormalStepOff`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BinormalEval {
    /// `rBinormalPoint`: the 3D point (on the edge, or the step-off point).
    pub point: Point3,
    /// `rBinormal`: the binormal (unit at the edge; `normal × tangent` at a step-off
    /// point).
    pub binormal: Vec3,
    /// `pOptEdgeuseTangent`: the (non-unit) edge use tangent.
    pub tangent: Vec3,
    /// `pOptEdgeuseFaceNormal` / `pOptFaceuseNormal`: the face use normal.
    pub face_normal: Vec3,
    /// `pOptUVParameter` / `pOptStepOffUV`: the surface parameters of the point.
    pub uv: Point2,
}

/// `SmSurface::GlobalPointSolve` (unit `surface.surface_p4`): the start of every
/// solution.
fn surface_global_point_solve(
    k: &Kernel,
    surface: &Surface,
    uv_domain: &crate::geom::extent2d::Extent2d,
    op: SolverOperation,
    test_point: Point3,
    distance_tolerance: f64,
    requested: SolutionRequested,
) -> Result<Vec<SolutionEnd>> {
    crate::surface::surface::p4::global_point_solve_starts(
        k,
        surface,
        uv_domain,
        op,
        test_point,
        distance_tolerance,
        requested,
    )
}

/// `pE->SetTolerance(tolerance)` of the edge use's edge (`SmEdge::SetTolerance` with
/// its default arguments).
fn edge_set_tolerance(b: &mut Brep, eu: EdgeuseId, tolerance: f64) -> Result<()> {
    let e = edge(b, eu)?.ok_or_else(|| null("SetTolerance: edge use without edge"))?;
    crate::topology::edge::set_tolerance(b, e, tolerance, true, true)
}

// ---- sector tests -------------------------------------------------------------------------

/// `SE(EvaluateBinormal(...))` into locals: a failing status is ignored and the outputs
/// stay at their constructed `SM_UNDEF_DOUBLE` values (upstream's vectors and points
/// default-construct to them; a failure partway through `EvaluateBinormal`, which
/// has written some outputs already, is not modelled). [`SolidError::Unported`], null
/// dereferences and dangling ids propagate.
pub fn binormal_ignoring_status(
    k: &Kernel,
    b: &mut Brep,
    eu: EdgeuseId,
    parameter: f64,
    use_3d_only: bool,
) -> Result<BinormalEval> {
    match evaluate_binormal(
        k,
        b,
        eu,
        parameter,
        use_3d_only,
        &BinormalOptions::default(),
    ) {
        Err(
            e @ (SolidError::Unported { .. }
            | SolidError::Cancelled { .. }
            | SolidError::OutOfFuel { .. }
            | SolidError::InvalidInput { .. }
            | SolidError::PortInvariant { .. }
            | SolidError::NotFound { .. }),
        ) => Err(e),
        Err(_) => Ok(BinormalEval {
            point: Point3::UNDEF,
            binormal: Vec3::UNDEF,
            tangent: Vec3::UNDEF,
            face_normal: Vec3::UNDEF,
            uv: Point2::UNDEF,
        }),
        Ok(r) => Ok(r),
    }
}

/// `IsTangentSector`: true when, at the five edge samples `0.34, 0.78, 0.55, 0.12,
/// 0.93` of the edge interval, the binormals of this edge use and its radial partner
/// point against each other (with `coincidence_test`: the same way) and each is
/// perpendicular, within `tangency_tol_deg` degrees, to the other's face use normal.
/// False for an edge use without edge and for a lamina edge. With
/// `ok_to_make_uv_trim_curve` false, edge uses without UV trim curve evaluate in 3D.
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id; [`SolidError::InvalidInput`] where
/// upstream dereferences null (no primary edge use, no radial partner);
/// [`SolidError::Unported`] from `EvaluateBinormal`; its other failures are ignored
/// (`SE`).
pub fn is_tangent_sector(
    k: &Kernel,
    b: &mut Brep,
    eu: EdgeuseId,
    tangency_tol_deg: f64,
    coincidence_test: bool,
    ok_to_make_uv_trim_curve: bool,
) -> Result<bool> {
    let Some(e) = edge(b, eu)? else {
        return Ok(false);
    };

    // Lamina Edges have nothing to be tangent (or coincident) with.
    if edge_is_lamina(b, e)? {
        return Ok(false);
    }

    // init an array of edge parameter values
    let params = [0.34, 0.78, 0.55, 0.12, 0.93];

    let eu0 = eu;
    let eu1 = radial(b, eu0)?;

    let max_dot_value = det::cos((90.0 - tangency_tol_deg) * PI / 180.0);

    // for every parameter value
    for p in params {
        // locals
        let test_param = b.edge(e)?.interval.evaluate(p);

        let has_uv_trim_curve = uv_trim_curve(b, eu)?.0.is_some();
        let use_3d_only = !ok_to_make_uv_trim_curve && !has_uv_trim_curve;

        // evaluate this edgeuses binormal vector pointing into sector's 1st face
        let r0 = binormal_ignoring_status(k, b, eu0, test_param, use_3d_only)?;

        // evaluate sector's other edgeuse's binormal vector pointing into sector's 2nd face
        let eu1 = eu1.ok_or_else(|| null("IsTangentSector: edge use without radial"))?;
        let r1 = binormal_ignoring_status(k, b, eu1, test_param, use_3d_only)?;

        // normalize the sample vectors
        let faceuse_normal = r0.face_normal.unitize_or_z();
        let faceuse_normal2 = r1.face_normal.unitize_or_z();
        let bin_vec = r0.binormal.unitize_or_z();
        let bin_vec2 = r1.binormal.unitize_or_z();

        // finds anything > 90 deg. avoids confusion between angles near 0.0 and
        // angles near 180; extended to allow testing for coincident faces
        if !coincidence_test && bin_vec.dot(bin_vec2) > 0.0 {
            return Ok(false);
        }
        if coincidence_test && bin_vec.dot(bin_vec2) < 0.0 {
            return Ok(false);
        }

        let dot1 = bin_vec2.dot(faceuse_normal);
        if dot1.abs() > max_dot_value {
            // sBinVec2 is not perpendicular to sFaceuseNormal to within tolerance
            return Ok(false);
        }
        let dot2 = bin_vec.dot(faceuse_normal2);
        if dot2.abs() > max_dot_value {
            // sBinVec1 is not perpendicular to sFaceuseNormal2 to within tolerance
            return Ok(false);
        }
    }

    // the sector is tangent
    Ok(true)
}

/// The optional inputs of [`evaluate_binormal_step_off`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StepOffOptions {
    /// `pOptCenterPoint`: the plane point and sphere centre (`None`: the surface point
    /// at the edge parameter).
    pub center_point: Option<Point3>,
    /// `pOptPlaneNormal`: the plane normal (`None`: the edge use tangent).
    pub plane_normal: Option<Vec3>,
    /// `bOKToMakeUVTrimCurve` (default `TRUE`): UV trim curves may be built when
    /// missing.
    pub ok_to_make_uv_trim_curve: bool,
}

impl Default for StepOffOptions {
    fn default() -> Self {
        Self {
            center_point: None,
            plane_normal: None,
            ok_to_make_uv_trim_curve: true,
        }
    }
}

/// `EvaluateBinormalStepOff`: the binormal `normal × tangent` at the surface point
/// `step_off_distance` from the edge point at `parameter`, found by intersecting the
/// surface, the plane through the centre point perpendicular to the tangent and the
/// sphere of that radius around the centre (local solve from a tangent-plane guess,
/// the clamped guess when it does not converge). A distance below `SM_EFF_ZERO`
/// returns the binormal at the edge.
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id; `SM_ERR` when the step leaves the
/// face's UV domain; [`SolidError::null_pointer`] without face or surface;
/// [`SolidError::InvalidInput`] without face use; the evaluators' errors;
/// [`SolidError::Unported`] from `EvaluateBinormal`'s deferred callees (see
/// [`crate::topology::edgeuse::p3`]).
pub fn evaluate_binormal_step_off(
    k: &Kernel,
    b: &mut Brep,
    eu: EdgeuseId,
    parameter: f64,
    step_off_distance: f64,
    options: &StepOffOptions,
) -> Result<BinormalEval> {
    evaluate_binormal_step_off_or_left_face(k, b, eu, parameter, step_off_distance, options)?
}

/// [`evaluate_binormal_step_off`] writing its outputs into the caller's record in
/// upstream's order, so that a failing call leaves what upstream's out-params hold:
/// once `EvaluateBinormal` succeeded, the point, binormal (unitised in place; a failed
/// `Unitize` stores `(0, 0, 1)`), tangent, face normal and UV of the edge point are
/// set, and a failure later (stepping off the face, a failed evaluation) keeps them.
/// Only on success are the step-off point, binormal, face normal and UV written. A
/// failing `EvaluateBinormal` (its outputs are written piecemeal upstream) leaves the
/// record untouched here. Callers that read the outputs after a failed call
/// (`SmEdge::RadialSectorClassify`) start from the previous call's values, as
/// upstream's locals.
///
/// # Errors
///
/// As [`evaluate_binormal_step_off`].
pub fn evaluate_binormal_step_off_into<'a>(
    k: &Kernel,
    b: impl Into<BrepEdit<'a>>,
    eu: EdgeuseId,
    parameter: f64,
    step_off_distance: f64,
    options: &StepOffOptions,
    out: &mut BinormalEval,
) -> Result<()> {
    match step_off_into(k, b.into(), eu, parameter, step_off_distance, options, out)? {
        Some(left_face) => Err(left_face),
        None => Ok(()),
    }
}

/// [`evaluate_binormal_step_off`] with a step that leaves the face's UV domain as a
/// value: the inner `Err` holds the error [`evaluate_binormal_step_off`] returns for
/// it. For a caller that may take its point at another edge use.
///
/// # Errors
///
/// As [`evaluate_binormal_step_off`], but for the step that leaves the face's UV domain.
pub(crate) fn evaluate_binormal_step_off_or_left_face(
    k: &Kernel,
    b: &mut Brep,
    eu: EdgeuseId,
    parameter: f64,
    step_off_distance: f64,
    options: &StepOffOptions,
) -> Result<std::result::Result<BinormalEval, SolidError>> {
    let mut out = BinormalEval {
        point: Point3::UNDEF,
        binormal: Vec3::UNDEF,
        tangent: Vec3::UNDEF,
        face_normal: Vec3::UNDEF,
        uv: Point2::UNDEF,
    };
    Ok(
        match step_off_into(
            k,
            b.into(),
            eu,
            parameter,
            step_off_distance,
            options,
            &mut out,
        )? {
            Some(left_face) => Err(left_face),
            None => Ok(out),
        },
    )
}

// The body of `evaluate_binormal_step_off_into`. `Some`: the step leaves the face's UV
// domain (the error the entry returns for it); `out` then holds the values at the edge.
fn step_off_into(
    k: &Kernel,
    mut b: BrepEdit<'_>,
    eu: EdgeuseId,
    parameter: f64,
    step_off_distance: f64,
    options: &StepOffOptions,
    out: &mut BinormalEval,
) -> Result<Option<SolidError>> {
    // evaluate binormal at the edge - set outputs for stepOffDistance = 0.0
    let at_edge = evaluate_binormal_in(
        k,
        &mut LazyBrep::Edit(b.reborrow()),
        eu,
        parameter,
        !options.ok_to_make_uv_trim_curve,
        BinormalOptions::default(),
    )?
    .eval;
    *out = at_edge;
    let uv = at_edge.uv;
    let tangent = at_edge.tangent;

    // low work - StepOffDistance = 0.0
    if step_off_distance < EFF_ZERO {
        return Ok(None);
    }

    // edgeuse locals
    // an edge use of a wire has no face to step into: the caller's edge use
    let f =
        face(&b, eu)?.ok_or_else(|| SolidError::topology(OP, TopologyFailure::EdgeUseNotOnFace))?;
    let face_rec = b.face(f)?;
    let surface = face_rec
        .surface
        .as_ref()
        .ok_or_else(|| SolidError::topology(OP, TopologyFailure::FaceWithoutSurface))?;
    let uv_domain = face_rec.uv_domain;

    // evaluate surface at edge point
    let mut surf_point = surface.evaluate_point(k, uv)?;

    // set startpoint = stepoffdistance from surfPoint in binormal direction
    let binormal = match at_edge.binormal.unitize() {
        Ok(v) => v,
        Err(e) => {
            out.binormal = Vec3::new(0.0, 0.0, 1.0);
            return Err(e);
        }
    };
    out.binormal = binormal;
    let start_point = surf_point + step_off_distance * binormal;

    // drop start point to surface to get a guess point
    let dropped =
        drop_points_to_tangent_plane(k, surface, uv, Side::Left, Side::Left, &[start_point])?;
    let mut uv_guess = dropped
        .first()
        .copied()
        .ok_or_else(|| null("DropPointsToTangentPlane: no point"))?;

    // Return an error if we step off the face UVDomain.
    if !uv_domain.contains_point(uv_guess, 0.0) {
        // Use NORMALIZE here: if the point is past the end of the Face, we don't want
        // it returning success with a boundary point with large deviation from the
        // normal [B579]
        let solutions = surface_global_point_solve(
            k,
            surface,
            &uv_domain,
            SolverOperation::Normalize,
            start_point,
            face_rec.tolerance,
            SolutionRequested::All,
        )?;
        let Some(first) = solutions.first() else {
            // stepoffdistance stepped off face UVDomain
            return Ok(Some(SolidError::topology(
                OP,
                TopologyFailure::SteppedOffFace,
            )));
        };
        uv_guess = Point2::new(first.param(0)?, first.param(1)?);

        // still stepping off face UVDomain
        if !uv_domain.contains_point(uv_guess, 0.0) {
            return Ok(Some(SolidError::topology(
                OP,
                TopologyFailure::SteppedOutsideUvDomain,
            )));
        }
    }

    let mut intervals = ExtentNd::new(2);
    if let Some(x) = intervals.get_mut(0) {
        *x = Extent1d::from_min_max(uv_domain.min().x, uv_domain.max().x);
    }
    if let Some(x) = intervals.get_mut(1) {
        *x = Extent1d::from_min_max(uv_domain.min().y, uv_domain.max().y);
    }

    // In general when doing local solver don't check for periodicity.
    let periodicities = [false, false];
    let guess_t = [uv_guess.x, uv_guess.y];

    // use local solver to find point on surface stepOffDistance from edge point in
    // binormal direction.
    if let Some(c) = options.center_point {
        surf_point = c;
    }
    let plane_normal = options.plane_normal.unwrap_or(tangent);

    let mut eval_fun = FindStepOff::new(k, step_off_distance, surf_point, plane_normal, surface);
    let mut ls = LocalSolveNd::new(&mut eval_fun, Some(&intervals), Some(&periodicities));
    ls.set_boundary_handler(BoundaryHandler::TotalBoundaryHits, 3);

    // intersect: plane, surface and sphere
    let sol = ls.solve_it(&guess_t, EFF_ZERO_SQRT * 100.0)?;
    let mut solution_vector = [
        sol.x.first().copied().unwrap_or(0.0),
        sol.x.get(1).copied().unwrap_or(0.0),
    ];

    // If we didn't converge just take the guess point as good enough.
    if !sol.found {
        let uv_pnt = uv_domain.clamp_point(uv_guess);
        solution_vector = [uv_pnt.x, uv_pnt.y];
    }

    // evaluate stepoffPoint face normal - (negate from surf normal for opposite face
    // orientations)
    let uv_found = Point2::new(solution_vector[0], solution_vector[1]);

    let mut normal = surface.evaluate_normal(k, uv_found, Side::Left, Side::Left)?;
    let fu = faceuse(&b, eu)?.ok_or_else(|| null("EvaluateBinormalStepOff: no face use"))?;
    if b.faceuse(fu)?.orientation == OrientType::Opposite {
        normal = -normal;
    }

    // set output
    out.binormal = normal.cross(tangent);
    out.point = surface.evaluate_point(k, uv_found)?;
    out.face_normal = normal;
    out.uv = uv_found;
    Ok(None)
}

/// `IsConvexRadialSector`: true when, at `num_samples` evenly spaced interior samples
/// of the edge interval (stepped `20 * edge tolerance` into the faces when
/// `opt_step_off`), the face normals and the radial partner's binormals do not both
/// point the same way (beyond `tol_deg` degrees of concavity; `0`: beyond
/// `-SM_EFF_ZERO`).
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id; [`SolidError::InvalidInput`] where
/// upstream dereferences null (no edge, no primary edge use, no radial partner); every
/// [`evaluate_binormal_step_off`] error on either edge use, where upstream's `SER`
/// returns `TRUE` (`WR-84`). An edge use outside a loop is refused with status 1007
/// ("only an edge use in a loop has a binormal"): it bounds no face, so it has no
/// sector. `num_samples == 0` evaluates nothing and returns `true` for any edge use.
pub fn is_convex_radial_sector(
    k: &Kernel,
    b: &mut Brep,
    eu: EdgeuseId,
    num_samples: u64,
    opt_step_off: bool,
    tol_deg: f64,
) -> Result<bool> {
    // locals: radial partner, edge->Interval
    let radial_eu = radial(b, eu)?;
    let e = edge(b, eu)?.ok_or_else(|| null("IsConvexRadialSector: edge use without edge"))?;
    let ivl = b.edge(e)?.interval;
    let step_off_dist = if opt_step_off {
        20.0 * b.edge(e)?.tolerance
    } else {
        0.0
    };

    // convert to radians
    let dot_product_limit = if tol_deg == 0.0 {
        -EFF_ZERO
    } else {
        det::cos(PI * (90.0 - tol_deg) / 180.0)
    };

    let options = StepOffOptions::default();
    // for every requested sample point
    for i in 0..num_samples {
        // sample evenly skipping endPoints
        let t = (i as f64 + 1.0) / (num_samples as f64 + 1.0);
        let param = ivl.evaluate(t);

        // SER in an SmBoolean function returns a failing status as TRUE upstream; the
        // port propagates it (WR-84)
        let r = evaluate_binormal_step_off(k, b, eu, param, step_off_dist, &options)?;
        let radial_eu =
            radial_eu.ok_or_else(|| null("IsConvexRadialSector: edge use without radial"))?;
        let r2 = evaluate_binormal_step_off(k, b, radial_eu, param, step_off_dist, &options)?;
        let (mut bin, mut norm, mut bin2, mut norm2) =
            (r.binormal, r.face_normal, r2.binormal, r2.face_normal);
        if tol_deg != 0.0 {
            bin = bin.unitize_or_z();
            norm = norm.unitize_or_z();
            bin2 = bin2.unitize_or_z();
            norm2 = norm2.unitize_or_z();
        }

        // In a blend of one ([`CuspScope`]): at a knife-edge cusp (tangent faces whose
        // binormals point the same way), the first-order dots vanish: decide which side each face curves toward from their
        // second-order normal curvatures along the binormal, matching `sector_sides`.
        // When second-order evaluation fails (e.g. a degenerate surface point along the
        // knife edge) or the faces osculate, fall back to the first-order test below.
        if tol_deg == 0.0 && !opt_step_off && CuspScope::open(k) {
            if let CuspSector::Decided(convex) =
                cusp_sector_is_convex_from_eval(k, b, eu, radial_eu, param, &r, &r2)?
            {
                if !convex {
                    return Ok(false);
                }
                continue;
            }
        }

        // when SurfaceNormal is in same direction of OtherSurface Binormal - its not
        // convex
        if norm2.dot(bin) > dot_product_limit && norm.dot(bin2) > dot_product_limit {
            return Ok(false);
        }
    }

    Ok(true)
}

/// Not upstream: while one is held, the sector of a knife edge is read from how its two faces
/// curve away from each other ([`cusp_sector_is_convex_from_eval`]). A blend of a concave knife edge
/// holds one, as its ball lies in the air of the cusp. Every other operation reads the sector as
/// upstream, never concave: a round of an edge that only ends at a knife edge builds by it.
#[derive(Debug)]
pub struct CuspScope {
    open: Arc<AtomicU32>,
}

impl CuspScope {
    /// Opens a scope on `k`.
    #[must_use]
    pub fn new(k: &Kernel) -> Self {
        let open = Arc::clone(&k.cusp_scopes);
        open.fetch_add(1, Ordering::Relaxed);
        Self { open }
    }

    /// Whether one is held on `k`.
    #[must_use]
    pub fn open(k: &Kernel) -> bool {
        k.cusp_scopes.load(Ordering::Relaxed) != 0
    }
}

impl Drop for CuspScope {
    fn drop(&mut self) {
        self.open.fetch_sub(1, Ordering::Relaxed);
    }
}

/// Outcome of second-order radial-sector classification at a knife-edge cusp.
#[derive(Debug)]
pub enum CuspSector {
    /// Resolved from the faces' second-order normal curvatures (`true`: reflex / concave
    /// on the material shell; `false`: convex knife edge on the material shell).
    Decided(bool),
    /// Not a cusp, osculating to second order, or missing face/surface geometry: fall
    /// back to the first-order dot test.
    Undecided,
    /// A second-order evaluation (`evaluate_binormal_uv` or normal-section solve) failed
    /// while the first-order answer exists: fall back to the first-order dot test while
    /// keeping the evaluation error distinct from [`Self::Undecided`].
    EvalFailed(SolidError),
}

/// Second-order radial-sector convexity at a knife-edge cusp from the step-off-free
/// [`BinormalEval`] pair at `param` on `eu` and its radial partner `radial_eu`.
///
/// Returns [`CuspSector::Undecided`] when the faces do not form a knife-edge cusp
/// (smooth 180-degree edge, non-tangent dihedral edge, osculating faces to second order,
/// or missing face/surface geometry), and [`CuspSector::EvalFailed`] when the extra
/// second-order solve errors on a degenerate point so callers can fall back to the
/// first-order dot test without conflating failure with geometry.
///
/// # Errors
///
/// Propagates topology lookup errors as well as unported, cancellation, and preparation
/// errors from [`evaluate_binormal_uv`] and [`evaluate_inward_normal_section`].
pub fn cusp_sector_is_convex_from_eval(
    k: &Kernel,
    b: &mut Brep,
    eu: EdgeuseId,
    radial_eu: EdgeuseId,
    param: f64,
    first: &BinormalEval,
    second: &BinormalEval,
) -> Result<CuspSector> {
    let u_bin = first.binormal.unitize_or_z();
    let u_norm = first.face_normal.unitize_or_z();
    let u_bin2 = second.binormal.unitize_or_z();
    let u_norm2 = second.face_normal.unitize_or_z();
    if !(u_bin.dot(u_bin2) > 0.0
        && (u_norm2.dot(u_bin).abs() < EFF_ZERO_SQRT || u_norm.dot(u_bin2).abs() < EFF_ZERO_SQRT))
    {
        return Ok(CuspSector::Undecided);
    }
    cusp_sector_is_convex(k, b, eu, radial_eu, param, u_norm, u_norm2)
}

/// Evaluate `surface`'s normal section at `uv` along `direction` from the interior side
/// of the UV domain indicated by `uv_dir` (`Side::Left` when the component is
/// nonnegative, `Side::Right` otherwise).
///
/// # Errors
///
/// Propagates errors from [`Surface::evaluate_normal_section`].
pub fn evaluate_inward_normal_section(
    k: &Kernel,
    surface: &Surface,
    uv: Point2,
    uv_dir: Vec2,
    direction: Vec3,
) -> Result<SurfaceNormalSection> {
    let u_side = if uv_dir.x >= 0.0 {
        Side::Left
    } else {
        Side::Right
    };
    let v_side = if uv_dir.y >= 0.0 {
        Side::Left
    } else {
        Side::Right
    };
    surface.evaluate_normal_section(k, uv, u_side, v_side, direction)
}

/// Per-face normal curvature outcome for [`cusp_sector_is_convex`].
enum CuspCurvature {
    Value(Vec3),
    Missing,
    EvalFailed(SolidError),
}

fn propagate_or_eval_failed(e: SolidError) -> Result<CuspCurvature> {
    if e.is_unported_or_cancelled() || matches!(e, SolidError::PreparationRequired { .. }) {
        Err(e)
    } else {
        Ok(CuspCurvature::EvalFailed(e))
    }
}

/// Second-order radial-sector convexity at a knife-edge cusp (`param` on `eu` and its
/// radial partner `radial_eu`, whose binormals point the same way and whose first-order
/// normal/binormal dots vanish).
///
/// Moving a small distance `s` along the common binormal into each face places face `j`
/// at height `s^2/2 * kappa_j * N_j`. Face `1` lies on face `0`'s `+norm0` side when
/// `(kappa_1 N_1 - kappa_0 N_0) . norm0 > 0` (the `+norm` sector closes to 0, so
/// `is_convex_radial_sector` is `false`), and on its `-norm0` side when `< 0` (the
/// `+norm` sector spans a full turn, so `is_convex_radial_sector` is `true`, e.g. a
/// concave knife edge on the material shell). Returns [`CuspSector::Undecided`] when the
/// faces osculate to second order or a face/surface lookup yields `None`, and
/// [`CuspSector::EvalFailed`] when a second-order surface evaluation errors.
fn cusp_sector_is_convex(
    k: &Kernel,
    b: &mut Brep,
    eu: EdgeuseId,
    radial_eu: EdgeuseId,
    param: f64,
    norm0: Vec3,
    norm1: Vec3,
) -> Result<CuspSector> {
    let k0 = match cusp_normal_curvature(k, b, eu, param)? {
        CuspCurvature::Value(v) => v,
        CuspCurvature::Missing => return Ok(CuspSector::Undecided),
        CuspCurvature::EvalFailed(e) => return Ok(CuspSector::EvalFailed(e)),
    };
    let k1 = match cusp_normal_curvature(k, b, radial_eu, param)? {
        CuspCurvature::Value(v) => v,
        CuspCurvature::Missing => return Ok(CuspSector::Undecided),
        CuspCurvature::EvalFailed(e) => return Ok(CuspSector::EvalFailed(e)),
    };
    let diff = k1 - k0;
    let part0 = diff.dot(norm0);
    let part1 = (-diff).dot(norm1);
    let tol = EFF_ZERO * (1.0 + k0.length() + k1.length());
    if part0 < -tol && part1 < -tol {
        Ok(CuspSector::Decided(true))
    } else if part0 > tol && part1 > tol {
        Ok(CuspSector::Decided(false))
    } else {
        Ok(CuspSector::Undecided)
    }
}

/// Normal curvature vector `kappa * surface_normal` of `eu`'s face along its binormal at
/// `param`, evaluated from the face's interior side of the UV domain.
fn cusp_normal_curvature(
    k: &Kernel,
    b: &mut Brep,
    eu: EdgeuseId,
    param: f64,
) -> Result<CuspCurvature> {
    let opts = BinormalOptions {
        want_uv_vector: true,
    };
    let ev = match evaluate_binormal_uv(k, b, eu, param, false, &opts) {
        Ok(ev) => ev,
        Err(e) => return propagate_or_eval_failed(e),
    };
    let Some(f) = face(b, eu)? else {
        return Ok(CuspCurvature::Missing);
    };
    let Some(surface) = face_surface(b, f)? else {
        return Ok(CuspCurvature::Missing);
    };
    let uv_dir = ev.uv_vector.unwrap_or(Vec2::new(0.0, 0.0));
    match evaluate_inward_normal_section(k, surface, ev.eval.uv, uv_dir, ev.eval.binormal) {
        Ok(sec) => Ok(CuspCurvature::Value(sec.normal * sec.curvature)),
        Err(e) => propagate_or_eval_failed(e),
    }
}

// ---- UV trim curves -----------------------------------------------------------------------

/// `RebuildUVTrimCurve`: computes a new UV trim curve and attaches it with its
/// largest distance to the surface, deleting the attached one.
///
/// # Errors
///
/// [`SolidError::Unported`] from `CreateUVTrimCurve`'s deferred callees; errors of
/// [`set_uv_trim_curve`].
pub fn rebuild_uv_trim_curve(k: &Kernel, b: &mut Brep, eu: EdgeuseId) -> Result<()> {
    // create new TrimCurve
    let created = create_uv_trim_curve(k, b, eu, false, None)?;
    let (max_distance_to_surface, new_uv_trim_curve) = (created.max_dist_to_surf, created.curve);

    // Attach to Edgeuse - replace existing data when needed
    set_uv_trim_curve(
        b,
        eu,
        UvTrimCurveArg::New(Box::new(new_uv_trim_curve)),
        max_distance_to_surface,
        true,
        None,
    )?;
    Ok(())
}

/// The outputs of [`check_and_set_uv_trim_curve`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CheckAndSetUvTrimCurve {
    /// `rdMaxDistToSurf`: the distance between the edge curve and the UV curve on
    /// the surface, set only when the curve was good enough.
    pub max_dist_to_surf: Option<f64>,
    /// `rbTrimReplaced`: the curve is now the edge use's UV trim curve.
    pub trim_replaced: bool,
}

/// `CheckAndSetUVTrimCurve`: attaches `uv_trim_curve` when the edge curve and the
/// curve traced on the face's surface are close: their 8-sample distance is below
/// `100 *` the B-rep tolerance or a tenth of the edge's approximate length (then
/// measured precisely unless it is below a thousandth of the B-rep tolerance). With
/// `adjust_tolerances`, when the edge tolerance is below twice that distance, a
/// re-dropped UV curve replaces it if it is more than twice as close, else the edge
/// tolerance grows. Otherwise the old UV trim curve (and drop-curve record) is put
/// back.
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id; [`SolidError::InvalidInput`] where
/// upstream dereferences null (no face, surface, edge, edge curve, mate, B-rep);
/// the first distance measurement's error (returned after the old curve is restored);
/// errors of the precise measurement; [`SolidError::Unported`] for a non-B-spline
/// surface (`curve.crv_on_surf`), `CreateUVTrimCurve`'s deferred callees and
/// `SmEdge::SetTolerance` (`topology.edge`).
pub fn check_and_set_uv_trim_curve(
    k: &Kernel,
    b: &mut Brep,
    eu: EdgeuseId,
    uv_trim_curve_in: Curve,
    adjust_tolerances: bool,
    opt_drop_curve_fail: Option<&mut DropCurveFail<ObjectHandle>>,
) -> Result<CheckAndSetUvTrimCurve> {
    // init output
    let mut out = CheckAndSetUvTrimCurve {
        max_dist_to_surf: None,
        trim_replaced: false,
    };

    // locals
    uv_trim_curve(b, eu)?;
    let f = face(b, eu)?.ok_or_else(|| null("CheckAndSetUVTrimCurve: edge use without face"))?;
    let e = edge(b, eu)?.ok_or_else(|| null("CheckAndSetUVTrimCurve: edge use without edge"))?;

    // save a copy of OldDropCurveFail data
    let old_drop_curve_fail = match drop_curve_fail(b, eu)?.0 {
        Some(old) => {
            let mut copy = DropCurveFail::default();
            copy.assign(old);
            copy.brep = brep_handle(b, eu)?;
            Some(copy)
        }
        None => None,
    };

    // attach pUVTrimCurve to this Edgeuse (FALSE = don't delete existing UVTrimCurve)
    let old_uv_trim_curve = set_uv_trim_curve(
        b,
        eu,
        UvTrimCurveArg::New(Box::new(uv_trim_curve_in)),
        0.0,
        false,
        opt_drop_curve_fail,
    )?;
    let uv_copy = uv_trim_curve(b, eu)?
        .0
        .ok_or_else(|| null("CheckAndSetUVTrimCurve: attached curve missing"))?
        .clone_for_evaluation()?;

    // define the 3D curve for the UVCurve projected through the Surface
    let surface = b
        .face(f)?
        .surface
        .as_ref()
        .ok_or_else(|| null("CheckAndSetUVTrimCurve: face without surface"))?;
    let map_3d = CrvOnSurf::new(k, uv_copy, surface.clone_for_evaluation()?, None, 0)?;
    let natural = map_3d.natural_interval();
    let map_3d = Curve::from(map_3d);
    let edge_rec = b.edge(e)?;
    let interval = edge_rec.interval;
    let edge_curve = edge_rec
        .curve
        .as_ref()
        .ok_or_else(|| null("CheckAndSetUVTrimCurve: edge without curve"))?;

    // find approx max dist between edge and 3d Projection of UVCurve through the
    // Surface using 8 sample points
    let rtn = edge_curve.curve_max_distance_between(
        k,
        &interval,
        &map_3d,
        natural.min(),
        natural.max(),
        8,
        None,
    );
    let mut first_err = None;
    match rtn {
        Err(err) if err.is_unported_or_cancelled() => return Err(err),
        Err(err) => first_err = Some(err),
        // when MaxDist was computed without hiccups (the incorrect-direction flag is
        // set on every path a sampled measurement takes)
        Ok(md) if md.incorrect_dir == Some(false) => {
            let mut max_dist_to_surf = md.distance;
            let brep_tol = edge_brep(b, e)?
                .ok_or_else(|| null("CheckAndSetUVTrimCurve: edge without B-rep"))?
                .tolerance();

            // remember when EdgeCurve/UVTrimcurve distance is very close
            let precise_curve = max_dist_to_surf < brep_tol / 1000.00;

            // when the two curves are kind of close - mark the bUVGoodEnough bit as TRUE
            let mut uv_good_enough = max_dist_to_surf < brep_tol * 100.0;

            // give bad curves one last chance to be ok
            if !uv_good_enough {
                // check approx pEdgeCurve length with 10 sample points
                let (edge_length, _) = edge_curve.approximate_length(k, &interval, 10, false)?;

                // if max dist between curves is near the edge (based on edge length)
                if max_dist_to_surf < edge_length / 10.0 {
                    uv_good_enough = true;
                }
            }

            // when this UVCurve is GoodEnough and the curve is not Precise
            if uv_good_enough && !precise_curve {
                // find accurate max dist between edge and projected UVCurve
                let md2 = edge_curve.curve_max_distance_between(
                    k,
                    &interval,
                    &map_3d,
                    natural.min(),
                    natural.max(),
                    0,
                    None,
                )?;
                max_dist_to_surf = md2.distance;
                if md2.incorrect_dir != Some(false) {
                    uv_good_enough = false;
                }
            }

            // When UVTrimCurve is good enough
            if uv_good_enough {
                // save the max dist value for output
                out.max_dist_to_surf = Some(max_dist_to_surf);

                // when adjusting edge and face tolerances
                if adjust_tolerances {
                    let curr_tol = b.edge(e)?.tolerance;

                    // when edge tolerance is less than 2*max dist between curves
                    if curr_tol < 2.0 * max_dist_to_surf {
                        // Try reprojecting to get a better UV curve
                        let created = create_uv_trim_curve(k, b, eu, false, None)?;
                        let (mut tmp_max_dist_to_surf, tmp_uv_crv) =
                            (created.max_dist_to_surf, created.curve);
                        if max_dist_to_surf > tmp_max_dist_to_surf * 2.0 {
                            out.max_dist_to_surf = Some(max_dist_to_surf);
                            if !adjust_tolerances {
                                tmp_max_dist_to_surf = 0.0;
                            }
                            set_uv_trim_curve(
                                b,
                                eu,
                                UvTrimCurveArg::New(Box::new(tmp_uv_crv)),
                                tmp_max_dist_to_surf,
                                true,
                                None,
                            )?;
                        } else {
                            edge_set_tolerance(b, eu, 2.0 * max_dist_to_surf)?;
                        }
                    }
                }

                // done with this edgeuse - it has a good enough UVTrimCurve
                out.trim_replaced = true;
            }
        }
        Ok(_) => {}
    }

    // when UVTrimCurve was replaced - delete OldUVTrimCurve
    if !out.trim_replaced {
        // UV Curve was not very accurate - restore the old one
        let mut tgt_drop = old_drop_curve_fail;
        let arg = match old_uv_trim_curve {
            Some(c) => UvTrimCurveArg::New(Box::new(c)),
            None => UvTrimCurveArg::Null,
        };
        set_uv_trim_curve(b, eu, arg, 0.0, true, tgt_drop.as_mut())?;
    }

    match first_err {
        Some(err) => Err(err),
        None => Ok(out),
    }
}

// ---- notification -------------------------------------------------------------------------

/// `delete pEU`: `~SmEdgeuse` notifies `SM_NO_DESTRUCTION` (`Notify(op, this, NULL,
/// NULL)` through the edge use's context, `GetContext()`: the environment's, else
/// `k`'s), whose status it ignores ([`SolidError::Unported`] propagates); its UV trim
/// and drop-failure curves are dropped with its record; `~SmAObject`
/// (`ClearAttributes`) removes it from every attribute it uses.
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id; the notification's
/// [`SolidError::Unported`]; those of `ClearAttributes`.
pub fn destroy(
    k: &mut Kernel,
    b: &mut Brep,
    eu: EdgeuseId,
    env: &mut crate::topology::edge::NotifyEnv<'_>,
) -> Result<()> {
    b.edgeuse(eu)?;
    let this = (env.key_of)(crate::error::EntityRef::Edgeuse(eu));
    crate::topology::edge::with_object_context(k, env, |n| {
        crate::error::ignore_status(notify(
            b,
            eu,
            &mut *n.records,
            &mut *n.attributes,
            n.context.as_deref_mut(),
            NotifyOperation::Destruction,
            this,
            [Some(this), None, None],
        ))
    })?;
    b.remove_edgeuse_record(eu)?;
    env.attributes.clear_attributes(this.key)
}

/// `Notify`: a split (`SplitInBrep`, `Split`) or a geometry change (`ChangeGeometry`)
/// deletes the UV trim curve and resets the cached edge/face gaps of the edge use and
/// its mate; then the notification goes to [`topo::notify`] (`SmTopology::Notify`)
/// with `records`, `attributes` and `context`.
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id; [`SolidError::InvalidInput`] where
/// upstream dereferences null (no mate, and those of [`set_uv_trim_curve`]); errors of
/// [`topo::notify`].
pub fn notify<R: TopologyRecords + ?Sized>(
    b: &mut Brep,
    eu: EdgeuseId,
    records: &mut R,
    attributes: &mut AttributeStore,
    context: Option<&mut Context>,
    operation: NotifyOperation,
    this: ObjectRef,
    data: [Option<ObjectRef>; 3],
) -> Result<()> {
    use NotifyOperation as N;
    if matches!(operation, N::SplitInBrep | N::ChangeGeometry | N::Split) {
        // Clear UVTrimCurve (TRUE = delete existing UVTrimCurve)
        set_uv_trim_curve(b, eu, UvTrimCurveArg::Null, 0.0, true, None)?;

        // Clear Cached Gap data
        let mate_eu = mate(b, eu)?;
        b.edgeuse_mut(eu)?.max_edge_face_gap.reset();
        let m = mate_eu.ok_or_else(|| null("Notify: edge use without mate"))?;
        b.edgeuse_mut(m)?.max_edge_face_gap.reset();
    }

    // Propagate notification up hierarchy
    let [data1, data2, data3] = data;
    topo::notify(
        records, attributes, context, operation, this, data1, data2, data3,
    )
}

// ---- side and pole checks (SmEdgeuse::IsEdgeuseSideInSurface, HasDogLegNearPole) ----------

/// `SM_IS_CONTAINED(c, a, b)` (`SmMath.h`): `c` inside or on `[a, b]` (either order),
/// widened by `SmTol::GetScaledZero(a, b)`.
fn is_contained(c: f64, a: f64, b: f64) -> bool {
    let tz = crate::geom::tol::scaled_zero2(&a, &b);
    ((a <= c + tz) && (c - tz <= b)) || ((b <= c + tz) && (c - tz <= a))
}

/// `SM_DEG2RAD(adeg)` = `adeg * (SM_PI / 180.0)`.
fn deg_to_rad(deg: f64) -> f64 {
    deg * (PI / 180.0)
}

/// The result of [`is_edgeuse_side_in_surface`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EdgeuseSide {
    /// The return value: `true` when the inside side of the edge use lies in the
    /// surface's domain.
    pub in_surface: bool,
    /// `*pOptOnNaturalBoundary`: `true` unless a sample point off every natural boundary
    /// was found.
    pub on_natural_boundary: bool,
}

/// `SmEdgeuse::IsEdgeuseSideInSurface(lSmpCount, pOptPeriodicU, pOptPeriodicV,
/// pOptOnNaturalBoundary)`: drops `smp_count` points of the edge curve (in edge use
/// order) onto the face's surface and classifies them against the natural UV domain's
/// sides (to the larger of the surface's zone tolerance and the edge's tolerance, the edge's
/// counted up to the contact tolerance, mapped to UV in U and in V, [`zone_reach_3d`];
/// upstream to twice the surface zone tolerance; not upstream: a periodic side, a seam,
/// to the edge's own tolerance, docs/booleans.md "Seams and poles", on the side its UV trim
/// curve runs along where it has one there;
/// nor upstream: a sample that close to two opposite sides lies on the nearer, WR-18540).
/// A sample off every side answers `true` at once. Otherwise the edge use runs along a
/// side: a degenerate edge (its sample box below twice the zone tolerance) is `true`, and else
/// the UV steps must run the way that side's inside requires (all but one of them;
/// for a periodic side without UV trim curve either way). An edge use without face,
/// surface or edge is `true`. `periodic_u` / `periodic_v` override
/// `SmSurface::IsPeriodic`.
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id; [`SolidError::InvalidInput`] for an edge
/// without curve (upstream dereferences null); those of `IsPeriodic`, the curve and
/// surface evaluations and `MapTo2d` that upstream does not ignore. A sample whose
/// point or drop fails answers `true` (the fork's "cannot tell", tangency-labs/smlib
/// 666242b; upstream ignores those statuses). [`SolidError::Unported`] propagates.
pub fn is_edgeuse_side_in_surface(
    k: &Kernel,
    b: &Brep,
    eu: EdgeuseId,
    smp_count: u64,
    periodic_u: Option<bool>,
    periodic_v: Option<bool>,
) -> Result<EdgeuseSide> {
    use crate::geom::extent2d::{SS_UMAX, SS_UMIN, SS_VMAX, SS_VMIN};
    use crate::geom::extent3d::Extent3d;
    use crate::nurbs::b_spline_surface::SurfParamType;
    use crate::surface::surface::p1::{map_to_2d_dir, zone_tol_3d};
    use crate::surface::surface::p5::DropPointOptions;

    // init return and ouput vals
    let mut rtn = true;
    let mut out = EdgeuseSide {
        in_surface: true,
        on_natural_boundary: true,
    };

    // locals
    let f = face(b, eu)?;
    let surface = match f {
        Some(f) => b.face(f)?.surface.as_ref(),
        None => None,
    };
    let e = edge(b, eu)?;

    // no work - missing Face, Surface, or Edge
    let (Some(surface), Some(e)) = (surface, e) else {
        return Ok(out);
    };

    // classify periodic surface
    let uv_domain = surface.natural_uv_domain_with_nurb(k)?;
    let periodic_u = match periodic_u {
        Some(p) => p,
        None => surface.is_periodic(k, &uv_domain, SurfParamType::U)?,
    };
    let periodic_v = match periodic_v {
        Some(p) => p,
        None => surface.is_periodic(k, &uv_domain, SurfParamType::V)?,
    };

    // locals
    let edge_rec = b.edge(e)?;
    let edge_curve = edge_rec
        .curve
        .as_ref()
        .ok_or_else(|| null("IsEdgeuseSideInSurface: edge without curve"))?;
    let edge_interval = edge_rec.interval;
    let same = orientation(b, eu)? == OrientType::Same;
    let mut uv_drop_points: Vec<Point2> = Vec::new();
    let mut uv_classify = SS_UMIN | SS_VMIN | SS_UMAX | SS_VMAX;
    // `SmPoint2d` / `SmPoint3d` default to undefined coordinates
    let mut uv_drop_point = Point2::UNDEF;
    let u_dir = Vec2::new(1.0, 0.0);
    let v_dir = Vec2::new(0.0, 1.0);
    let (mut up_u, mut down_u, mut up_v, mut down_v) = (0_u64, 0_u64, 0_u64, 0_u64);
    let mut edge_box_3d = Extent3d::default();
    let uv_trim_curve = uv_trim_curve(b, eu)?.0;

    // Tol = 3d Surface Zone Tol mapped for each sample point to 2d through the surface
    // function
    let surf_zone_tol_3d = zone_tol_3d(k, surface)?;
    let edge_tol_3d = edge_rec.tolerance;

    // for every sample point - check for Edgeuse point on Surface boundary whose inside
    // direction points out of the Surface domain
    for ii in 0..smp_count {
        // param
        let last = smp_count.wrapping_sub(1);
        let norm_param = if same {
            if ii == 0 {
                0.0
            } else if ii == last {
                1.0
            } else {
                ii as f64 / last as f64
            }
        } else if ii == 0 {
            1.0
        } else if ii == last {
            0.0
        } else {
            1.0 - (ii as f64 / last as f64)
        };
        let param = edge_interval.evaluate(norm_param);

        // Edge->3d Point (status ignored upstream: a failed evaluation leaves the last
        // point; a sample that cannot be evaluated or dropped gives no evidence, TRUE,
        // as the fork has it: tangency-labs/smlib 666242b)
        let Some(edge_point) = ignored(edge_curve.evaluate_point(k, param))? else {
            return Ok(out);
        };

        // next Drop GuessUV = UVTrimCurve(dParam) or last Drop point
        let mut guess = None;
        if let Some(trim) = uv_trim_curve {
            let Some(uv_trim_curve_3d) = ignored(trim.evaluate_point(k, param))? else {
                return Ok(out);
            };
            guess = Some(Point2::new(uv_trim_curve_3d.x, uv_trim_curve_3d.y));
        } else if ii > 0 {
            guess = uv_drop_points.last().copied();
        }

        // Drop Point (a failed drop gives no evidence, as the fork)
        let opts = DropPointOptions {
            guess_uv: guess,
            operation: SolverOperation::Minimize,
            ..DropPointOptions::default()
        };
        let drop = surface
            .drop_point::<crate::surface::surface::p4::NoObject>(k, edge_point, &uv_domain, &opts);
        match ignored(drop)? {
            // with a guess `rResultUV` starts as the guess; without one it is written
            // only by a successful drop
            Some(d) if d.success || guess.is_some() => uv_drop_point = d.result_uv,
            Some(_) => (),
            None => return Ok(out),
        }
        // (not upstream, solidcraft#41231) an edge along a closed surface's seam lies a hair to
        // either side of it, and past the seam its point drops at the domain's other end: the
        // trim curve says which end this edge use is at, so the drop is read a period on, there
        if let Some(trim) = uv_trim_curve.and(guess) {
            uv_drop_point = Point2::new(
                beside_trim(
                    uv_drop_point.x,
                    trim.x,
                    periodic_u.then(|| uv_domain.x_length()),
                ),
                beside_trim(
                    uv_drop_point.y,
                    trim.y,
                    periodic_v.then(|| uv_domain.y_length()),
                ),
            );
        }

        // Tol  2d mapping of Surface ZoneTol3d (not upstream: a periodic side is a seam,
        // which bounds no material, so the edge runs along it only within the edge's own
        // tolerance; docs/booleans.md, "Seams and poles"; nor upstream: the sample, a point
        // of the edge dropped onto the surface, and the side, of the surface, are one place
        // within the larger of the two objects' own tolerances, not within upstream's twice
        // the surface's, and not within the contact tolerance either, which decides contacts
        // between two operands' curves and is no statement of this face: a face and edges
        // held to 1e-7 with an edge 1.17e-6 inside its domain's side read that edge as on
        // the side, running the wrong way, #17689. The edge's tolerance counts up to the
        // contact tolerance, the band before, so no body that band took is refused; a NaN
        // surface tolerance stays NaN, within which nothing lies; docs/booleans.md, "The
        // coincidence rule")
        let size = edge_point
            .x
            .abs()
            .max(edge_point.y.abs())
            .max(edge_point.z.abs());
        let edge_part = edge_tol_3d.min(contact_tol_3d(k));
        let side_zone_3d = if edge_part > surf_zone_tol_3d {
            edge_part
        } else {
            surf_zone_tol_3d
        };
        let side_tol_3d = |periodic: bool| {
            if periodic {
                edge_tol_3d
            } else {
                zone_reach_3d(side_zone_3d, size)
            }
        };
        let tol_2d_u = map_to_2d_dir(k, side_tol_3d(periodic_u), uv_drop_point, u_dir, surface)?;
        let tol_2d_v = map_to_2d_dir(k, side_tol_3d(periodic_v), uv_drop_point, v_dir, surface)?;

        // classify sUVPoint - to those tolerances mapped to 2d (diff in U and V
        // directions)
        let uv_loc_u = uv_domain.point_boundaries(uv_drop_point, tol_2d_u) & (SS_UMIN | SS_UMAX);
        let uv_loc_v = uv_domain.point_boundaries(uv_drop_point, tol_2d_v) & (SS_VMIN | SS_VMAX);
        // (not upstream, tangency-labs/solidcraft#41283: the two sides of a seam are one place in
        // space, so a drop beside it says that the edge runs along the seam, not on which side
        // the face lies; the edge use's trim does. An edge a cut made one with the seam keeps
        // the cut's own curve, up to its tolerance beyond the seam, where its drop is a whole
        // period from the trim)
        let of_trim = |periodic: bool, loc: u32, tol_2d, sides: u32| match guess {
            Some(at) if periodic && loc != 0 && uv_trim_curve.is_some() => {
                match uv_domain.point_boundaries(at, tol_2d) & sides {
                    0 => loc,
                    side => side,
                }
            }
            _ => loc,
        };
        let uv_loc_u = of_trim(periodic_u, uv_loc_u, tol_2d_u, SS_UMIN | SS_UMAX);
        let uv_loc_v = of_trim(periodic_v, uv_loc_v, tol_2d_v, SS_VMIN | SS_VMAX);
        // (not upstream, WR-18540: a sample within the band of both opposite sides, where the
        // domain is narrower than twice the band, lies on the nearer of the two, and on neither
        // when it is midway; upstream keeps both, and its direction test then holds the edge to
        // the side it tests first, U-min before U-max, V-min before V-max)
        let nearer = |loc: u32, lo: u32, hi: u32, to_lo: f64, to_hi: f64| {
            if loc != lo | hi {
                loc
            } else if to_lo < to_hi {
                lo
            } else if to_hi < to_lo {
                hi
            } else {
                0
            }
        };
        let (p, d) = (uv_drop_point, &uv_domain);
        let uv_loc_u = nearer(
            uv_loc_u,
            SS_UMIN,
            SS_UMAX,
            (p.x - d.u_min()).abs(),
            (d.u_max() - p.x).abs(),
        );
        let uv_loc_v = nearer(
            uv_loc_v,
            SS_VMIN,
            SS_VMAX,
            (p.y - d.v_min()).abs(),
            (d.v_max() - p.y).abs(),
        );
        let uv_loc = uv_loc_u | uv_loc_v;

        // save the drop and classify data per sample point
        edge_box_3d.add_point(edge_point);
        uv_drop_points.push(uv_drop_point);

        // accumulate the classifications and the UV incremental step directions
        uv_classify &= uv_loc;
        if let (Some(prev), Some(cur)) = (uv_drop_points.iter().rev().nth(1), uv_drop_points.last())
        {
            if prev.x < cur.x {
                up_u += 1;
            }
            if prev.x > cur.x {
                down_u += 1;
            }
            if prev.y < cur.y {
                up_v += 1;
            }
            if prev.y > cur.y {
                down_v += 1;
            }
        }

        // low work - found a classify point not on a boundary
        if uv_classify == 0 {
            // both sides of this edgeuse are inside at this point, so return TRUE
            out.on_natural_boundary = false;
            return Ok(out);
        }
    }

    // any Edgeuse with an Edge which is degenerate (a database problem to be healed) is
    // classified as having a side inside the surface
    if edge_box_3d.max_dimension() < 2.0 * surf_zone_tol_3d {
        return Ok(out);
    }

    // check direction for edges running a natural boundary (all but one of the
    // increments in the right direction; either way for a periodic side without UV trim
    // curve, as upstream)
    let need = smp_count.wrapping_sub(2);
    let no_trim = uv_trim_curve.is_none();
    if uv_classify & SS_UMIN != 0 {
        rtn = down_v >= need || (no_trim && periodic_u && up_v >= need);
    } else if uv_classify & SS_UMAX != 0 {
        rtn = up_v >= need || (no_trim && periodic_u && down_v >= need);
    } else if uv_classify & SS_VMIN != 0 {
        rtn = up_u >= need || (no_trim && periodic_v && down_u >= need);
    } else if uv_classify & SS_VMAX != 0 {
        rtn = down_u >= need || (no_trim && periodic_v && up_u >= need);
    }

    // all done
    out.in_surface = rtn;
    Ok(out)
}

/// The parameter `dropped` of a point on a surface with the period `period` (`None` for one that is
/// not closed that way), moved by a period where that brings it nearer the trim curve's `trim`.
fn beside_trim(dropped: f64, trim: f64, period: Option<f64>) -> f64 {
    let Some(period) = period else {
        return dropped;
    };
    if dropped - trim > period / 2.0 {
        dropped - period
    } else if trim - dropped > period / 2.0 {
        dropped + period
    } else {
        dropped
    }
}

/// The result of [`has_dog_leg_near_pole`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DogLeg {
    /// The return value: `true` (a problem) when the UV trim curve's control polygon
    /// turns to follow a singular side of the surface domain.
    pub has_dog_leg: bool,
    /// `*pOptIndx`: the control point index at the first turn (unset upstream when there
    /// is none).
    pub index: Option<usize>,
}

/// `SmEdgeuse::HasDogLegNearPole(pOptIndx)`: whether the UV trim curve of the edge use
/// (its own or its mate's) has a control polygon that turns near a singular side of the
/// face surface's natural domain (within a fiftieth of the domain). A curve of the
/// intersectors' form (cubic, piecewise C0) is tested only at its first and last
/// Bezier segments with `smgu_IsDogLeg` (35 / 45 degrees); any other curve at every
/// interior control point near a singular side, by the polygon's bend there (over 50
/// degrees) with one leg within 10 degrees of the U direction and the other at 35 to
/// 145 degrees to it. No UV trim curve, no face surface or no singular side is `false`.
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id; those of `GetSingularities` and of the
/// curve's NURB (`SM_ERR` without one; upstream dereferences `NULL`);
/// [`SolidError::InvalidInput`] for an intersector-form polygon of fewer than four
/// points (upstream reads before the array) or a UV trim curve that is not an
/// `SmBSplineCurve`.
pub fn has_dog_leg_near_pole(k: &Kernel, b: &Brep, eu: EdgeuseId) -> Result<DogLeg> {
    use crate::curve::curve::CurveKind;
    use crate::geom::extent2d::{SS_NONE, SS_UMAX, SS_UMIN, SS_VMAX, SS_VMIN};
    use crate::geom::geom_utility::p1::is_dog_leg;
    use crate::math::rad_to_deg;
    use std::borrow::Cow;

    let mut out = DogLeg {
        has_dog_leg: false,
        index: None,
    };

    // no work - no UVTrimCurve to check
    let Some(uv_trim_curve) = uv_trim_curve(b, eu)?.0 else {
        return Ok(out);
    };

    // no work - no Surface to check
    let Some(f) = face(b, eu)? else {
        return Ok(out);
    };
    let Some(surface) = b.face(f)?.surface.as_ref() else {
        return Ok(out);
    };

    // rtn: SM_SS_NONE or an orof: SM_SS_UMIN, SM_SS_VMIN, SM_SS_UMAX, SM_SS_VMAX
    let sing = surface
        .get_singularities_of_face(k, crate::topology::face::p2::tolerance(b, f)?, false, false)?
        .singular;

    // no work - no Singularities to check
    if sing == SS_NONE {
        return Ok(out);
    }

    // locals
    let uv_domain = surface.natural_uv_domain_with_nurb(k)?;
    let tol_dist_u = uv_domain.x_length() / 50.0;
    let tol_dist_v = uv_domain.y_length() / 50.0;
    let u_min = uv_domain.u_min();
    let u_max = uv_domain.u_max();
    let v_min = uv_domain.v_min();
    let v_max = uv_domain.v_max();

    // BSpline Control Points (GetPolygon makes a missing NURB)
    let base: Cow<'_, crate::nurbs::b_spline_curve::BSplineCurve> = match uv_trim_curve.kind() {
        CurveKind::BSpline(c) => Cow::Borrowed(c),
        CurveKind::Line(c) => c.base_with_nurb()?,
        CurveKind::Ellipse(c) => Cow::Borrowed(c.base()),
        CurveKind::Parabola(c) => Cow::Borrowed(c.base()),
        CurveKind::Hyperbola(c) => Cow::Borrowed(c.base()),
        _ => {
            return Err(null(
                "HasDogLegNearPole: UV trim curve is not an SmBSplineCurve",
            ))
        }
    };
    // without the polygon or the angles the edge use is not shown to dog-leg, as the
    // fork (tangency-labs/smlib 666242b)
    let control_points = match base.polygon(&base.natural_interval()) {
        Err(e) if !e.is_unported_or_cancelled() => return Ok(out),
        r => r?,
    };
    let num = control_points.len();
    let uv = |i: usize| -> Result<Vec2> {
        control_points
            .get(i)
            .map(|p| Vec2::new(p.x, p.y))
            .ok_or_else(|| null("HasDogLegNearPole: control point index out of range"))
    };
    let on_sing = |p: &Point3| {
        let on_u = ((sing & SS_UMIN) != 0 && (p.x - u_min).abs() < tol_dist_u)
            || ((sing & SS_UMAX) != 0 && (p.x - u_max).abs() < tol_dist_u);
        let on_v = ((sing & SS_VMIN) != 0 && (p.y - v_min).abs() < tol_dist_v)
            || ((sing & SS_VMAX) != 0 && (p.y - v_max).abs() < tol_dist_v);
        (on_u, on_v)
    };

    // Special case curves built by the intersectors and DropCurve (expected to be the
    // common case for UVTrimCurves)
    if base.is_intersector_approx()? {
        // tunable locals
        let perp_vec_deg = 35.0;
        let parallel_vec_deg = 45.0;

        // see if start/end is on a singularity
        for ii in 0..2usize {
            // iter 0=Start Seg, 1=End Seg (`lNum - 4` is unsigned upstream)
            let indx = if ii == 0 {
                0
            } else {
                num.checked_sub(4)
                    .ok_or_else(|| null("HasDogLegNearPole: fewer than four control points"))?
            };

            // beg/end ControlPoint
            let cpt = control_points
                .get(indx + ii * 3)
                .ok_or_else(|| null("HasDogLegNearPole: control point index out of range"))?;

            // check for control points near constant U / V Singularity boundaries
            let (on_sing_u, on_sing_v) = on_sing(cpt);

            // when start/end UVTrimCurve segment starts/ends on Pole and has a dog-leg shape
            if (on_sing_u || on_sing_v)
                && is_dog_leg(
                    uv(indx)?,
                    uv(indx + 1)?,
                    uv(indx + 2)?,
                    uv(indx + 3)?,
                    perp_vec_deg,
                    parallel_vec_deg,
                )
            {
                // set optional output
                out.index = Some(indx + 1);
                out.has_dog_leg = true;
                break;
            }
        }
    } else {
        // UVTrimCurve was not created by an intersector or dropCurve

        // for every control point - see if its near the singularity boundary
        let mut ii = 0usize;
        while ii < num && !out.has_dog_leg {
            let cpt = *control_points
                .get(ii)
                .ok_or_else(|| null("HasDogLegNearPole: control point index out of range"))?;

            // check for control points near constant U / V Singularity boundaries
            let (do_u_check, do_v_check) = on_sing(&cpt);

            // when control point is near singularity boundary
            if do_u_check || do_v_check {
                // for U and V checks
                for jj in 0..2 {
                    // skip check when control point is not near constant U / V poles
                    if jj == 0 && !do_u_check {
                        continue;
                    }
                    if jj == 1 && !do_v_check {
                        continue;
                    }

                    // when control point is an interior control point
                    if ii != 0 && ii + 1 < num {
                        let last_cpt = *control_points.get(ii - 1).ok_or_else(|| {
                            null("HasDogLegNearPole: control point index out of range")
                        })?;
                        let next_cpt = *control_points.get(ii + 1).ok_or_else(|| {
                            null("HasDogLegNearPole: control point index out of range")
                        })?;
                        let last_vec = cpt - last_cpt;
                        let next_vec = next_cpt - cpt;

                        // Angle in Control Polygon at target ControlPoint (a zero vector
                        // gives 0 upstream; the fork ends the scan with no dog-leg). A
                        // point without its angles is no evidence either way: skip it
                        // (the angles do not depend on jj) and go on to the next one.
                        let Ok(ang_vec_rad) = last_vec.angle_between(next_vec) else {
                            break;
                        };

                        // Angles between ControlPolygon Next/Last Vecs and the
                        // singularity direction (upstream sets [1 0 0] for both checks)
                        let sing_vec = Vec3::new(1.0, 0.0, 0.0);
                        let Ok(ang_last_pole_rad) = last_vec.angle_between(sing_vec) else {
                            break;
                        };
                        let Ok(ang_next_pole_rad) = next_vec.angle_between(sing_vec) else {
                            break;
                        };

                        let ang_last_pole_deg = rad_to_deg(ang_last_pole_rad);
                        let ang_next_pole_deg = rad_to_deg(ang_next_pole_rad);

                        // when ControlPolygon turns and one CtrlPolygon segment runs along
                        // the singularity and one does not
                        if ang_vec_rad > deg_to_rad(50.0)
                            && (((is_contained(ang_last_pole_deg, 0.0, 10.0)
                                || is_contained(ang_last_pole_deg, 170.0, 180.0))
                                && is_contained(ang_next_pole_deg, 35.0, 145.0))
                                || ((is_contained(ang_next_pole_deg, 0.0, 10.0)
                                    || is_contained(ang_next_pole_deg, 170.0, 180.0))
                                    && is_contained(ang_last_pole_deg, 35.0, 145.0)))
                        {
                            // call it a turn and quit
                            out.has_dog_leg = true;
                            out.index = Some(ii);
                            break;
                        }
                    }
                }
            }
            ii += 1;
        }
    }

    // all done
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::topology::{Edge, EdgeId, Edgeuse, EdgeuseOwner, Vertex};

    /// A B-rep with one edge holding a single loop-less edge use.
    fn lone_edgeuse() -> (Brep, EdgeuseId) {
        let mut b = Brep::new();
        let v = b
            .add_vertex_record(Vertex {
                point: Point3::new(0.0, 0.0, 0.0),
                tolerance: 0.0,
                ..Vertex::default()
            })
            .unwrap();
        let eu = EdgeuseId::from_index(0);
        let e = b
            .add_edge_record(Edge {
                vertices: [v, v],
                edgeuses: vec![eu],
                interval: Extent1d::from_min_max(0.0, 1.0),
                tolerance: 1e-6,
                curve: None,
            })
            .unwrap();
        let id = b
            .add_edgeuse_record(Edgeuse {
                edge: Some(e),
                owner: EdgeuseOwner::Unknown,
                ..Edgeuse::default()
            })
            .unwrap();
        (b, id)
    }

    // tangency-labs/smlib 666242b (SmEdgeuse::IsEdgeuseSideInSurface): a sample whose
    // point cannot be evaluated gives no evidence, `TRUE`, as for what it cannot
    // classify; upstream drops the unset point and classifies it. Coverage only: a
    // box's planes have no natural boundary, so upstream answers `TRUE` as well.
    #[test]
    fn issue_2009_side_in_surface_without_sample_points_is_true() {
        let mut k = Kernel::default();
        let b0 = crate::primitive::api_primitives::create_box(&mut k, Vec3::ZERO, 1.0, 2.0, 3.0)
            .unwrap();
        let on_k = Kernel::default();
        for eu in b0.edgeuses().ids() {
            if face(&b0, eu).unwrap().is_none() {
                continue;
            }
            let mut b = b0.clone_standing_for_self().unwrap();
            let e = edge(&b, eu).unwrap().unwrap();
            b.edge_mut(e).unwrap().curve = Some(Curve::from(
                crate::nurbs::b_spline_curve::BSplineCurve::new(3),
            ));
            let on = is_edgeuse_side_in_surface(&on_k, &b, eu, 5, None, None).unwrap();
            assert_eq!(
                on,
                EdgeuseSide {
                    in_surface: true,
                    on_natural_boundary: true
                }
            );
        }
    }

    #[test]
    fn tangent_sector_without_edge_is_false() {
        let mut b = Brep::new();
        let eu = b.add_edgeuse_record(Edgeuse::default()).unwrap();
        assert!(!is_tangent_sector(&Kernel::default(), &mut b, eu, 1.0, false, true).unwrap());
    }

    #[test]
    fn convex_with_no_samples_is_true() {
        let (mut b, eu) = lone_edgeuse();
        assert!(is_convex_radial_sector(&Kernel::default(), &mut b, eu, 0, true, 0.0).unwrap());
    }

    #[test]
    fn convex_samples_reach_evaluate_binormal() {
        // an edge use that is not in a loop has no radial partner: upstream
        // dereferences it
        let (mut b, eu) = lone_edgeuse();
        let e = is_convex_radial_sector(&Kernel::default(), &mut b, eu, 3, false, 2.0);
        assert!(!matches!(e, Err(ref x) if x.is_unported()));
    }

    #[test]
    fn step_off_needs_a_loop_edge_use() {
        // EvaluateBinormal rejects an edge use that is not in a loop (SM_ERR_INVALID_INPUT)
        let (mut b, eu) = lone_edgeuse();
        let e = evaluate_binormal_step_off(
            &Kernel::default(),
            &mut b,
            eu,
            0.5,
            0.1,
            &StepOffOptions::default(),
        )
        .unwrap_err();
        assert_eq!(e.upstream_status(), Some(1007));
    }

    #[test]
    fn rebuild_needs_a_face_use() {
        // CreateUVTrimCurve: NER(pFU)
        let (mut b, eu) = lone_edgeuse();
        let e = rebuild_uv_trim_curve(&Kernel::default(), &mut b, eu).unwrap_err();
        assert!(e.upstream_status().is_some());
    }

    #[test]
    fn notify_pre_edit_changes_nothing() {
        let (mut b, eu) = lone_edgeuse();
        let mut records = crate::topology::topology::NotifyRecords::new();
        let mut attrs = AttributeStore::default();
        let this = ObjectRef {
            type_code: super::super::p1::TYPE,
            key: crate::geom::attribute::ObjectKey(7),
        };
        notify(
            &mut b,
            eu,
            &mut records,
            &mut attrs,
            None,
            NotifyOperation::PreEdit,
            this,
            [None, None, None],
        )
        .unwrap();
        assert!(b.edgeuse(eu).unwrap().uv_trim_curve.is_none());
    }

    #[test]
    fn check_and_set_needs_a_face() {
        let (mut b, eu) = lone_edgeuse();
        let c = Curve::from(crate::nurbs::b_spline_curve::BSplineCurve::new(2));
        let e = check_and_set_uv_trim_curve(&Kernel::default(), &mut b, eu, c, false, None)
            .unwrap_err();
        assert!(matches!(e, SolidError::InvalidInput { .. }));
    }

    /// A `1 x 2 x 3` box and one of its edges `(brep, edge_id, convex_eu, concave_eu)`,
    /// where `convex_eu` lies in the solid shell (`IsConvexRadialSector == true`) and
    /// `concave_eu` (`mate` of `convex_eu`) lies in the infinite void shell
    /// (`IsConvexRadialSector == false`), with UV trim curves populated on the valid box.
    fn box_convex_and_concave_edgeuses() -> (Brep, EdgeId, EdgeuseId, EdgeuseId) {
        let mut k = Kernel::default();
        let mut b = crate::primitive::api_primitives::create_box(&mut k, Vec3::ZERO, 1.0, 2.0, 3.0)
            .unwrap();
        let e = b.edges().ids().next().unwrap();
        let first = *b.edge(e).unwrap().edgeuses.first().unwrap();
        let other = mate(&b, first).unwrap().unwrap();
        let first_convex = is_convex_radial_sector(&k, &mut b, first, 3, false, 0.0).unwrap();
        let other_convex = is_convex_radial_sector(&k, &mut b, other, 3, false, 0.0).unwrap();
        assert_ne!(first_convex, other_convex);
        let (convex_eu, concave_eu) = if first_convex {
            (first, other)
        } else {
            (other, first)
        };
        (b, e, convex_eu, concave_eu)
    }

    /// A wire: one line edge from the origin to (1, 0, 0) in a wire shell, its two edge
    /// uses owned by the shell (no loop, no face).
    fn wire_edgeuse() -> (Brep, EdgeuseId) {
        use crate::curve::line::{BoundedLineOptions, Line};
        use crate::topology::shell::{ShellMembers, ShellType};
        use crate::topology::{Region, Shell, Vertexuse, VertexuseOwner};
        let mut b = Brep::new();
        let r = b
            .add_region_record(Region {
                in_brep: true,
                ..Region::new()
            })
            .unwrap();
        let s = b
            .add_shell_record(Shell {
                faces: Vec::new(),
                region: Some(r),
                shell_type: ShellType::Wire,
                members: ShellMembers::Edgeuse(EdgeuseId::from_index(0)),
            })
            .unwrap();
        b.region_mut(r).unwrap().shells.push(s);
        let (p0, p1) = (Point3::new(0.0, 0.0, 0.0), Point3::new(1.0, 0.0, 0.0));
        let v0 = b
            .add_vertex_record(Vertex {
                point: p0,
                tolerance: 1e-6,
                ..Vertex::default()
            })
            .unwrap();
        let v1 = b
            .add_vertex_record(Vertex {
                point: p1,
                tolerance: 1e-6,
                ..Vertex::default()
            })
            .unwrap();
        let (eu0, eu1) = (EdgeuseId::from_index(0), EdgeuseId::from_index(1));
        let line = Line::bounded(
            p0,
            p1 - p0,
            &Extent1d::from_min_max(0.0, 1.0),
            &BoundedLineOptions::default(),
        );
        let e = b
            .add_edge_record(Edge {
                vertices: [v0, v1],
                edgeuses: vec![eu0, eu1],
                interval: Extent1d::from_min_max(0.0, 1.0),
                tolerance: 1e-6,
                curve: Some(Curve::from(line)),
            })
            .unwrap();
        for (i, v) in [v0, v1].into_iter().enumerate() {
            let eu = EdgeuseId::from_index(i as u32);
            let vu = b
                .add_vertexuse_record(Vertexuse {
                    vertex: Some(v),
                    owner: VertexuseOwner::Edgeuse(Some(eu)),
                    ..Vertexuse::default()
                })
                .unwrap();
            b.vertex_mut(v).unwrap().vertexuses.push(vu);
            b.add_edgeuse_record(Edgeuse {
                edge: Some(e),
                owner: EdgeuseOwner::Shell(Some(s)),
                vertexuse: Some(vu),
                orientation: if i == 0 {
                    OrientType::Same
                } else {
                    OrientType::Opposite
                },
                ..Edgeuse::default()
            })
            .unwrap();
        }
        (b, eu0)
    }

    #[test]
    fn wr84_valid_convex_and_concave_sectors_keep_their_answer() {
        let (b0, _, convex_eu, concave_eu) = box_convex_and_concave_edgeuses();
        let k = Kernel::default();
        for step_off in [false, true] {
            for tol_deg in [0.0, 2.0] {
                let mut b = b0.clone_standing_for_self().unwrap();
                assert!(
                    is_convex_radial_sector(&k, &mut b, convex_eu, 3, step_off, tol_deg).unwrap()
                );
                assert!(
                    !is_convex_radial_sector(&k, &mut b, concave_eu, 3, step_off, tol_deg).unwrap()
                );
            }
        }
    }

    #[test]
    fn wr84_step_off_leaving_face_domain_propagates() {
        let (mut b0, e, _, concave_eu) = box_convex_and_concave_edgeuses();
        let k = Kernel::default();

        // Inflate the edge tolerance so `20 * tolerance = 20.0` steps well outside the
        // `1 x 2 x 3` box face's UV domain (`EvaluateBinormalStepOff` -> `SM_ERR` 1001).
        b0.edge_mut(e).unwrap().tolerance = 1.0;
        let mid_t = b0.edge(e).unwrap().interval.evaluate(0.5);
        let step_err = evaluate_binormal_step_off(
            &k,
            &mut b0.clone_standing_for_self().unwrap(),
            concave_eu,
            mid_t,
            20.0,
            &StepOffOptions::default(),
        )
        .unwrap_err();
        assert_eq!(step_err.upstream_status(), Some(1001));
        assert_eq!(
            step_err.topology_failure(),
            Some(&TopologyFailure::SteppedOffFace)
        );

        // Upstream's `SER` inside `SmBoolean` would call the concave sector convex; the
        // port propagates the step-off error.
        let mut b = b0;
        let err = is_convex_radial_sector(&k, &mut b, concave_eu, 3, true, 0.0).unwrap_err();
        assert_eq!(err.upstream_status(), Some(1001));
        assert_eq!(
            err.topology_failure(),
            Some(&TopologyFailure::SteppedOffFace)
        );

        // Without step-off (`step_off_dist == 0.0`) the concave sector still evaluates
        // as `false`, and `num_samples == 0` stays `true`.
        assert!(!is_convex_radial_sector(&k, &mut b, concave_eu, 3, false, 0.0).unwrap());
        assert!(is_convex_radial_sector(&k, &mut b, concave_eu, 0, true, 0.0).unwrap());
    }

    #[test]
    fn wr84_radial_partner_step_off_failure_propagates() {
        let (mut b0, e, _, concave_eu) = box_convex_and_concave_edgeuses();
        let k = Kernel::default();

        let radial_eu = radial(&b0, concave_eu).unwrap().unwrap();
        let f_self = face(&b0, concave_eu).unwrap().unwrap();
        let f_radial = face(&b0, radial_eu).unwrap().unwrap();
        assert_ne!(f_self, f_radial);

        let mid_t = b0.edge(e).unwrap().interval.evaluate(0.5);
        let radial_at_edge = evaluate_binormal(
            &k,
            &mut b0,
            radial_eu,
            mid_t,
            false,
            &BinormalOptions::default(),
        )
        .unwrap();

        // Shrink only the radial partner's face UV domain around its midpoint UV so a
        // `0.2` step (`20 * 0.01`) succeeds on `concave_eu` (`1 x 2 x 3` face) and fails
        // on `radial_eu` (`2e-4 x 2e-4` sliver domain), exercising the second call.
        b0.face_mut(f_radial).unwrap().uv_domain = crate::geom::extent2d::Extent2d::from_bounds(
            radial_at_edge.uv.x - 1e-4,
            radial_at_edge.uv.y - 1e-4,
            radial_at_edge.uv.x + 1e-4,
            radial_at_edge.uv.y + 1e-4,
        );
        b0.edge_mut(e).unwrap().tolerance = 0.01;

        assert!(evaluate_binormal_step_off(
            &k,
            &mut b0.clone_standing_for_self().unwrap(),
            concave_eu,
            mid_t,
            0.2,
            &StepOffOptions::default(),
        )
        .is_ok());
        let radial_err = evaluate_binormal_step_off(
            &k,
            &mut b0.clone_standing_for_self().unwrap(),
            radial_eu,
            mid_t,
            0.2,
            &StepOffOptions::default(),
        )
        .unwrap_err();
        assert_eq!(radial_err.upstream_status(), Some(1001));
        assert_eq!(
            radial_err.topology_failure(),
            Some(&TopologyFailure::SteppedOffFace)
        );

        let err = is_convex_radial_sector(&k, &mut b0, concave_eu, 1, true, 2.0).unwrap_err();
        assert_eq!(err.upstream_status(), Some(1001));
        assert_eq!(
            err.topology_failure(),
            Some(&TopologyFailure::SteppedOffFace)
        );
    }

    #[test]
    fn wr84_degenerate_binormal_without_step_off_propagates() {
        use crate::nurbs::crv_basic::Curve as NlCurve;
        use crate::nurbs::math::{CPoint, NOW};

        let (b0, e, _, concave_eu) = box_convex_and_concave_edgeuses();
        let k = Kernel::default();

        let ivl = b0.edge(e).unwrap().interval;
        let mid_t = ivl.evaluate(0.5);
        let mid_pt = b0
            .edge(e)
            .unwrap()
            .curve
            .as_ref()
            .unwrap()
            .evaluate_point(&k, mid_t)
            .unwrap();

        // Replace the edge's 3D curve with a constant B-spline at `mid_pt` whose tangent
        // vanishes everywhere (`EvaluateBinormal` fails with `SM_ERR` 1001 even when
        // `opt_step_off == false`).
        let pw = vec![
            CPoint::new(mid_pt.x, mid_pt.y, mid_pt.z, NOW),
            CPoint::new(mid_pt.x, mid_pt.y, mid_pt.z, NOW),
        ];
        let nl = NlCurve::new(pw, 1, vec![ivl.min(), ivl.min(), ivl.max(), ivl.max()]).unwrap();
        let mut b_const = b0.clone_standing_for_self().unwrap();
        b_const.edge_mut(e).unwrap().curve = Some(Curve::from(
            crate::nurbs::b_spline_curve::BSplineCurve::from_nurb(nl, 3, false),
        ));
        let err = is_convex_radial_sector(&k, &mut b_const, concave_eu, 1, false, 0.0).unwrap_err();
        assert_eq!(err.upstream_status(), Some(1001));

        // Uninitialised 3D B-spline curve (`nurb == None` -> `SM_ERR` 1001).
        let mut b_uninit = b0;
        b_uninit.edge_mut(e).unwrap().curve = Some(Curve::from(
            crate::nurbs::b_spline_curve::BSplineCurve::new(3),
        ));
        let uninit_err =
            is_convex_radial_sector(&k, &mut b_uninit, concave_eu, 1, false, 0.0).unwrap_err();
        // the B-spline curve without its NURB, status 1001 kept
        assert!(
            uninit_err.upstream_status() == Some(1001)
                && uninit_err.nurbs_failure()
                    == Some(&crate::error::nurbs::NurbsFailure::BSpline(
                        crate::error::nurbs::BSplineFailure::NoNurbsForm
                    )),
            "{uninit_err:?}"
        );

        // Null-dereference (`edge: None`) and dangling-id errors propagate.
        let (mut lone_b, _) = lone_edgeuse();
        let edgeless = lone_b.add_edgeuse_record(Edgeuse::default()).unwrap();
        assert!(matches!(
            is_convex_radial_sector(&k, &mut lone_b, edgeless, 1, false, 0.0),
            Err(SolidError::InvalidInput { .. })
        ));
        let dangling = EdgeuseId::from_index(999);
        assert!(matches!(
            is_convex_radial_sector(&k, &mut lone_b, dangling, 1, false, 0.0),
            Err(SolidError::NotFound { .. })
        ));
    }

    /// An edge use outside a loop bounds no face, so it has no radial sector: a wire's
    /// (owned by its shell) and one with no owner are refused with `EvaluateBinormal`'s
    /// status 1007, where upstream's `SER` reads that status as `TRUE` (#18928).
    #[test]
    fn wr84_an_edge_use_outside_a_loop_has_no_sector() {
        let k = Kernel::default();
        let (mut wire_b, wire_eu) = wire_edgeuse();
        assert!(crate::topology::edgeuse::p1::is_shell_edgeuse(&wire_b, wire_eu).unwrap());
        let (mut lone_b, lone_eu) = lone_edgeuse();
        let outside = TopologyFailure::EdgeUseNotInLoop;
        for (b, eu, step_offs) in [
            (&mut wire_b, wire_eu, &[false, true][..]),
            (&mut lone_b, lone_eu, &[false][..]),
        ] {
            for &step_off in step_offs {
                for (samples, tol_deg) in [(1, 0.0), (5, 2.0), (10, 0.0)] {
                    let err =
                        is_convex_radial_sector(&k, b, eu, samples, step_off, tol_deg).unwrap_err();
                    assert_eq!(err.upstream_status(), Some(1007), "{eu:?}: {err}");
                    assert_eq!(err.topology_failure(), Some(&outside), "{eu:?}: {err}");
                }
            }
        }
    }

    /// At a 0-degree knife-edge sample where the first-order binormal and face normal
    /// succeed but the extra second-order solve fails (a B-spline face with a repeated
    /// control row along the knife edge so `Su` vanishes there), `is_convex_radial_sector`
    /// falls back to the first-order answer (`false`) rather than failing the operation,
    /// while `cusp_sector_is_convex_from_eval` keeps the failure distinct from `Undecided`.
    #[test]
    fn cusp_second_order_eval_failure_falls_back_to_first_order() {
        use crate::geom::extent2d::Extent2d;
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::nurbs::math::{CPoint, NOW};
        use crate::nurbs::srf_basic::Surface as NurbSurface;

        let mut k = Kernel::default();
        let mut b = crate::primitive::api_primitives::create_box(&mut k, Vec3::ZERO, 1.0, 2.0, 3.0)
            .unwrap();

        // Pick the vertical edge along z at (0, 0, z), z in [0, 3].
        let e = b
            .edges()
            .ids()
            .find(|&id| {
                let edge = b.edge(id).unwrap();
                let curve = edge.curve.as_ref().unwrap();
                let p = curve.evaluate_point(&k, edge.interval.min()).unwrap();
                let q = curve.evaluate_point(&k, edge.interval.max()).unwrap();
                p.x.abs() < 1e-6
                    && p.y.abs() < 1e-6
                    && q.x.abs() < 1e-6
                    && q.y.abs() < 1e-6
                    && (p.z - q.z).abs() > 2.0
            })
            .expect("vertical edge at (0, 0, z)");

        let eu = *b.edge(e).unwrap().edgeuses.first().unwrap();
        let radial_eu = radial(&b, eu).unwrap().unwrap();
        let f0 = face(&b, eu).unwrap().unwrap();
        let f1 = face(&b, radial_eu).unwrap().unwrap();
        let fu0 = faceuse(&b, eu).unwrap().unwrap();
        let fu1 = faceuse(&b, radial_eu).unwrap().unwrap();
        assert_ne!(f0, f1);

        // Face 0: degree-(2, 1) B-spline in the plane x = 0, y in [0, 2], z in [0, 3]
        // whose first two u-rows are identical (`Su(0, v) = 0`, limit normal (+1, 0, 0)).
        let u_knots = vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
        let v_knots = vec![0.0, 0.0, 3.0, 3.0];
        let net0 = vec![
            vec![
                CPoint::new(0.0, 0.0, 0.0, NOW),
                CPoint::new(0.0, 0.0, 3.0, NOW),
            ],
            vec![
                CPoint::new(0.0, 0.0, 0.0, NOW),
                CPoint::new(0.0, 0.0, 3.0, NOW),
            ],
            vec![
                CPoint::new(0.0, 2.0, 0.0, NOW),
                CPoint::new(0.0, 2.0, 3.0, NOW),
            ],
        ];
        let surf0 = Surface::from(BSplineSurface::from_nurb(
            NurbSurface::new(net0, 2, 1, u_knots.clone(), v_knots.clone()).unwrap(),
            false,
        ));

        // Face 1: smooth degree-(2, 1) B-spline tangent to x = 0 along (0, 0, z) curving
        // toward -x as y increases (`S(u, v) = (-u^2, 2u, v)`, normal at u=0 is (+1, 0, 0)).
        let net1 = vec![
            vec![
                CPoint::new(0.0, 0.0, 0.0, NOW),
                CPoint::new(0.0, 0.0, 3.0, NOW),
            ],
            vec![
                CPoint::new(0.0, 1.0, 0.0, NOW),
                CPoint::new(0.0, 1.0, 3.0, NOW),
            ],
            vec![
                CPoint::new(-1.0, 2.0, 0.0, NOW),
                CPoint::new(-1.0, 2.0, 3.0, NOW),
            ],
        ];
        let surf1 = Surface::from(BSplineSurface::from_nurb(
            NurbSurface::new(net1, 2, 1, u_knots, v_knots).unwrap(),
            false,
        ));

        let domain = Extent2d::from_bounds(0.0, 0.0, 1.0, 3.0);
        b.face_mut(f0).unwrap().surface = Some(surf0);
        b.face_mut(f0).unwrap().uv_domain = domain;
        b.face_mut(f1).unwrap().surface = Some(surf1);
        b.face_mut(f1).unwrap().uv_domain = domain;

        // Clear the box's old plane UV trim curves so evaluation drops onto the new surfaces.
        for u in [
            eu,
            mate(&b, eu).unwrap().unwrap(),
            radial_eu,
            mate(&b, radial_eu).unwrap().unwrap(),
        ] {
            b.edgeuse_mut(u).unwrap().uv_trim_curve = None;
        }

        // Opposite faceuse orientations with opposite edgeuse tangents align both binormals
        // into the faces (0-degree knife-edge cusp) with opposing face normals.
        b.faceuse_mut(fu0).unwrap().orientation = OrientType::Same;
        b.faceuse_mut(fu1).unwrap().orientation = OrientType::Opposite;
        let mid_t = b.edge(e).unwrap().interval.evaluate(0.5);
        let opts = StepOffOptions::default();
        let r_probe = evaluate_binormal_step_off(&k, &mut b, eu, mid_t, 0.0, &opts).unwrap();
        if r_probe.binormal.y < 0.0 {
            b.faceuse_mut(fu0).unwrap().orientation = OrientType::Opposite;
            b.faceuse_mut(fu1).unwrap().orientation = OrientType::Same;
        }

        let r0 = evaluate_binormal_step_off(&k, &mut b, eu, mid_t, 0.0, &opts).unwrap();
        let r1 = evaluate_binormal_step_off(&k, &mut b, radial_eu, mid_t, 0.0, &opts).unwrap();
        let u_bin0 = r0.binormal.unitize_or_z();
        let u_bin1 = r1.binormal.unitize_or_z();
        let u_norm0 = r0.face_normal.unitize_or_z();
        let u_norm1 = r1.face_normal.unitize_or_z();
        assert!(
            u_bin0.dot(u_bin1) > 0.99 && u_norm1.dot(u_bin0).abs() < EFF_ZERO_SQRT,
            "expected a 0-degree knife-edge cusp: bin0={u_bin0:?} bin1={u_bin1:?} norm0={u_norm0:?} norm1={u_norm1:?}"
        );

        let _cusps = CuspScope::new(&k);
        let cusp =
            cusp_sector_is_convex_from_eval(&k, &mut b, eu, radial_eu, mid_t, &r0, &r1).unwrap();
        assert!(
            matches!(cusp, CuspSector::EvalFailed(_)),
            "expected second-order eval failure at repeated control row, got {cusp:?}"
        );
        assert!(!is_convex_radial_sector(&k, &mut b, eu, 1, false, 0.0).unwrap());
    }
}
