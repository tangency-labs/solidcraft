//! `SmEdgeuse`, part 3: UV trim curve creation (`CreateUVTrimCurve`,
//! `GetOrCreateUVTrimCurve`), the binormal of an edge use (`EvaluateBinormal`) and the
//! normalised evaluation (`NormalizedEvaluate`).
//!
//! Upstream: `source/SMLib/src/SmEdgeuse.cpp`, `source/SMLib/inc/SmEdgeuse.h`.
//!
//! | Rust                                              | Upstream                                  |
//! |---------------------------------------------------|-------------------------------------------|
//! | [`create_uv_trim_curve`], [`CreatedUvTrimCurve`]  | `SmEdgeuse::CreateUVTrimCurve`            |
//! | [`get_or_create_uv_trim_curve`], [`UvTrimCurveFetch`] | `SmEdgeuse::GetOrCreateUVTrimCurve` (both overloads) |
//! | [`evaluate_binormal`], [`BinormalOptions`]        | `SmEdgeuse::EvaluateBinormal`             |
//! | [`normalized_evaluate`], [`NormalizedEval`]       | `SmEdgeuse::NormalizedEvaluate`           |
//! | [`calc_sector_angle`]                             | `SmEdgeuse::CalcSectorAngle` (no unit owns it; ported for the fork's `IsKnifeEdge`) |
//!
//! Deviations:
//! - **Proved trim raise (#18166).** A lazily built UV trim raises its edge by the trim's
//!   proved distance ([`trim_raise_distance`]), not upstream's sampled one, unless the kernel
//!   is running a file import ([`Kernel::with_sampled_trim_raise`]), when it is upstream's.
//! - **Object model.** As [`super::p1`]: an edge use is a record in the [`Brep`]'s
//!   arenas and the methods are free functions taking the B-rep and its id. Upstream
//!   casts the `const` away to attach UV trim curves and to edit the edge, so these
//!   functions take `&mut Brep` (and the kernel, which the surface evaluators need).
//!   `GetOrCreateUVTrimCurve` returns what it did; the curve is
//!   [`super::p1::uv_trim_curve`] afterwards.
//! - **Null pointers.** Where upstream dereferences a null pointer (an edge use
//!   without face use, face, surface, edge, edge curve, primary edge use or start
//!   vertex) the port returns [`SolidError::InvalidInput`]; `NER` is
//!   [`SolidError::null_pointer`], `SER` the callee's error.
//! - **Surface owner.** `CreateUVTrimCurve` clears the surface's owner
//!   (`SmTemporaryChangeValue`) for the rest of the call, so the solvers do not trim
//!   to the face; the port works on a copy of the face's surface whose owner is
//!   cleared, and clears the owner of the B-rep's face surface too, recording the
//!   scope on the B-rep ([`Brep::begin_surface_owner_cleared`]) so that a nested
//!   `smsurf_GetSurfaceCache` of that surface (`EvaluateBinormal`'s, the seam test's)
//!   finds no face and does not run `SmFace::CreateUVTrimCurves`, as upstream.
//!   `EvaluateBinormal` clears it only around `GlobalPointSolve` and
//!   `IsOnSeam` (a copy there); every other surface call uses the face's surface as it
//!   is. The surface cache flags `EvaluateBinormal` switches (`m_bPointTestEnabled`,
//!   `m_bProcessBoundaryCurves`) have nothing to act on because the Rust surface
//!   solvers build no surface cache. `EvaluateBinormal` first gets the surface cache of
//!   the face's surface (`smsurf_GetSurfaceCache`), whose construction creates the UV
//!   trim curves of the face's edge uses (`SmFace::CreateUVTrimCurves`): the port
//!   builds the face's trimmed surface cache over the B-rep
//!   ([`crate::query::face::p2::face_surface_cache`], the `&mut Brep` the function
//!   already takes) for that side effect and drops it. Upstream keeps the cache on the
//!   surface; the port has no object caches, so it is rebuilt on every call that
//!   reaches this point. The same
//!   side effect makes `CreateUVTrimCurve` clean up a UV trim curve the cache attached;
//!   the clean-up is kept.
//! - **Out-params.** `CreateUVTrimCurve` returns a [`CreatedUvTrimCurve`]; its optional
//!   `pdMaxDeviation` is `want_deviation`. `GetOrCreateUVTrimCurve` returns its status
//!   as [`UvTrimCurveFetch::status`] (upstream's status can be a failure while the
//!   curve pointer is valid, or null) and fails with `Err` only for [`SolidError::Unported`],
//!   [`SolidError::InvalidInput`] and [`SolidError::NotFound`]. `EvaluateBinormal`
//!   always computes the optional outputs, except the parameter direction
//!   ([`BinormalOptions::want_uv_vector`]), which is a separate surface evaluation.
//! - **Drop-curve records.** The surface and curve handles in the record are the
//!   face's and edge's ids (never dereferenced). `SM_SET_CREATE_UVTRIMCURVE_FAIL` is
//!   the record `Set` with the macro's arguments.
//! - **Statuses ignored upstream** (the surface and curve edits of
//!   `CreateUVTrimCurve`, `Trim` and `EditParameterization` aside, which are `SER`):
//!   `GetEnds`, `CalculateBoundingBox`, `ConvertTo2D`, `Transform`, `SetCanonical`,
//!   `Trim`, `EvaluatePoint` of the surface, `DropPoint` and the end evaluations of the
//!   two-singularity recovery, the `NormalizedEvaluate` of the seam test, the
//!   `GetOrCreateUVTrimCurve` and `Evaluate1stDerivatives`/`ComputeParamDirection` of
//!   `EvaluateBinormal`/`NormalizedEvaluate` are ignored; [`SolidError::Unported`]
//!   still propagates.
//! - **Upstream defects.** The two-singular-end-points recovery builds the joined UV
//!   curve into the temporary second-half array, which is destroyed unused, so it never
//!   produces a curve (WR-158); the port builds and discards
//!   it as upstream does. `NormalizedEvaluate` returns `SM_SUCCESS` for a point it
//!   dropped to the surface even where upstream's trim curve was missing.
//! - **Drop curves.** `SmSurface::DropCurve` is wired (`intersect.surface_drop_lib_p3`;
//!   a plane runs its own override): the UV curves keep their kind (`Vec<Curve>`),
//!   and only the two-singular-end-points stitch takes their `SmBSplineCurve` parts.
//! - **Unported callees.** The paths of
//!   `SmSurface::DropPoint` / `LocalPointSolve` that reach `LocalPointSolve_1`
//!   (`surface.surface_point_solve_p3`) return [`SolidError::Unported`];
//!   `GlobalPointSolve` of a non-plane surface is `surface.surface_point_solve_p3`
//!   inside.
//! - **Recursion.** None: `EvaluateBinormal` calls `CreateUVTrimCurve` and
//!   `CreateUVTrimCurve` calls `EvaluateBinormal` only with `bUse3DOnly = TRUE`, so
//!   the depth is bounded by one level (as upstream comments).
//! - **Trim fit tolerance** (not upstream): `CreateUVTrimCurve` fits at the edge
//!   tolerance, except where that tolerance only covers the edge's edge/face gap (at
//!   most the gap gain times it): there it fits at the healer's tolerance for that gap
//!   without the edge/edge term, capped by the edge tolerance (`fit_tolerance`).
//!   A tolerance raised to cover a gap so never loosens a trim fitted later. The
//!   other edge uses' trims (`trim_other_uv_curves`, upstream `GetZoneTol3d` of the
//!   curve, the edge tolerance) snap to knots within the same value. The
//!   fillet's solver takes its approximation tolerance from the same value
//!   (`blend::fillet_executive` `SetFilletParameters`). The edge is told apart by its
//!   tolerance's value, not by what set it: a tolerance another operation set inside
//!   `(max(def, face tolerance), zone_tol3d(gain * g)]` takes the same tighter fit,
//!   which is never above the edge tolerance. Where the healer's edge/edge term
//!   dominated, the fit is below the tolerance the edge had before the raise. Cost: each
//!   call walks the edge's faces and, above that baseline with no gap cached on the edge
//!   use, reads or populates the kernel's content-keyed [`FitGapMemo`] (#20158) instead of
//!   recalculating `calc_max_edge_face_gap` on every call.
//! - **Periodic projection.** The point-drop interpolation lifts consecutive UV samples
//!   across closed-surface seams before fitting. Interpolating their wrapped coordinates
//!   instead invents a whole-period excursion between nearby points on the surface. This
//!   continuous lift is an intermediate chart: import assembly completes the face's seams
//!   with `face::p1::complete_imported_face_seams` before publishing its stored trims.
//! - **Passed-on statuses (WR-663).** The statuses the fork passes on
//!   (tangency-labs/smlib 666242b: `CreateUVTrimCurve`'s box, seam transforms, 2D
//!   conversions, trims, end evaluations and drops, `NormalizedEvaluate`;
//!   `EvaluateBinormal`'s `GetOrCreateUVTrimCurve`, derivatives, normal and
//!   `ComputeParamDirection`; `NormalizedEvaluate`'s derivatives) are returned instead of
//!   ignored, as upstream does. `GetEnds` stays ignored, as in the fork.
//! - **Stitch covers (#18166, not upstream).** `cover_joined_faces` raises a stitched
//!   edge's tolerance to the proved distance of its curve from the faces a join gave it
//!   with no trim there, at the end of the stitch operation; `covered_trimless_faces` and
//!   `keep_trimless_faces_covered` (crate-private) keep that cover across `StitchAndOrient`'s
//!   orientation; `settle_face_bounds` (private) re-bounds the faces at the raised
//!   tolerance for at most `SETTLE_ROUNDS` rounds.

use crate::curve::crv_on_surf::CrvOnSurf;
use crate::curve::curve::{Curve, CurveKind};
use crate::error::topology::TopologyFailure;
use crate::error::{ignored, Failure, Result, SolidError, SM_ERR_NULL_POINTER};
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::content::{Content, ContentId, Digest};
use crate::geom::extent1d::Extent1d;
use crate::geom::geom_utility::p1::vec_lin_comb_two_vectors;
use crate::geom::global_solver::{SolutionRequested, SolverOperation};
use crate::geom::object::ObjectRef;
use crate::geom::solution_array::ObjectKind;
use crate::geom::tol::{
    approx_tol_3d, are_same, brep_calc_edge_zone_tol_3d, context_xsect_tol_3d, gap_gain,
    xsect_tol_3d_from_zones, zone_tol3d, SmallTopoType,
};
use crate::geom::vector2d::Vec2;
use crate::kernel::Kernel;
use crate::math::{Point2, Point3, Vec3, BIG_DOUBLE, EFF_ZERO, EFF_ZERO_SQ, EFF_ZERO_SQRT, PI};
use crate::nurbs::b_spline_curve::p1::{BSplineCurveForm, CanonicalData, KnotType};
use crate::nurbs::b_spline_curve::p2::BoundingBoxRequest;
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::b_spline_curve_n_lib::TrimMode;
use crate::nurbs::b_spline_surface::p1::SurfParamType;
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::nurbs::crv_fit::p1::ParamMethod;
use crate::query::brep::LazyBrep;
use crate::surface::surface::p2::{
    CreateUvTrimCurvePathType, DropCurveFail, DropCurveFailArgs, DropOutcome,
};
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::Surface;
use crate::topology::edgeuse::p1::{
    are_seam_curves, brep_handle, calc_dist_and_dev, delete_uv_trim_curve, drop_curve_fail, edge,
    faceuse, faceuse_face, mate, max_edge_face_gap, orientation, primary_edgeuse,
    set_uv_trim_curve, tolerance, uv_trim_curve, uv_trim_curve_pointer, UvTrimCurveArg,
};
use crate::topology::edgeuse::p2::BinormalEval;
use crate::topology::{Brep, EdgeId, EdgeuseId, FaceId, ObjectHandle};

const OP: &str = "topology::edgeuse::p3";

// `UNSURE` of `SmBoolean`.
use crate::error::SM_UNSURE as UNSURE;

fn null(reason: &'static str) -> SolidError {
    SolidError::invalid_input(OP, reason)
}

/// The status of `SmVector3d::AngleBetween` of a zero-length vector, which upstream
/// checks with `SER`: `SM_ERR_INVALID_INPUT` (1007), a failing status, not a null
/// dereference.
fn vec_status<T>(r: Result<T>) -> Result<T> {
    r.map_err(|e| match e {
        // the vector operation's own refusal of a zero-length vector is kept as the cause
        e @ SolidError::InvalidInput { .. } => Failure::new(OP, TopologyFailure::ZeroLengthVector)
            .caused_by(e)
            .into_error(),
        // not chained: a port invariant kept as the cause would make this status, which
        // upstream answers with, a port failure (`SolidError::is_port_failure`)
        SolidError::PortInvariant { .. } => {
            SolidError::topology(OP, TopologyFailure::ZeroLengthVector)
        }
        e => e,
    })
}

// ---- unported callees -------------------------------------------------------------------

/// Not upstream (tangency-labs/solidcore#3399): the share of its fit tolerance a trim that
/// would raise its edge's tolerance is fitted again at ([`refit_raising_trim`]).
const REFIT_SHARE: f64 = 1e-3;

/// Not upstream (tangency-labs/solidcore#3399): the share of the first trim's raise a refit
/// trim's raise must lie within to replace it ([`refit_raising_trim`]): a trim whose fit error
/// adds less than 1% to the raise keeps its first fit.
const REFIT_GAIN: f64 = 0.99;

/// Not upstream: the edge tolerance above which a trim that would raise its edge is fitted
/// again in a boolean, outside a cover test ([`refit_raising_trim`]), ten times the zone
/// tolerance ([`crate::geom::tol::ZONE_TOL_3D`]): an imported part's loose edges, not the
/// kernel's own.
const LOOSE_EDGE: f64 = 1e-4;

/// What `SmSurface::DropCurve` produced.
#[derive(Debug)]
struct DropCurveOut {
    /// `rdMaxDropToSurf`.
    max_dist_to_surf: f64,
    /// `rdMaxApproxDev`.
    max_approx_dev: f64,
    /// `rUVCurves`: upstream's `SmBSplineCurve*` array, whose elements may be derived
    /// curves (a plane drops a line to an `SmLine`), so they keep their kind.
    uv_curves: Vec<Curve>,
}

/// `SmSurface::DropCurve(ctx, domain, curve, interval, tol, rdMaxDropToSurf,
/// rdMaxApproxDev, rUVCurves, bKeepAllDropCurves, pDropCurveFail)` (virtual, with the
/// default `bCreatingUVTrimCurve = TRUE`): the UV curves the curve over `interval`
/// drops to ([`Surface::drop_curve`]: a plane has its own override, which does not use
/// `pOptDropCurveFail` and passes `NULL` on to the general method; every other kind runs
/// the general one, `intersect.surface_drop_lib_p3`).
fn surface_drop_curve(
    k: &Kernel,
    surface: &Surface,
    domain: &crate::geom::extent2d::Extent2d,
    curve: &Curve,
    interval: &Extent1d,
    approx_tol_3d: f64,
    keep_all_drop_curves: bool,
    record: Option<crate::intersect::surface_drop_lib::p1::DropFailRecord<'_, ObjectHandle>>,
) -> Result<DropCurveOut> {
    let d = surface.drop_curve::<ObjectHandle>(
        k,
        domain,
        curve,
        interval,
        approx_tol_3d,
        keep_all_drop_curves,
        record,
        true,
    )?;
    Ok(DropCurveOut {
        max_dist_to_surf: d.max_drop_to_surf,
        max_approx_dev: d.max_approx_dev,
        uv_curves: d.uv_curves,
    })
}

/// The `SmBSplineCurve` an element of a drop's curve array is (a B-spline, or the
/// B-spline part of a line).
fn b_spline_of(curve: Curve) -> Result<BSplineCurve> {
    match curve.into_kind() {
        CurveKind::BSpline(b) => Ok(b),
        CurveKind::Line(l) => Ok(l.base_with_nurb()?.into_owned()),
        _ => Err(SolidError::invalid_input(
            OP,
            "drop curve is not a B-spline curve",
        )),
    }
}

/// A trim's control point: its parameters and its weight (1 for a non-rational trim).
type TrimPoint = ([f64; 2], f64);

/// Not upstream (Forms QA's join: a Form's corner patch collapsed to a point at `u = 0`, its
/// rim edge along `v = 1`): a drop of an edge that ends on a singular side of its surface
/// gives that end a parameter along the side that is free, since every point of the side is
/// the pole. The drop took it from the pole's projection (`v = 0.5528`), the control point
/// after it lay on the pole as well, a hair away (2.5e-66), and the curve then turned to the
/// edge's own `v = 1`: a trim whose first two control points coincide, with a cusp, which the
/// check refuses (`SmBSplineCurve` tests 3 and 13) though its image on the face is the edge.
///
/// Each end of `uv` that lies on a singular side is given one new course into the pole, chosen
/// from the trim's shape there, before anything is measured:
///
/// 1. **The meridian's.** The trim's own point at the end of its end span and every control point
///    after it lie on one iso-line that runs into the pole, and the end span strays from it: the
///    edge is that meridian, and the end span takes its parameter ([`meridian_strayed_from`]). The
///    first control point off the side is no guide here. A vertex whose stored point is a rounding
///    off the pole has an arbitrary parameter there, and so has the fit's tangent from it: far
///    from the origin that took a corner ball's trim from `u = -0.5` at the pole through a control
///    point at `u = 41.9`, out of a surface that ends at `u = 3.05`, where the edge is the meridian
///    `u = 0`, and another's from `u = 0` through a control point at `u = 0.02`, inside the surface
///    but 2e-5 off a 0.028 arc (solidcraft#32235).
/// 2. **A straight one**, of an end with no such meridian: the control points on the side are put
///    on the straight line from the side, at the free parameter of the first control point off it,
///    to that control point, evenly. So the trim runs straight into the pole, along the direction
///    it leaves it in, as `eval::pcurve` takes a pole's parameter from the nearest point where it
///    is defined.
///
/// The control points off the side, and off the end span, are left as they are. The first course
/// is taken at a side collapsed within the surface's tolerance as at an exactly singular one: the
/// pole's stored points are a rounding apart there, 3e-11 at 2e5. The second is taken at such a
/// side only where the trim's first two control points coincide on it, since the check refuses
/// that trim whatever its image is (solidcraft#32235, one that ran down `u = 1` to 5e-4 off the pole
/// and jumped to `u = 0`).
///
/// The new trim is kept only where its image on the face is proved within `accept` of the edge
/// curve `curve` over `edge` ([`trim_distance_bound`]). Where that is not proved, whether the trim
/// is off the edge or the proof ran out of its budget, and for a trim that ends on no such side,
/// `uv` is returned unchanged.
///
/// [`trim_distance_bound`]: crate::query::curve_surface_gap::polynomial_pieces::trim_distance_bound
///
/// # Errors
///
/// Those of reading the surface's singular sides and domain, the curves' control points and
/// the distance bound (a cancelled kernel among them).
fn straighten_pole_ends(
    k: &Kernel,
    surface: &Surface,
    curve: &Curve,
    edge: &Extent1d,
    uv: Curve,
    accept: f64,
) -> Result<Curve> {
    use crate::nurbs::math::NOW;
    use crate::surface::surface::p5::{SS_UMAX, SS_UMIN, SS_UNKNOWN, SS_VMAX, SS_VMIN};
    let found = surface.get_singularities(k, false, false)?;
    let exact = u64::from(found.singular);
    let sides = exact | u64::from(found.approx_singular);
    if sides == 0 || sides & SS_UNKNOWN != 0 {
        return Ok(uv);
    }
    let Some(trim) = uv.b_spline_base() else {
        return Ok(uv);
    };
    let edge_nurb = match curve.kind() {
        CurveKind::Line(l) => l.base_with_nurb()?.into_owned(),
        _ => match curve.b_spline_base() {
            Some(c) => c.clone(),
            None => return Ok(uv),
        },
    };
    let domain = surface.natural_uv_domain_with_nurb(k)?;
    let (u, v) = (domain.u_interval(), domain.v_interval());
    // a parameter on a side within a billionth of the domain's size, as the pole's points lie
    let eps = [
        1e-9 * (1.0 + u.length().abs()),
        1e-9 * (1.0 + v.length().abs()),
    ];
    // each side of a set: the parameter it fixes (0 = u, 1 = v) and its value
    let of = |set: u64| -> Vec<(usize, f64)> {
        [
            (SS_UMIN, 0, u.min()),
            (SS_UMAX, 0, u.max()),
            (SS_VMIN, 1, v.min()),
            (SS_VMAX, 1, v.max()),
        ]
        .into_iter()
        .filter(|&(bit, _, _)| set & bit != 0)
        .map(|(_, axis, at)| (axis, at))
        .collect()
    };
    let (singular, collapsed) = (of(exact), of(sides));
    let cpts = trim.control_points()?;
    // each control point's parameters and weight (1 for a non-rational trim)
    let mut points: Vec<TrimPoint> = Vec::new();
    for c in cpts {
        let (w, scale) = if c.w == NOW { (1.0, 1.0) } else { (c.w, c.w) };
        points.push(([c.x / scale, c.y / scale], w));
    }
    let n = points.len();
    if n < 2 {
        return Ok(uv);
    }
    // a distance the proof below does not resolve
    let floor = accept / 100.0;
    let degree = trim.degree()?;
    let ranges = [[u.min(), u.max()], [v.min(), v.max()]];
    let mut moved = points.clone();
    let mut changed = false;
    for from_start in [true, false] {
        let index = |i: usize| if from_start { i } else { n - 1 - i };
        let Some(&(first, _)) = points.get(index(0)) else {
            return Ok(uv);
        };
        let stacked = points.get(index(1)).is_some_and(|(second, _)| {
            let apart = first.iter().zip(second).map(|(a, b)| (a - b).abs());
            apart.zip(eps).all(|(d, e)| d <= e)
        });
        if !stacked {
            let meridian = meridian_strayed_from(
                k, surface, trim, &points, &collapsed, ranges, eps, floor, from_start,
            )?;
            if let Some((free, at)) = meridian {
                for i in 0..degree {
                    if let Some(x) = moved.get_mut(index(i)).and_then(|p| p.0.get_mut(free)) {
                        *x = at;
                    }
                }
                changed = true;
                continue;
            }
        }
        let ends_on = if stacked { &collapsed } else { &singular };
        let Some(&(axis, at)) = ends_on.iter().find(|&&(axis, at)| {
            first
                .get(axis)
                .zip(eps.get(axis))
                .is_some_and(|(x, e)| (x - at).abs() <= *e)
        }) else {
            continue;
        };
        let on_side = |p: [f64; 2]| {
            p.get(axis)
                .zip(eps.get(axis))
                .is_some_and(|(x, e)| (x - at).abs() <= *e)
        };
        // the first control point off the side; none (the whole trim on the side) is left
        let Some(off) = (1..n).find(|&i| points.get(index(i)).is_some_and(|p| !on_side(p.0)))
        else {
            continue;
        };
        let Some(&(target, _)) = points.get(index(off)) else {
            continue;
        };
        let free = 1 - axis;
        let tol_free = if free == 0 { eps[0] } else { eps[1] };
        let (Some(&t_free), Some(&f_free)) = (target.get(free), first.get(free)) else {
            continue;
        };
        let mut start = first;
        if let Some(s) = start.get_mut(free) {
            *s = t_free;
        }
        // nothing to straighten: already on the line into the pole, the points apart
        let straight = (f_free - t_free).abs() <= tol_free
            && (1..off).all(|i| {
                points.get(index(i)).is_some_and(|p| {
                    p.0.get(free)
                        .is_some_and(|x| (x - t_free).abs() <= tol_free)
                })
            })
            && off == 1;
        if straight {
            continue;
        }
        for i in 0..off {
            #[allow(clippy::cast_precision_loss)] // a control point count
            let s = i as f64 / off as f64;
            if let Some(m) = moved.get_mut(index(i)) {
                m.0 = [
                    start[0] + s * (target[0] - start[0]),
                    start[1] + s * (target[1] - start[1]),
                ];
            }
        }
        changed = true;
    }
    if !changed {
        return Ok(uv);
    }
    let rational = cpts.iter().any(|c| c.w != NOW);
    let own = uv.natural_interval();
    let straightened = with_control_points(trim, &moved, rational)?;
    let gap = crate::query::curve_surface_gap::polynomial_pieces::trim_distance_bound(
        k,
        &edge_nurb,
        [edge.min(), edge.max()],
        &straightened,
        [own.min(), own.max()],
        surface,
        floor,
        accept,
    )?;
    if gap.is_some_and(|g| g <= accept) {
        Ok(Curve::from(straightened))
    } else {
        Ok(uv)
    }
}

/// The meridian the trim `trim` (its control points `points`) runs into a pole along, at its
/// start or its end (`from_start`), where its end span strays from it: the free parameter's index
/// (0 = u, 1 = v) and its value, the one the trim has at the end of that span, the first point of
/// it that is both on the curve and off the pole.
///
/// `singular` holds the collapsed sides, each the parameter it fixes and its value. The edge is
/// taken for a meridian where that point and every control point after it (less the other end's
/// span, if that ends on a collapsed side too), two at least, are on the surface within `within` of the
/// iso-line at that value. The end span strays where one of its control points is out of the
/// surface's domain (`ranges`), or lies more than `within` from the iso-line at the span's own
/// end, where the iso-lines are farthest apart over the span. `None` where the end is on no
/// collapsed side, where the span's other points are on the side as well, where the curve has no
/// point of its own there (the knot is not full) or one outside the domain, and where the edge is
/// no meridian or the span does not stray.
///
/// # Errors
///
/// Those of reading the trim's degree and knots and of evaluating the surface.
#[allow(clippy::too_many_arguments)]
fn meridian_strayed_from(
    k: &Kernel,
    surface: &Surface,
    trim: &BSplineCurve,
    points: &[TrimPoint],
    singular: &[(usize, f64)],
    ranges: [[f64; 2]; 2],
    eps: [f64; 2],
    within: f64,
    from_start: bool,
) -> Result<Option<(usize, f64)>> {
    let degree = trim.degree()?;
    let (_, multiplicities) = trim.knots(None)?;
    let (n, knots) = (points.len(), multiplicities.len());
    if n <= degree || knots < 3 {
        return Ok(None);
    }
    let index = |i: usize| if from_start { i } else { n - 1 - i };
    let full = multiplicities
        .get(if from_start { 1 } else { knots - 2 })
        .is_some_and(|&m| m >= degree);
    let (Some(&(first, _)), Some(&(own, _)), Some(&(last, _))) = (
        points.get(index(0)),
        points.get(index(degree)),
        points.get(index(n - 1)),
    ) else {
        return Ok(None);
    };
    let on = |p: [f64; 2], &(axis, at): &(usize, f64)| {
        p.get(axis)
            .zip(eps.get(axis))
            .is_some_and(|(x, e)| (x - at).abs() <= *e)
    };
    let Some(side) = singular.iter().find(|side| on(first, side)) else {
        return Ok(None);
    };
    let free = 1 - side.0;
    let (Some(&at), Some(&[lo, hi]), Some(&tol)) = (own.get(free), ranges.get(free), eps.get(free))
    else {
        return Ok(None);
    };
    let outside = |x: f64| x < lo - tol || x > hi + tol;
    // only the end itself is on the side: a span whose own point is there has no parameter
    let apart = (1..=degree).all(|i| points.get(index(i)).is_some_and(|p| !on(p.0, side)));
    if !full || !apart || outside(at) {
        return Ok(None);
    }
    // whether the point at `p` is within `within` of the iso-line's at the same distance from
    // the pole
    let on_meridian = |p: [f64; 2]| -> Result<bool> {
        let mut q = p;
        if let Some(x) = q.get_mut(free) {
            *x = at;
        }
        if q == p {
            return Ok(true);
        }
        let there = |p: [f64; 2]| surface.evaluate_point(k, Point2::new(p[0], p[1]));
        Ok((there(p)? - there(q)?).length() <= within)
    };
    let mut strays = false;
    for i in 0..degree {
        let (Some(&(p, _)), mut at_the_end) = (points.get(index(i)), own) else {
            return Ok(None);
        };
        let Some(&x) = p.get(free) else {
            return Ok(None);
        };
        if let Some(y) = at_the_end.get_mut(free) {
            *y = x;
        }
        strays = strays || outside(x) || !on_meridian(at_the_end)?;
    }
    if !strays {
        return Ok(None);
    }
    let other = if singular.iter().any(|side| on(last, side)) {
        degree
    } else {
        0
    };
    if n < degree + other + 2 {
        return Ok(None);
    }
    for i in degree..n - other {
        let Some(&(p, _)) = points.get(index(i)) else {
            return Ok(None);
        };
        if p.get(free).is_none_or(|&x| outside(x)) || !on_meridian(p)? {
            return Ok(None);
        }
    }
    Ok(Some((free, at)))
}

/// `trim` with its control points at `moved` (parameters and weight each, in order), for
/// [`straighten_pole_ends`]. A 2D trim comes back 2D: `set_control_point` writes z = 0, so
/// its control points are given no z ([`NOZ`](crate::nurbs::math::NOZ)) again.
///
/// # Errors
///
/// Those of setting a control point or converting the curve to 2D.
fn with_control_points(
    trim: &BSplineCurve,
    moved: &[([f64; 2], f64)],
    rational: bool,
) -> Result<BSplineCurve> {
    use crate::nurbs::b_spline_curve::p2::ControlPointForm;
    let mut out = trim.clone();
    for (i, (p, w)) in moved.iter().enumerate() {
        let point = Point3::new(p[0], p[1], 0.0);
        if rational {
            out.set_control_point(ControlPointForm::EuclideanRational, i, point, *w)?;
        } else {
            out.set_control_point(ControlPointForm::NonRational, i, point, 1.0)?;
        }
    }
    if trim.dim() == 2 {
        out.convert_to_2d()?;
    }
    Ok(out)
}

/// The distance a straightened trim ([`straighten_pole_ends`]) may stand from its edge: the
/// edge's tolerance less the surface net's own bound from the definition it is kept for (as
/// [`crate::topology::brep::p2::cover_kept_uv_trim_curves`] reads a kept trim), less rounding.
///
/// # Errors
///
/// Those of reading the edge.
fn pole_trim_accept(b: &Brep, e: EdgeId, surface: &Surface) -> Result<f64> {
    let net_bound = surface.procedural_definition().map_or(0.0, |d| d.bound());
    Ok(b.edge(e)?.tolerance / (1.0 + 8.0 * f64::EPSILON) - net_bound)
}

/// `pSurface->GetSingularities() != SM_SS_NONE` (the virtual, without pole outputs; it
/// returns the singular sides as a bit set, there is no status to test).
fn surface_has_singularities(k: &Kernel, surface: &Surface) -> Result<bool> {
    Ok(surface.get_singularities(k, false, false)?.singular != 0)
}

/// The outputs of `SmSurface::DropPoint`.
#[derive(Debug, Clone, Copy)]
struct DropPointOut {
    /// `rbFoundAnswer`.
    found: bool,
    /// `rUV`.
    uv: Point2,
}

/// `pSurface->DropPoint(point, domain, NULL, bOk, uv, gap, bIsMulti)`
/// (`SM_SO_MINIMIZE`, no guess).
fn surface_drop_point(
    k: &Kernel,
    surface: &Surface,
    point: Point3,
    domain: &crate::geom::extent2d::Extent2d,
) -> Result<DropPointOut> {
    let r = surface.drop_point::<NoObject>(
        k,
        point,
        domain,
        &crate::surface::surface::p5::DropPointOptions::default(),
    )?;
    Ok(DropPointOut {
        found: r.success,
        uv: r.result_uv,
    })
}

/// `pSurface->IsSingularity(uv, eDir)` (the virtual: default tolerance `SM_EFF_ZERO`,
/// surface and point tests).
fn surface_is_singularity(
    k: &Kernel,
    surface: &Surface,
    uv: Point2,
) -> Result<(bool, SurfParamType)> {
    let r = surface.is_singularity(k, uv, EFF_ZERO, false)?;
    Ok((r.singular, r.direction))
}

/// `pSurface->LocalPointSolve(domain, SM_SO_MINIMIZE, point, guess, bFound, sSol)`:
/// whether an answer was found, its UV point and its solution value.
fn surface_local_point_solve(
    k: &Kernel,
    surface: &Surface,
    domain: &crate::geom::extent2d::Extent2d,
    point: Point3,
    guess: Point2,
) -> Result<(bool, Point2, f64)> {
    let r = surface.local_point_solve::<NoObject>(
        k,
        domain,
        SolverOperation::Minimize,
        point,
        guess,
    )?;
    Ok((
        r.found,
        Point2::new(r.solution.start.param(0)?, r.solution.start.param(1)?),
        r.solution.start.solution_value,
    ))
}

/// The status of a callee whose failure upstream tests (`lResult != SM_SUCCESS`):
/// `None` for any failing status, soft [`SolidError::InvalidInput`] and
/// [`SolidError::NotFound`] included (`DropCurve`, `DropAndTrimCurve` and
/// `CreateByJoining` report their bad arguments as statuses);
/// [`SolidError::Unported`] propagates.
fn status<T>(r: Result<T>) -> Result<Option<T>> {
    match r {
        Ok(v) => Ok(Some(v)),
        Err(
            e @ (SolidError::Unported { .. }
            | SolidError::Cancelled { .. }
            | SolidError::OutOfFuel { .. }),
        ) => Err(e),
        Err(_) => Ok(None),
    }
}

/// `smsurf_GetSurfaceCache(pSurface)` of the surface of face `f` (`NER`), as
/// `EvaluateBinormal` calls it before clearing the surface's owner: the face's trimmed
/// surface cache, kept on the surface, whose construction (when the surface has none
/// yet) attaches a UV trim curve to every edge use of the face
/// (`SmFace::CreateUVTrimCurves`, `SmTrimSrfCache.cpp:209`), built over the B-rep
/// ([`crate::query::face::p2::face_surface_cache`]). The Rust surface solve that
/// follows builds its own cache; only the face's and the surface's state is kept.
fn face_surface_cache(k: &Kernel, b: &mut Brep, f: FaceId) -> Result<()> {
    crate::query::face::p2::note_face_surface_cache(k, b, f)
}

/// `pEdge->SetTolerance(tolerance)` (default arguments).
fn edge_set_tolerance(b: &mut Brep, e: EdgeId, tolerance: f64) -> Result<()> {
    crate::topology::edge::set_tolerance(b, e, tolerance, true, true)
}

// ---- CreateUVTrimCurve ------------------------------------------------------------------

/// The outputs of [`create_uv_trim_curve`].
#[derive(Debug, Clone)]
pub struct CreatedUvTrimCurve {
    /// `rpNewUVCurve`: the edge use's new UV trim curve (not yet attached).
    pub curve: Curve,
    /// `rdMaxDistToSurf`: `MaxDist(DropPt, 3dCurvePt)`, found by sampling; the whole
    /// error (`sqrt(dist^2 + dev^2)`) without `want_deviation`.
    pub max_dist_to_surf: f64,
    /// `*pdMaxDeviation`: `MaxDist(DropPt->SrfNormalLine, 3dCurvePt)` (`Some` with
    /// `want_deviation`).
    pub max_deviation: Option<f64>,
}

/// An `SmObject*` handle (never dereferenced) naming a face's surface or an edge's
/// curve in a drop-curve record.
fn handle(kind: ObjectKind, index: u32) -> ObjectHandle {
    ObjectHandle {
        kind,
        key: crate::geom::attribute::ObjectKey(u64::from(index) + 1),
    }
}

/// The length of the UV curve mapped through the surface (`SmCrvOnSurf::ApproximateLength`
/// over the curve's natural interval with 5 samples).
fn crv_on_surf_length(k: &Kernel, surface: &Surface, uv_curve: &Curve) -> Result<f64> {
    let cos = CrvOnSurf::new(
        k,
        uv_curve.clone_for_evaluation()?,
        surface.clone_for_evaluation()?,
        None,
        0,
    )?;
    let ivl = uv_curve.natural_interval();
    Ok(Curve::from(cos).approximate_length(k, &ivl, 5, false)?.0)
}

/// Builds the other seam's UV curves for a UV curve along a seam: a copy moved by
/// `delta` (`Transform` of an axis at `delta`) and a plain copy, both made 2D.
fn seam_curves(k: &Kernel, uv_curve: &Curve, delta: Vec3) -> Result<Vec<Curve>> {
    let mut other = uv_curve.clone();
    let mut axis = Axis2Placement::default();
    axis.set_canonical(delta, Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0))?;
    other.transform(k, &axis, None)?;
    other.convert_to_2d(k)?;

    let mut copy = uv_curve.clone();
    copy.convert_to_2d(k)?;
    Ok(vec![other, copy])
}

/// Maximum number of edge/face gap entries kept by [`FitGapMemo`]; oldest evicted first.
const FIT_GAP_MEMO_CAPACITY: usize = 8192;

/// Cached outcome of an uncached [`crate::topology::edgeuse::p1::calc_max_edge_face_gap`]
/// call inside [`fit_tolerance`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum CachedFitGap {
    /// A finite (or NaN) 3D gap returned by `calc_max_edge_face_gap`.
    Measured(f64),
    /// A soft error ignored by `ignored(calc_max_edge_face_gap(...))`.
    Ignored,
}

impl CachedFitGap {
    const fn from_option(gap: Option<f64>) -> Self {
        match gap {
            Some(g) => Self::Measured(g),
            None => Self::Ignored,
        }
    }

    const fn into_option(self) -> Option<f64> {
        match self {
            Self::Measured(g) => Some(g),
            Self::Ignored => None,
        }
    }
}

/// Not upstream (#20158): content-keyed memo of [`fit_tolerance`]'s uncached
/// [`crate::topology::edgeuse::p1::calc_max_edge_face_gap`] measurements. Keyed by a
/// 128-bit [`ContentId`] over the kernel's tolerances/context/fixes, `xsect_tol`, the edge's
/// interval and curve, the face's surface evaluation geometry, and the surface's
/// `face_zone_tol_3d`. Bounded by [`FIT_GAP_MEMO_CAPACITY`] with deterministic FIFO eviction.
/// Clearing it changes no result, only speed.
#[derive(Debug, Default)]
pub struct FitGapMemo {
    gaps: std::collections::BTreeMap<ContentId, CachedFitGap>,
    order: std::collections::VecDeque<ContentId>,
    /// The largest-gap samples (edge parameter, face parameters) of
    /// [`crate::topology::edgeuse::p1::calc_max_edge_face_gap`]'s gap functions, keyed by
    /// [`gap_sample_key`]: whichever of the fit and the model check samples an edge on a face
    /// first, the other takes its sample.
    samples: std::collections::BTreeMap<ContentId, (f64, Point2)>,
    sample_order: std::collections::VecDeque<ContentId>,
}

impl FitGapMemo {
    /// Previously computed gap for `key`, if present.
    pub(crate) fn get(&self, key: ContentId) -> Option<CachedFitGap> {
        self.gaps.get(&key).copied()
    }

    /// Records `gap` for `key`, evicting the oldest entry past [`FIT_GAP_MEMO_CAPACITY`].
    pub(crate) fn insert(&mut self, key: ContentId, gap: CachedFitGap) {
        if let Some(existing) = self.gaps.get_mut(&key) {
            *existing = gap;
            return;
        }
        while self.order.len() >= FIT_GAP_MEMO_CAPACITY {
            match self.order.pop_front() {
                Some(old) => {
                    self.gaps.remove(&old);
                }
                None => break,
            }
        }
        self.order.push_back(key);
        self.gaps.insert(key, gap);
    }

    /// Number of cached gap entries (tests).
    #[cfg(any(test, feature = "test-support"))]
    #[must_use]
    #[allow(clippy::len_without_is_empty, reason = "a count the tests read")]
    pub fn len(&self) -> usize {
        self.gaps.len()
    }

    /// The largest-gap sample remembered for `key`, if any.
    pub(crate) fn sample(&self, key: ContentId) -> Option<(f64, Point2)> {
        self.samples.get(&key).copied()
    }

    /// Remembers the largest-gap sample `at` for `key`, evicting the oldest entry past
    /// [`FIT_GAP_MEMO_CAPACITY`].
    pub(crate) fn insert_sample(&mut self, key: ContentId, at: (f64, Point2)) {
        if let Some(existing) = self.samples.get_mut(&key) {
            *existing = at;
            return;
        }
        while self.sample_order.len() >= FIT_GAP_MEMO_CAPACITY {
            match self.sample_order.pop_front() {
                Some(old) => {
                    self.samples.remove(&old);
                }
                None => break,
            }
        }
        self.sample_order.push_back(key);
        self.samples.insert(key, at);
    }
}

/// The key of the largest-gap sample of edge `e`'s curve over its interval on face `f`'s
/// surface in [`FitGapMemo`]: what [`fit_gap_edge_digest`] and [`fit_gap_surface_key`] read,
/// apart from the fit's own gaps. `None` when the memo is off or a part has no digest.
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id.
pub(crate) fn gap_sample_key(
    k: &Kernel,
    b: &Brep,
    e: EdgeId,
    f: FaceId,
) -> Result<Option<ContentId>> {
    let Some(mut d) = fit_gap_edge_digest(k, b, e)? else {
        return Ok(None);
    };
    d.tag(0x5A_3D1E);
    fit_gap_surface_key(d, b, f)
}

/// [`gap_sample_key`] of `curve` over `interval` on `surface`, the edge's curve and interval
/// and the face's surface as the B-rep holds them (or evaluation copies of them,
/// [`Curve::clone_for_evaluation`], [`Surface::clone_for_evaluation`], which keep every part the
/// key reads): the same key.
pub(crate) fn gap_sample_key_of(
    k: &Kernel,
    curve: &Curve,
    interval: &Extent1d,
    surface: &Surface,
) -> Option<ContentId> {
    let mut d = fit_gap_edge_digest_of(k, curve, interval)?;
    d.tag(0x5A_3D1E);
    fit_gap_surface_key_of(d, surface)
}

/// Maximum number of drops kept by [`UvDropMemo`]; oldest evicted first.
const UV_DROP_MEMO_CAPACITY: usize = 8192;

/// Not upstream: content-keyed memo of [`create_uv_trim_curve`]'s plain drops, the UV trim
/// curve a first `DropCurve` makes in one piece over the edge's whole interval. A body read
/// back from its record has no trims on its analytic faces (the import rebuilds them), so
/// every export, tight box, check and blend of a part fitted every plane trim of the part
/// again, feature after feature: work that grew with the part, not with the edit. Keyed by a
/// 128-bit [`ContentId`] over everything that drop reads ([`uv_drop_key`]): the kernel's
/// tolerances, context and fixes, the fit tolerance, the face's surface (its evaluation
/// geometry and zone tolerance) and range, and the edge's curve and interval. Only that one
/// path is kept: its only edit of the B-rep is clearing and restoring the face surface's
/// owner, which a hit still does. Bounded by [`UV_DROP_MEMO_CAPACITY`] with deterministic
/// FIFO eviction. A hit is what the drop makes again; clearing it changes no result, only
/// speed.
#[derive(Debug, Default)]
pub(crate) struct UvDropMemo {
    drops: std::collections::BTreeMap<ContentId, CreatedUvTrimCurve>,
    order: std::collections::VecDeque<ContentId>,
}

impl UvDropMemo {
    /// The drop made before for `key`, if kept.
    fn get(&self, key: ContentId) -> Option<CreatedUvTrimCurve> {
        self.drops.get(&key).cloned()
    }

    /// Keeps `drop` for `key`, evicting the oldest entry past [`UV_DROP_MEMO_CAPACITY`].
    fn insert(&mut self, key: ContentId, drop: CreatedUvTrimCurve) {
        if let Some(existing) = self.drops.get_mut(&key) {
            *existing = drop;
            return;
        }
        while self.order.len() >= UV_DROP_MEMO_CAPACITY {
            match self.order.pop_front() {
                Some(old) => {
                    self.drops.remove(&old);
                }
                None => break,
            }
        }
        self.order.push_back(key);
        self.drops.insert(key, drop);
    }
}

/// The [`UvDropMemo`] key of dropping `curve` over `edge_domain` onto `surface` (its owner
/// cleared, as the drop reads it) within `face_domain` at `fit_tol`, its trim proved within
/// `accept` of the edge where its ends are straightened into a pole ([`straighten_pole_ends`]).
/// `None` when the memo is off or the surface or curve has no digest (a curve on a surface, a
/// blend's definition).
fn uv_drop_key(
    k: &Kernel,
    surface: &Surface,
    face_domain: &crate::geom::extent2d::Extent2d,
    curve: &Curve,
    edge_domain: &Extent1d,
    fit_tol: f64,
    accept: f64,
    want_deviation: bool,
) -> Option<ContentId> {
    let kernel = crate::curve::curve::p5::CurveMemoKey::of_kernel(k)?;
    let face_zone_tol = surface.face_zone_tol_3d().ok()?;
    let mut d = Digest::new();
    d.tag(0x0D_0C_0A_7E);
    // the kernel inputs are plain numbers and flags; their derived form writes every one
    kernel.write_debug(k, &mut d);
    d.f64(k.blend_net_tolerance.get());
    d.f64(context_xsect_tol_3d(k, None, SmallTopoType::NormalSize));
    d.f64(approx_tol_3d(k, SmallTopoType::NormalSize));
    d.f64(fit_tol);
    d.f64(accept);
    d.bool(want_deviation);
    d.bool(k.contact_readings().poles().reading() == crate::kernel::PoleReading::ByDerivatives);
    surface.eval_content(&mut d)?;
    match face_zone_tol {
        Some(tol) => {
            d.bool(true);
            d.f64(tol);
        }
        None => d.bool(false),
    }
    face_domain.content(&mut d)?;
    curve.content(&mut d)?;
    edge_domain.content(&mut d)?;
    Some(d.finish())
}

/// The edge-side prefix of a [`FitGapMemo`] digest: kernel state, `xsect_tol`, edge
/// interval, and edge curve. `None` when the memo is off or the curve has no digest.
fn fit_gap_edge_digest(k: &Kernel, b: &Brep, e: EdgeId) -> Result<Option<Digest>> {
    let edge = b.edge(e)?;
    let Some(curve) = edge.curve.as_ref() else {
        return Ok(None);
    };
    Ok(fit_gap_edge_digest_of(k, curve, &edge.interval))
}

/// [`fit_gap_edge_digest`] of an edge whose curve is `curve` and interval `interval`.
fn fit_gap_edge_digest_of(k: &Kernel, curve: &Curve, interval: &Extent1d) -> Option<Digest> {
    // (not the Boolean flag: no evaluation or drop the gap sample makes reads it)
    let kernel = crate::curve::curve::p5::CurveMemoKey::of_kernel_outside_boolean(k)?;
    let xsect_tol = context_xsect_tol_3d(k, None, SmallTopoType::NormalSize);
    let mut d = Digest::new();
    d.tag(0xF17_6A9);
    // the kernel inputs are plain numbers and flags; their derived form writes every one
    kernel.write_debug(k, &mut d);
    d.f64(k.blend_net_tolerance.get());
    d.f64(xsect_tol);
    interval.content(&mut d)?;
    curve.content(&mut d)?;
    Some(d)
}

/// Finishes a [`FitGapMemo`] key with `face`'s surface evaluation geometry and face zone
/// tolerance. `None` when the face has no surface, the surface has no evaluation digest, or
/// `face_zone_tol_3d` fails (letting `calc_max_edge_face_gap` report any unported error).
fn fit_gap_surface_key(d: Digest, b: &Brep, f: FaceId) -> Result<Option<ContentId>> {
    let Some(surface) = b.face(f)?.surface.as_ref() else {
        return Ok(None);
    };
    Ok(fit_gap_surface_key_of(d, surface))
}

/// [`fit_gap_surface_key`] of a face whose surface is `surface`.
fn fit_gap_surface_key_of(mut d: Digest, surface: &Surface) -> Option<ContentId> {
    let Ok(face_zone_tol) = surface.face_zone_tol_3d() else {
        return None;
    };
    surface.eval_content(&mut d)?;
    match face_zone_tol {
        Some(tol) => {
            d.bool(true);
            d.f64(tol);
        }
        None => d.bool(false),
    }
    Some(d.finish())
}

/// Not upstream: the tolerance geometry fitted along the edge `e` is made at (upstream:
/// the edge tolerance): [`create_uv_trim_curve`]'s UV trim curves of its edge uses, and
/// the approximation tolerance of a fillet solver along it
/// (`blend::fillet_executive::p2` `SetFilletParameters`). The fit is the edge tolerance,
/// except where that tolerance only covers the edge's gap: at most the gap gain times the
/// largest edge/face gap `g` of the edge's uses, as the healer sets it to cover a gap
/// (`Fix_TolSizes`). The fit is then the healer's own value for the edge without an
/// edge/edge gap, `max(def, max face tolerance, gain * g - def)`
/// ([`brep_calc_edge_zone_tol_3d`]), capped by the edge tolerance. A tolerance raised
/// to cover a gap so never loosens the fit, and the fit is never above upstream's (the
/// edge tolerance). An edge tolerance a read raised to cover a kept UV trim's distance
/// (not upstream, [`crate::topology::TrimCoverRaises`]) is taken as the tolerance before
/// that raise while the edge holds the raised value.
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id; the unported, cancelled and
/// preparation errors of [`crate::topology::edgeuse::p1::calc_max_edge_face_gap`].
pub fn fit_tolerance(k: &Kernel, b: &mut Brep, e: EdgeId) -> Result<f64> {
    use crate::topology::edgeuse::p1 as eu1;
    let mut edge_tol = b.edge(e)?.tolerance;
    // (a tolerance a read raised to cover a kept trim's distance, held still, fits as the
    // tolerance before the raise: [`crate::topology::TrimCoverRaises`])
    if let Some(&(before, after)) = b.trim_cover_raises().edges.get(&e) {
        if after.to_bits() == edge_tol.to_bits() {
            edge_tol = before;
        }
    }
    // (the largest face tolerance of the edge, as `Fix_TolSizes` takes it)
    let mut max_face_tol = zone_tol3d(k, 0.0);
    for f in crate::topology::edge::faces(b, e, None)? {
        let face_tol = crate::topology::face::p2::tolerance(b, f)?;
        if face_tol > max_face_tol {
            max_face_tol = face_tol;
        }
    }
    // (no gap can lower the fit below the tolerance the edge has without gaps)
    if edge_tol <= brep_calc_edge_zone_tol_3d(k, 0.0, 0.0, b, Some(max_face_tol)) {
        return Ok(edge_tol);
    }
    // (the cached gap, else the gap calculated without caching it on the edge use so the fit
    // leaves the B-rep's gap caches as it found them, memoised on the kernel by geometry
    // content (#20158); a failed calculation, ignored as `GetMaxEdgeFaceGap` ignores it, adds
    // no gap)
    let mut gap = 0.0_f64;
    let mut measured_faces = std::collections::BTreeSet::new();
    let mut edge_digest: Option<Option<Digest>> = None;
    for eu in b.edge(e)?.edgeuses.clone() {
        let g = if !eu1::has_edge_face_gap(b, eu)? {
            None
        } else if eu1::is_max_edge_face_gap_init(b, eu)? {
            eu1::cached_max_edge_face_gap(b, eu)?.map(|g| g.gap_3d)
        } else {
            // Uncached uses of this edge on one face measure the same curve over
            // the same interval against the same surface, including at a seam.
            let face = eu1::face(b, eu)?;
            if measured_faces.contains(&face) {
                continue;
            }
            // (a round's rail on its round: the net's certified bound, never kept in the memo,
            // whose key does not hold the trim or the tolerances it is taken under)
            if let Some(rail) = eu1::blend_rail_gap(k, b, eu)? {
                measured_faces.insert(face);
                if rail.gap_3d > gap {
                    gap = rail.gap_3d;
                }
                continue;
            }
            let base = if let Some(d) = edge_digest {
                d
            } else {
                let d = fit_gap_edge_digest(k, b, e)?;
                edge_digest = Some(d);
                d
            };
            let memo_key = match (base, face) {
                (Some(d), Some(f)) => fit_gap_surface_key(d, b, f)?,
                _ => None,
            };
            let measured = if let Some(key) = memo_key {
                let cached = k
                    .caches
                    .fit_gap_memo
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .get(key);
                if let Some(hit) = cached {
                    hit.into_option()
                } else {
                    k.work_counters.add_fit_gap_calc();
                    let computed =
                        ignored(eu1::calc_max_edge_face_gap(k, b, eu, false))?.map(|g| g.gap_3d);
                    k.caches
                        .fit_gap_memo
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .insert(key, CachedFitGap::from_option(computed));
                    computed
                }
            } else {
                k.work_counters.add_fit_gap_calc();
                ignored(eu1::calc_max_edge_face_gap(k, b, eu, false))?.map(|g| g.gap_3d)
            };
            if measured.is_some() {
                measured_faces.insert(face);
            }
            measured
        };
        if let Some(g) = g {
            if g > gap {
                gap = g;
            }
        }
    }
    // (NaN compares false: the edge tolerance stays the fit)
    if edge_tol <= zone_tol3d(k, gap_gain(k) * gap) {
        let healed = brep_calc_edge_zone_tol_3d(k, 0.0, gap, b, Some(max_face_tol));
        if healed < edge_tol {
            return Ok(healed);
        }
    }
    Ok(edge_tol)
}

/// `CreateUVTrimCurve`: builds the UV trim curve of an edge use by dropping the edge's
/// curve onto the face's surface. Tries, in order: the UV curve of an edge curve that
/// is a curve on this surface (a copy; two copies for a seam); `DropCurve` and
/// `DropAndTrimCurve` at the edge tolerance and again at a larger one (the larger of
/// twice the tolerance and twice the largest edge/face gap, raising the edge
/// tolerance to the error found), with the singularity recoveries; then 101 points
/// dropped to the surface and interpolated. Two UV curves are reduced to one (seams:
/// by the binormal; crossings: by the 1% / 10% rules), the edge or the UV curve is
/// trimmed when their parameter ranges differ by less than the vertex intersection
/// tolerance. `want_deviation` is `pdMaxDeviation != NULL`; `opt_drop_curve_fail` is
/// `pOptDropCurveFail`.
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id; [`SolidError::InvalidInput`] where
/// upstream dereferences null; `SM_ERR` when every attempt fails (no sample point
/// drops); the cascading errors of the evaluators; [`SolidError::Unported`] (module
/// docs).
pub fn create_uv_trim_curve(
    k: &Kernel,
    b: &mut Brep,
    eu: EdgeuseId,
    want_deviation: bool,
    opt_drop_curve_fail: Option<&mut DropCurveFail<ObjectHandle>>,
) -> Result<CreatedUvTrimCurve> {
    create_uv_trim_curve_fitted(k, b, eu, want_deviation, opt_drop_curve_fail, None)
}

/// [`create_uv_trim_curve`] with its drops fitted at `fit` where given, in place of the edge's
/// fit tolerance ([`fit_tolerance`]).
#[allow(clippy::too_many_lines)]
fn create_uv_trim_curve_fitted(
    k: &Kernel,
    b: &mut Brep,
    eu: EdgeuseId,
    want_deviation: bool,
    opt_drop_curve_fail: Option<&mut DropCurveFail<ObjectHandle>>,
    fit: Option<f64>,
) -> Result<CreatedUvTrimCurve> {
    k.work_counters.add_uv_trim_build();
    // (a drop kept in the memo leaves no failure record: only a call that keeps none uses it)
    let memo_ok = opt_drop_curve_fail.is_none();
    // always collect DropCurveData
    let mut local_fail = DropCurveFail::<ObjectHandle>::default();
    let fail: &mut DropCurveFail<ObjectHandle> = match opt_drop_curve_fail {
        Some(f) => f,
        None => &mut local_fail,
    };

    // init output
    fail.un_init();
    fail.brep = brep_handle(b, eu)?;

    // locals
    let e = edge(b, eu)?.ok_or_else(|| null("CreateUVTrimCurve: edge use without edge"))?;
    let fu = faceuse(b, eu)?
        // an edge use of a wire lies on no face: the caller's edge use
        .ok_or_else(|| SolidError::topology(OP, TopologyFailure::EdgeUseNotOnFace))?;
    let f = faceuse_face(b, fu)?.ok_or_else(|| null("CreateUVTrimCurve: face use without face"))?;
    // not upstream: the fit tolerance, the edge tolerance unless that only covers a gap
    let fit_tol = match fit {
        Some(fit) => fit,
        None => fit_tolerance(k, b, e)?,
    };
    let face_rec = b.face(f)?;
    let face_surface = face_rec
        .surface
        .as_ref()
        .ok_or_else(|| null("CreateUVTrimCurve: face without surface"))?
        .clone_for_evaluation()?;
    let face_domain = face_rec.uv_domain;
    let edge_rec = b.edge(e)?;
    let mut curve = edge_rec
        .curve
        .as_ref()
        .ok_or_else(|| null("CreateUVTrimCurve: edge without curve"))?
        .clone_for_evaluation()?;
    // the drops build the edge curve's cache at the edge's tolerance
    // (SmTol::GetApproxTol3d(&m_crCurve) reads pEdge->GetTolerance() through the owner;
    // not upstream: at the fit tolerance, [`fit_tolerance`])
    curve.set_owner_zone_tol_3d(Some(fit_tol));
    let mut edge_domain = edge_rec.interval;
    let uv_trim_at_start = uv_trim_curve(b, eu)?.0.is_some();
    let surface_handle = handle(ObjectKind::Surface, f.index());
    let curve_handle = handle(ObjectKind::Curve, e.index());

    // DropCurve output arguments.
    // If we have a CrvOnSurf for a seam, we will populate uv_curves directly and skip
    // DropCurve
    let mut uv_curves: Vec<Curve> = Vec::new();
    let mut max_dist_to_surf = 0.0_f64;
    let mut max_drop_approx_dev = 0.0_f64;
    let mut max_deviation: Option<f64> = None;
    let mut have_curves = false;

    if let CurveKind::CrvOnSurf(cos) = curve.kind() {
        let base = cos.surface();
        // `pSurface == base || *pSurface == *base` (identity is lost in the port: value
        // equality only) && same orientation as the primary edge use
        if face_surface.approx_eq(k, base)?
            && orientation(b, eu)?
                == orientation(
                    b,
                    primary_edgeuse(b, e)?
                        .ok_or_else(|| null("CreateUVTrimCurve: edge without primary edge use"))?,
                )?
        {
            let uv_curve = cos.uv_curve();
            let surface_uv = face_surface.natural_uv_domain_with_nurb(k)?;
            let tol = tolerance(b, eu)?;

            let (start_pt, _end_pt) = match ignored(uv_curve.ends(k))? {
                Some(ends) => (ends.start, ends.end),
                None => (Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 0.0)),
            };

            let uv_box = uv_curve
                .calculate_bounding_box(
                    k,
                    &uv_curve.natural_interval(),
                    BoundingBoxRequest {
                        normal: true,
                        pseudo: false,
                        polar: false,
                    },
                    true,
                )?
                .normal
                .unwrap_or_default();

            // Checking here to ensure that if this is a seam, we make sure to pick the
            // correct UV line. If this is not a line, then we're good. Then check to
            // see if we are along an edge of the domain for a periodic surface, aka
            // this edgeuse represents a seam.
            let u_length = uv_box.u_interval().length();
            let v_length = uv_box.v_interval().length();

            if u_length < tol
                && ((start_pt.x - surface_uv.u_min()).abs() < tol
                    || (start_pt.x - surface_uv.u_max()).abs() < tol)
                && face_surface.is_periodic(k, &surface_uv, SurfParamType::U)?
            {
                // Must be a seam with constant U, so build the other possible UV curve.
                let other_x = if (start_pt.x - surface_uv.u_min()).abs() < tol {
                    surface_uv.u_max()
                } else {
                    surface_uv.u_min()
                };
                let other_point = Vec3::new(other_x, start_pt.y, 0.0);
                uv_curves = seam_curves(k, uv_curve, other_point - start_pt)?;
                have_curves = true;
                max_dist_to_surf = 0.0;
                if want_deviation {
                    max_deviation = Some(0.0);
                }
            } else if v_length < tol
                && ((start_pt.y - surface_uv.v_min()).abs() < tol
                    || (start_pt.y - surface_uv.v_max()).abs() < tol)
                && face_surface.is_periodic(k, &surface_uv, SurfParamType::V)?
            {
                // Must be a seam with constant V, so build the other possible UV curve.
                let other_y = if (start_pt.y - surface_uv.v_min()).abs() < tol {
                    surface_uv.v_max()
                } else {
                    surface_uv.v_min()
                };
                let other_point = Vec3::new(start_pt.x, other_y, 0.0);
                uv_curves = seam_curves(k, uv_curve, other_point - start_pt)?;
                have_curves = true;
                max_dist_to_surf = 0.0;
                if want_deviation {
                    max_deviation = Some(0.0);
                }
            } else {
                // Not a seam, so just copy the curve
                let mut copy = uv_curve.clone();
                copy.convert_to_2d(k)?;
                // SM_SET_CREATE_UVTRIMCURVE_FAIL(SM_SUCCESS, SM_CTC_FROM_CRVONSURF)
                set_create_fail(
                    k,
                    fail,
                    CreateUvTrimCurvePathType::FromCrvOnSurf,
                    &face_surface,
                    &curve,
                    surface_handle,
                    curve_handle,
                );
                return Ok(CreatedUvTrimCurve {
                    curve: copy,
                    max_dist_to_surf: 0.0,
                    max_deviation: want_deviation.then_some(0.0),
                });
            }
        }
    }

    // Do not trim to Face boundaries: upstream clears the surface's owner for the rest
    // of the call (`SmTemporaryChangeValue`). The port works on a copy, and clears the
    // owner of the face's surface in the B-rep as well (recorded with
    // `begin_surface_owner_cleared`), so that the B-rep reads below
    // (`EvaluateBinormal`'s `smsurf_GetSurfaceCache`, the edge/face gap) see no face,
    // as upstream; it is restored on every return.
    let rescue = crate::topology::face::p2::RescueSurfaceOwner::new(
        b.face(f)?
            .surface
            .as_ref()
            .ok_or_else(|| null("CreateUVTrimCurve: face without surface"))?,
    );
    if let Some(s) = b.face_mut(f)?.surface.as_mut() {
        s.set_owner(None);
    }
    b.begin_surface_owner_cleared(f);
    let result = (|| -> Result<CreatedUvTrimCurve> {
        let mut surface = face_surface;
        let _ = surface.set_owner(None::<ObjectRef>);

        // Not upstream: a plain drop made before from the same content ([`UvDropMemo`]), its
        // pole ends proved within the tolerance the edge has now ([`pole_trim_accept`]).
        let memo_accept = pole_trim_accept(b, e, &surface)?;
        let memo_key = if memo_ok && !uv_trim_at_start {
            uv_drop_key(
                k,
                &surface,
                &face_domain,
                &curve,
                &edge_domain,
                fit_tol,
                memo_accept,
                want_deviation,
            )
        } else {
            None
        };
        if let Some(key) = memo_key {
            let hit = k
                .caches
                .uv_drop_memo
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .get(key);
            if let Some(hit) = hit {
                return Ok(hit);
            }
        }
        // whether the first `DropCurve` made one curve, the drop the memo keeps
        let mut one_first_drop = false;
        // (a drop that read a point beside a pole is not kept: a hit would not count it)
        let beside_poles = k.contact_readings().poles().beside();

        // (not upstream: the fit tolerance, [`fit_tolerance`], for the edge tolerance)
        let mut zone_tol = fit_tol;

        // iter 0 = DropCurve(), 1 = DropAndTrimCurve() only if DropCurve() fails
        // iters 2 and 3 = same with bigger tolerance.
        // DropAndTrimCurve() will find curves that are just slightly too long,
        // extending just a bit across the surface boundary; DropCurve() returns
        // nothing in that case.
        for ii in 0..4_u32 {
            // drop curve to surface
            let mut drop_curve_called = false;
            if !have_curves {
                if ii == 2 {
                    // No success at original tolerance. Try a different tolerance based on
                    // gaps.
                    let gap = max_edge_face_gap(k, b, eu, false)?
                        .ok_or_else(|| null("CreateUVTrimCurve: edge use without gap"))?;

                    // if the gap size says to increase tolerances, try that
                    // else double the tolerance
                    if gap.gap_3d * 2.0 > zone_tol {
                        zone_tol = gap.gap_3d * 2.0;
                    } else {
                        zone_tol *= 2.0;
                    }
                }

                // drop curve to surface
                let mut l_ok;
                if ii == 0 || ii == 2 {
                    drop_curve_called = true;
                    // The status is tested below (`lResult`)
                    let r = status(surface_drop_curve(
                        k,
                        &surface,
                        &face_domain,
                        &curve,
                        &edge_domain,
                        zone_tol,
                        false,
                        Some(crate::intersect::surface_drop_lib::p1::DropFailRecord {
                            fail: &mut *fail,
                            surface: Some(surface_handle),
                            curve: Some(curve_handle),
                        }),
                    ))?;
                    l_ok = r.is_some();
                    if let Some(out) = r {
                        max_dist_to_surf = out.max_dist_to_surf;
                        max_drop_approx_dev = out.max_approx_dev;
                        uv_curves = out.uv_curves;
                    }
                    one_first_drop = ii == 0 && l_ok && uv_curves.len() == 1;
                } else {
                    // (ii==1 || ii==3) - Try DropAndTrimCurve branch
                    drop_curve_called = false;
                    let r = status(surface.drop_and_trim_curve::<ObjectHandle>(
                        k,
                        &face_domain,
                        &curve,
                        &edge_domain,
                        zone_tol,
                        false,
                        true,
                        Some(crate::intersect::surface_drop_lib::p1::DropFailRecord {
                            fail: &mut *fail,
                            surface: Some(surface_handle),
                            curve: Some(curve_handle),
                        }),
                    ))?;
                    l_ok = r.is_some();
                    if let Some(out) = r {
                        max_dist_to_surf = out.max_drop_to_surf;
                        max_drop_approx_dev = out.max_approx_dev;
                        uv_curves = out.uv_curves;
                    }
                    fail.brep = brep_handle(b, eu)?;
                }

                // when dropCurve fails and Surface has singularities - it's likely
                // DropCurve started at a surface singularity
                if (!l_ok || uv_curves.is_empty()) && surface_has_singularities(k, &surface)? {
                    // create a temp curve copy with reverse parameterizaton
                    let mut rev_curve = curve.clone();

                    // Have to trim this, otherwise the reversals mess things up. [081031]
                    // (may snap sIvl by tol to existing knots; status ignored upstream,
                    // passed on by the fork)
                    rev_curve.trim(k, &mut edge_domain, TrimMode::Notify)?;
                    let new_ivl = rev_curve.reverse_parameterization(k, &edge_domain)?;

                    // drop reverse curve to surface (DropCurve's default keep-all TRUE)
                    let r = status(surface_drop_curve(
                        k,
                        &surface,
                        &face_domain,
                        &rev_curve,
                        &new_ivl,
                        zone_tol,
                        true,
                        None,
                    ))?;
                    l_ok = r.is_some();
                    if let Some(out) = r {
                        max_dist_to_surf = out.max_dist_to_surf;
                        max_drop_approx_dev = out.max_approx_dev;
                        uv_curves = out.uv_curves;
                    }

                    // when reverse curve dropping works
                    if l_ok && !uv_curves.is_empty() {
                        // reverse array of sUVCurves
                        let mut cur_ivl = new_ivl;
                        for c in &mut uv_curves {
                            let old = cur_ivl;
                            cur_ivl = c.reverse_parameterization(k, &old)?;
                        }
                        fail.create_path_type = CreateUvTrimCurvePathType::ReverseDropRecovery;
                        fail.brep = brep_handle(b, eu)?;
                    }

                    // when dropReverseCurve fails - it might be that both end points sit on
                    // singularities
                    if !l_ok {
                        l_ok = two_singular_end_points(
                            k,
                            b,
                            eu,
                            &surface,
                            &face_domain,
                            &curve,
                            &edge_domain,
                            zone_tol,
                            fail,
                            &mut max_dist_to_surf,
                            &mut max_drop_approx_dev,
                        )?;
                    }
                    let _ = l_ok;
                }
            }

            // If no UVTrimCurves are made, try next iteration.
            if uv_curves.is_empty() {
                continue;
            }

            // Check for the DropCurve methods returning two curves.
            // The only legitimate ways for this to happen are (1) the curve runs along a
            // seam, or (2) it runs across a seam, but only by less than tolerance. The
            // second case can happen (hopefully only) during read-in: other systems create
            // Faces that span seams on closed surfaces; we split such Faces at the seams
            // when reading in.
            let on_seam = {
                let refs: Vec<&Curve> = uv_curves.iter().collect();
                are_seam_curves(&refs, &edge_domain, drop_curve_called)
            };

            // First check for the second case:
            // If either curve is shorter than tolerance, remove it.
            if uv_curves.len() == 2 && !on_seam {
                let edge_tol = b.edge(e)?.tolerance;
                let start_v = crate::topology::edge::start_vertex(b, e)?
                    .ok_or_else(|| null("CreateUVTrimCurve: edge without start vertex"))?;
                let vtx1_tol = b.vertex(start_v)?.tolerance;
                let other_v = crate::topology::edge::other_vertex(b, e, Some(start_v))?;
                let vtx2_tol = match other_v {
                    Some(v) => b.vertex(v)?.tolerance,
                    None => vtx1_tol,
                };

                // Remove only if one is much smaller than the other. [B513]
                // Have a case where they're seam curves, but Face's tol is bigger than the
                // surface.
                let len1 = crv_on_surf_length(
                    k,
                    &surface,
                    uv_curves.first().ok_or_else(|| null("curves"))?,
                )?;
                let len2 = crv_on_surf_length(
                    k,
                    &surface,
                    uv_curves.get(1).ok_or_else(|| null("curves"))?,
                )?;

                if len1 < len2 / 10.0 && len1 < edge_tol + vtx1_tol {
                    uv_curves.remove(0);
                    fail.create_path_type = CreateUvTrimCurvePathType::ShortPieceSeamCrossRecovery;
                    fail.brep = brep_handle(b, eu)?;
                } else if len2 < len1 / 10.0 && len2 < edge_tol + vtx2_tol {
                    uv_curves.remove(1);
                    fail.create_path_type = CreateUvTrimCurvePathType::ShortPieceSeamCrossRecovery;
                    fail.brep = brep_handle(b, eu)?;
                }
            } // end first 2-curve check: short seam crossing

            // If still two curves, do the seam check: have to decide which to keep.
            if uv_curves.len() == 2 && on_seam {
                // Take care of seam curves by choosing the correct projected curve. This
                // should work for both continuous and discontinuous seam curves.
                // (upstream's "failed to choose one seam curve" test after each removal,
                // `size > 1`, is dead code: a removal leaves one curve. When the tangent
                // matches neither U nor V within two degrees both curves stay and fall
                // through to the 10% rule below, which keeps curve 0.)
                pick_seam_curve(
                    k,
                    b,
                    eu,
                    &surface,
                    &face_domain,
                    &edge_domain,
                    &mut uv_curves,
                    fail,
                )?;
            } // end 2 UVCurves check -- looking for seam curves

            // no curves with DropCurve() (possibly curve crossing seam) - try again with
            // DropAndTrimCurve() which splits curves across seams
            if uv_curves.is_empty() {
                continue;
            }

            // If we have more than one then we may have split them because they cross the
            // boundary. Not upstream (WR-543, tangency-labs/solidcore#1383; the fork's
            // tangency-labs/smlib@e36feb1): keep the longest run of pieces that meet end to
            // end, joined, on the edge parameters it was dropped from. Upstream takes a
            // piece within 10% of the edge's size and stretches it onto the whole edge
            // interval, which puts every trim point off its edge point (up to 5 mm). A run
            // shorter than the edge is then kept only as any shorter trim below: when its
            // ends are within tolerance of the edge's vertices.
            if uv_curves.len() > 1 {
                longest_drop_run(k, &surface, zone_tol, &mut uv_curves)?;
                fail.create_path_type = CreateUvTrimCurvePathType::TenPercentSeamCrossRecovery;
                fail.brep = brep_handle(b, eu)?;
            } // end more than 1 UVTrimCurve due to splitting (not seams) check

            // State: sUVCurves.GetSize() == 1
            let uv_ivl = uv_curves
                .first()
                .ok_or_else(|| null("CreateUVTrimCurve: no UV curve"))?
                .natural_interval();

            // when single UVTrimCurve has same param range as edge - return success
            if are_same(uv_ivl.min(), edge_domain.min())
                && are_same(uv_ivl.max(), edge_domain.max())
            {
                let new_curve = uv_curves
                    .pop()
                    .ok_or_else(|| null("CreateUVTrimCurve: no UV curve"))?;
                let accept = pole_trim_accept(b, e, &surface)?;
                let new_curve =
                    straighten_pole_ends(k, &surface, &curve, &edge_domain, new_curve, accept)?;
                if fail.create_path_type == CreateUvTrimCurvePathType::Unknown {
                    fail.create_path_type = CreateUvTrimCurvePathType::Okay;
                    fail.brep = brep_handle(b, eu)?;
                }

                // clean up Surface Cache side-effect of attaching 2nd UVTrimCurve
                let attached = !uv_trim_at_start && uv_trim_curve(b, eu)?.0.is_some();
                if attached {
                    delete_uv_trim_curve(b, eu)?; // TRUE = delete existing UVTrimCurve
                }

                // successfully constructed and selected a UVTrimCurve for this Edgeuse -
                // set output
                finish(
                    k,
                    b,
                    e,
                    ii,
                    want_deviation,
                    &mut max_dist_to_surf,
                    &mut max_deviation,
                    max_drop_approx_dev,
                )?;
                let created = CreatedUvTrimCurve {
                    curve: new_curve,
                    max_dist_to_surf,
                    max_deviation,
                };
                // the plain drop, which edited nothing but the surface's owner: kept, where its
                // trim was proved at the tolerance its key names (the edge's, not raised since)
                if let Some(key) = memo_key
                    .filter(|_| ii == 0 && one_first_drop && !attached && accept == memo_accept)
                    .filter(|_| k.contact_readings().poles().beside() == beside_poles)
                {
                    k.caches
                        .uv_drop_memo
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .insert(key, created.clone());
                }
                return Ok(created);
            }

            // single UVTrimCurve with shorter param range than edge

            // Don't edit the Edge unless we are keeping the UVCurve.
            let mut edit_uv_min = false;
            let mut edit_uv_max = false;

            // Get the 2D end points of the Drop Curve
            let (uv_start, uv_end) = match ignored(
                uv_curves
                    .first()
                    .ok_or_else(|| null("CreateUVTrimCurve: no UV curve"))?
                    .ends(k),
            )? {
                Some(ends) => (ends.start, ends.end),
                None => (Vec3::UNDEF, Vec3::UNDEF),
            };
            let uv_start_2d = Point2::new(uv_start.x, uv_start.y);
            let uv_end_2d = Point2::new(uv_end.x, uv_end.y);

            // Get the 3D end points of the Drop Curve
            let drop_curve_start_3d = surface.evaluate_point(k, uv_start_2d)?;
            let drop_curve_end_3d = surface.evaluate_point(k, uv_end_2d)?;

            // Get the local XSect Tolerances
            // (`SmTol::GetXSectTol3d(pEdge, pVertex)` takes the system zone tolerance for a
            // missing vertex; a missing vertex is dereferenced only where that end's
            // parameter differs)
            let (start_vertex, end_vertex) = crate::topology::edge::start_end_vertices(b, e)?;
            let edge_tol = b.edge(e)?.tolerance;
            let vertex_zone_tol = |v: Option<crate::topology::VertexId>| -> Result<f64> {
                match v {
                    Some(v) => Ok(b.vertex(v)?.tolerance),
                    None => Ok(crate::geom::tol::zone_tol_3d(k, SmallTopoType::NormalSize)),
                }
            };
            let start_xsect_tol =
                xsect_tol_3d_from_zones(k, edge_tol, vertex_zone_tol(start_vertex)?);
            let end_xsect_tol = xsect_tol_3d_from_zones(k, edge_tol, vertex_zone_tol(end_vertex)?);

            // when Edge/UVCurve min params differ
            if !are_same(uv_ivl.min(), edge_domain.min()) {
                let start_vertex = start_vertex
                    .ok_or_else(|| null("CreateUVTrimCurve: edge without start vertex"))?;
                if b.vertex(start_vertex)?.point.distance(drop_curve_start_3d) < start_xsect_tol {
                    edit_uv_min = true;
                } else {
                    // Edge StartParam differs by more than the intersection tolerance:
                    // curve may have stepped off the surface. Do not accept this uv curve.
                    uv_curves.clear();
                    continue;
                }
            }

            // when Edge/UVCurve max params differ
            if !are_same(uv_ivl.max(), edge_domain.max()) {
                let end_vertex =
                    end_vertex.ok_or_else(|| null("CreateUVTrimCurve: edge without end vertex"))?;
                if b.vertex(end_vertex)?.point.distance(drop_curve_end_3d) < end_xsect_tol {
                    edit_uv_max = true;
                } else {
                    // Curve may have stepped off the surface - try again with larger
                    // tolerance.
                    uv_curves.clear();
                    continue;
                }
            }

            // We are keeping the curve, edit as necessary
            if edit_uv_min {
                // Sometimes the uv curve can actually come back longer, due to noise. In
                // that case, trim the uv curve.
                if uv_ivl.min() < edge_domain.min() {
                    let mut new_ivl = Extent1d::from_min_max(edge_domain.min(), uv_ivl.max());
                    if let Some(c) = uv_curves.first_mut() {
                        // may snap sIvl by tol to existing knots
                        c.trim(k, &mut new_ivl, TrimMode::Notify)?;
                    }
                    fail.create_path_type =
                        CreateUvTrimCurvePathType::OnePercentUvTrimCurveTrimRecovery1;
                    fail.brep = brep_handle(b, eu)?;
                } else {
                    // change Edge parameter to match UVTrimCurve parameter
                    let mut new_ivl = Extent1d::from_min_max(uv_ivl.min(), edge_domain.max());
                    crate::topology::edge::set_interval(b, e, &new_ivl)?;
                    edge_domain = b.edge(e)?.interval;
                    fail.create_path_type = CreateUvTrimCurvePathType::OnePercentEdgeTrimRecovery1;
                    fail.brep = brep_handle(b, eu)?;

                    // Also have to update any other Edgeuses on this Edge.
                    trim_other_uv_curves(k, b, e, eu, &mut new_ivl)?;
                }
            }
            if edit_uv_max {
                // Sometimes the uv curve can actually come back longer, due to noise. In
                // that case, trim the uv curve.
                if uv_ivl.max() > edge_domain.max() {
                    if let Some(c) = uv_curves.first_mut() {
                        // From where the curve starts now: the trim at its start may have
                        // moved that up to a knot, past `uv_ivl.min()` (#43651).
                        let start = c.natural_interval().min();
                        let mut new_ivl = Extent1d::from_min_max(start, edge_domain.max());
                        // may snap sIvl by tol to existing knots
                        c.trim(k, &mut new_ivl, TrimMode::Notify)?;
                    }
                    fail.create_path_type =
                        CreateUvTrimCurvePathType::OnePercentUvTrimCurveTrimRecovery2;
                    fail.brep = brep_handle(b, eu)?;
                } else {
                    // Change Edge parameter to match UVTrimCurve parameter.
                    let mut new_ivl = Extent1d::from_min_max(edge_domain.min(), uv_ivl.max());
                    crate::topology::edge::set_interval(b, e, &new_ivl)?;
                    // (sEdgeDomain = pEdge->GetInterval() is not read again upstream)
                    fail.create_path_type = CreateUvTrimCurvePathType::OnePercentEdgeTrimRecovery2;
                    fail.brep = brep_handle(b, eu)?;

                    // Also have to update any other Edgeuses on this Edge.
                    trim_other_uv_curves(k, b, e, eu, &mut new_ivl)?;
                }
            }

            // State: we have accepted the single UV Trim curve, and probably adjusted the
            // Edge's param range.
            let new_curve = uv_curves
                .pop()
                .ok_or_else(|| null("CreateUVTrimCurve: no UV curve"))?;
            // the edge's interval as the recovery above left it (it may have shortened the edge)
            let shortened = b.edge(e)?.interval;
            let new_curve = straighten_pole_ends(
                k,
                &surface,
                &curve,
                &shortened,
                new_curve,
                pole_trim_accept(b, e, &surface)?,
            )?;

            // clean up Surface Cache side-effect of attaching 2nd UVTrimCurve
            if !uv_trim_at_start && uv_trim_curve(b, eu)?.0.is_some() {
                delete_uv_trim_curve(b, eu)?; // TRUE = delete existing UVTrimCurve
            }

            // successfully constructed and set a UVTrimCurve for this Edgeuse
            finish(
                k,
                b,
                e,
                ii,
                want_deviation,
                &mut max_dist_to_surf,
                &mut max_deviation,
                max_drop_approx_dev,
            )?;
            return Ok(CreatedUvTrimCurve {
                curve: new_curve,
                max_dist_to_surf,
                max_deviation,
            });
        } // end iters trying DropCurve and DropAndTrimCurve

        // If we make it to here all other attempts have failed to create a curve our last
        // attempt is to tessellate the curve and drop points.
        //
        // It works better to quit here, without doing the brute-force point-dropping
        // algorithm. It's often because the 3d curve runs across a seam, in an incomplete
        // model. In this case, this will create a uv curve that jumps wildly from one end
        // of the domain to the other, rendering it misleading and mostly useless. In such a
        // case, the caller can deal with the lack of a uv trim curve appropriately.
        // [B513 B556 B557] However, there are cases where this is necessary, so we have to
        // leave it in for now.
        brute_force(
            k,
            b,
            eu,
            e,
            &surface,
            &face_domain,
            &curve,
            &edge_domain,
            want_deviation,
            uv_trim_at_start,
            fail,
        )
    })();
    // the temporary change's destructor restores the owner on every return
    b.end_surface_owner_cleared(f);
    if let Some(s) = b.face_mut(f)?.surface.as_mut() {
        rescue.restore(s);
    }
    // the face's tolerance may have changed while the surface had no owner
    b.sync_face_surface_tolerance(f)?;
    result
}

/// `SM_SET_CREATE_UVTRIMCURVE_FAIL(SM_SUCCESS, path)`.
fn set_create_fail(
    k: &Kernel,
    fail: &mut DropCurveFail<ObjectHandle>,
    path: CreateUvTrimCurvePathType,
    surface: &Surface,
    curve: &Curve,
    surface_handle: ObjectHandle,
    curve_handle: ObjectHandle,
) {
    fail.set(&DropCurveFailArgs {
        outcome: DropOutcome::Dropped,
        from_call: 3,
        create_path_type: path,
        has_context: true,
        // (kernel-free: a lazy analytic answers its NURB-less base's empty domain)
        uv_domain: surface.natural_uv_domain_if_built(),
        surface: Some(surface_handle),
        curve: Some(curve_handle),
        interval: curve.natural_interval(),
        approx_tol_3d: approx_tol_3d(k, SmallTopoType::NormalSize),
        max_drop_to_surf_arg: 0.0,
        max_approx_dev: 0.0,
        uv_curves_arg: None,
        keep_all_drop_curves: UNSURE,
        degen_curve: UNSURE,
        degen_surf_u: UNSURE,
        degen_surf_v: UNSURE,
        drop_domain_is_contained: UNSURE,
        max_drop_to_surf: 0.0,
        ..DropCurveFailArgs::default()
    });
}

/// The end of a successful `CreateUVTrimCurve`: sets the outputs and, when a larger
/// tolerance was needed (`ii > 1`), the edge tolerance from the actual gaps.
#[allow(clippy::too_many_arguments)]
fn finish(
    k: &Kernel,
    b: &mut Brep,
    e: EdgeId,
    ii: u32,
    want_deviation: bool,
    max_dist_to_surf: &mut f64,
    max_deviation: &mut Option<f64>,
    max_drop_approx_dev: f64,
) -> Result<()> {
    if want_deviation {
        *max_deviation = Some(max_drop_approx_dev);
    } else {
        // Put the entire error into the one output.
        *max_dist_to_surf = crate::geom::vector3d::sqrt(
            *max_dist_to_surf * *max_dist_to_surf + max_drop_approx_dev * max_drop_approx_dev,
        );
    }

    // If we had to use a bigger tolerance, update the Edge's tolerance according to the
    // actual gaps.
    // Not upstream (#21131): hold the tolerance raise during a check's trim build
    // (`Kernel::with_held_trim_raise`) or on a validate-only body, matching `get_or_create_uv_trim_curve`.
    if ii > 1 && !k.caches.hold_trim_raise.get() && !b.validate_only() {
        let error = if want_deviation {
            crate::geom::vector3d::sqrt(
                *max_dist_to_surf * *max_dist_to_surf + max_drop_approx_dev * max_drop_approx_dev,
            )
        } else {
            *max_dist_to_surf
        };
        edge_set_tolerance(b, e, error * 1.01)?;
    }
    Ok(())
}

/// Trims the UV trim curves of the edge's other edge uses to `new_ivl` (their statuses
/// are ignored; the snapped interval carries over from one to the next).
///
/// Upstream `SmBSplineCurve::Trim` reads `SmTol::GetZoneTol3d(this)`, which walks an
/// attached UV trim curve's `SmEdgeuse` owner to `e` and returns `pEdge->GetTolerance()`
/// (`SM_USE_OLDTOL`), rather than the system zone tolerance that owner-less
/// [`Curve::trim`] reads from `k` (as in `sm_TrimRail`, `blend::fillet_solver::p1`).
/// Not upstream: that tolerance is the fit tolerance ([`fit_tolerance`]), so a tolerance
/// raised to cover the edge's gap does not widen the knot snap either.
fn trim_other_uv_curves(
    k: &Kernel,
    b: &mut Brep,
    e: EdgeId,
    this: EdgeuseId,
    new_ivl: &mut Extent1d,
) -> Result<()> {
    let mut tk = Kernel::new(&crate::kernel::KernelOptions {
        tolerances: crate::kernel::Tolerances {
            zone_tol_3d: zone_tol3d(k, fit_tolerance(k, b, e)?),
            ..k.tolerances
        },
        ..crate::kernel::KernelOptions::default()
    });
    tk.seed = k.seed;
    tk.cancel.clone_from(&k.cancel);
    for x in crate::topology::edge::edgeuses(b, e, None, None)? {
        if x == this {
            continue;
        }
        if uv_trim_curve_pointer(b, x)?.is_none() {
            continue;
        }
        if let Some(c) = b.edgeuse_mut(x)?.uv_trim_curve.as_mut() {
            // may snap sIvl by tol to existing knots
            c.trim(&tk, new_ivl, TrimMode::Notify)?;
        }
    }
    Ok(())
}

/// The recovery for a curve whose both ends drop to singularities: drops the two halves
/// separately and joins them. Upstream leaves the joined curve in the array of the
/// second half, which is destroyed unused (module docs; WR-158): the result is always "no curves", with `lResult` success when the join worked. Returns `lResult`.
#[allow(clippy::too_many_arguments)]
fn two_singular_end_points(
    k: &Kernel,
    b: &Brep,
    eu: EdgeuseId,
    surface: &Surface,
    face_domain: &crate::geom::extent2d::Extent2d,
    curve: &Curve,
    edge_domain: &Extent1d,
    zone_tol: f64,
    fail: &mut DropCurveFail<ObjectHandle>,
    max_dist_to_surf: &mut f64,
    max_drop_approx_dev: &mut f64,
) -> Result<bool> {
    // see if both curve ends drop to singularities
    let mut start_singularity = false;
    let mut end_singularity = false;
    let surface_uv_domain = surface.natural_uv_domain_with_nurb(k)?;

    // Curve EndPoints
    let start_point = curve.evaluate_point(k, edge_domain.min())?;
    let end_point = curve.evaluate_point(k, edge_domain.max())?;

    // drop curve endpoints onto surface
    let start_drop = surface_drop_point(k, surface, start_point, &surface_uv_domain)?;
    if start_drop.found {
        start_singularity = surface_is_singularity(k, surface, start_drop.uv)?.0;
        if start_singularity {
            let end_drop = surface_drop_point(k, surface, end_point, &surface_uv_domain)?;
            if end_drop.found {
                end_singularity = surface_is_singularity(k, surface, end_drop.uv)?.0;
            }
        }
    }

    // if both ends map to singulartities
    if !(start_singularity && end_singularity) {
        return Ok(false);
    }

    // get the edge half domains
    let mut first_half = Extent1d::from_min_max(edge_domain.min(), edge_domain.evaluate(0.5));
    let mut second_half = Extent1d::from_min_max(edge_domain.evaluate(0.5), edge_domain.max());

    // create a pair of temp curve copies for each half of the target curve
    let mut first_curve = curve.clone();
    let mut second_curve = curve.clone();

    // trim curves to their half of the original curve (may snap sIvl by tol to
    // existing knots)
    first_curve.trim(k, &mut first_half, TrimMode::Notify)?;
    second_curve.trim(k, &mut second_half, TrimMode::Notify)?;

    // reverse the parameterization of the 1st half
    let new_interval = first_curve.reverse_parameterization(k, &first_half)?;

    // drop the 1st half curve to surface
    let first = status(surface_drop_curve(
        k,
        surface,
        face_domain,
        &first_curve,
        &new_interval,
        zone_tol,
        true,
        None,
    ))?;
    let mut l_result = false;
    // when 1st half dropped successfully - carry on
    if let Some(mut first_out) = first {
        *max_dist_to_surf = first_out.max_dist_to_surf;
        *max_drop_approx_dev = first_out.max_approx_dev;
        if first_out.uv_curves.len() == 1 {
            // drop the 2nd half curve to the surface
            let second = status(surface_drop_curve(
                k,
                surface,
                face_domain,
                &second_curve,
                &second_half,
                zone_tol,
                true,
                None,
            ))?;
            // when 2nd half dropped successfully - carry on
            if let Some(mut second_out) = second {
                *max_dist_to_surf = second_out.max_dist_to_surf;
                *max_drop_approx_dev = second_out.max_approx_dev;
                if second_out.uv_curves.len() == 1 {
                    // restore parameterization of 1stHalf drop curve
                    if let Some(c) = first_out.uv_curves.first_mut() {
                        let old = new_interval;
                        c.reverse_parameterization(k, &old)?;
                    }

                    // stitch the two halves together
                    let second_curve_out = second_out
                        .uv_curves
                        .pop()
                        .ok_or_else(|| null("two singular end points: no second curve"))?;
                    first_out.uv_curves.push(second_curve_out);
                    let mut halves = first_out
                        .uv_curves
                        .into_iter()
                        .map(b_spline_of)
                        .collect::<Result<Vec<BSplineCurve>>>()?;
                    let joined = status(BSplineCurve::create_by_joining(&mut halves, None))?;

                    // when stitching worked (the joined curve is dropped with the
                    // second half's array: upstream defect WR-158, module docs)
                    if joined.is_some() {
                        l_result = true;
                        fail.create_path_type =
                            CreateUvTrimCurvePathType::TwoSingularEndPtsRecovery;
                        fail.brep = brep_handle(b, eu)?;
                    }
                }
            }
        }
    }
    Ok(l_result)
}

/// The seam choice of `CreateUVTrimCurve` for two UV curves along either side of a
/// seam: keeps the one whose side the binormal points to. Where the edge tangent lines
/// up with neither the U nor the V derivative within two degrees both curves remain
/// (the caller falls through to the 10% rule).
#[allow(clippy::too_many_arguments)]
fn pick_seam_curve(
    k: &Kernel,
    b: &mut Brep,
    eu: EdgeuseId,
    surface: &Surface,
    face_domain: &crate::geom::extent2d::Extent2d,
    edge_domain: &Extent1d,
    uv_curves: &mut Vec<Curve>,
    fail: &mut DropCurveFail<ObjectHandle>,
) -> Result<()> {
    // Get this edgeuse's Position (3d) near edge's midPoint (status ignored upstream,
    // passed on by the fork).
    let mid_param = if orientation(b, eu)? == OrientType::Same {
        0.48765
    } else {
        1.0 - 0.48765
    };
    normalized_evaluate(k, b, eu, mid_param, false, false, true)?;

    // evaluate NearMid 1st UVCurve Point clamped to face domain (for seams: coincident
    // to sMidPoint, for crossing curves: not). Use the uv curve's domain, not the
    // Edge's. On a seam, it's the same as the Edge's, but if crossing, we need the
    // curve's own midpoint; Edge midpoint might not even be within its own domain.
    // [091030]
    let (uv_pnt1, uv_pnt2) = {
        let c1 = uv_curves.first().ok_or_else(|| null("seam: no curve"))?;
        let c2 = uv_curves
            .get(1)
            .ok_or_else(|| null("seam: no second curve"))?;
        (
            c1.evaluate_point(k, c1.natural_interval().evaluate(0.48765))?,
            c2.evaluate_point(k, c2.natural_interval().evaluate(0.48765))?,
        )
    };
    let uv1 = face_domain.clamp_point(Point2::new(uv_pnt1.x, uv_pnt1.y));
    let uv2 = face_domain.clamp_point(Point2::new(uv_pnt2.x, uv_pnt2.y));

    // project NearMid UVCurve Points to 3Space through Edgeuse->Face->Surface
    let (_p1, du1, dv1) = surface.evaluate_1st_derivatives(k, uv1, true, true)?;
    let (_p2, du2, dv2) = surface.evaluate_1st_derivatives(k, uv2, true, true)?;

    // When there are still 2 UVTrimCurves expect to have 2 UVCurves running down either
    // side of a seam curve. Find the right one for this Edgeuse.
    // bWorkIn3d = TRUE: proj Edge pts to Surface, FALSE: use pUVTrimCurve to calc
    // Surface points. We can't use UVTrimCurves here, because that's what we're
    // creating.
    let mid = evaluate_binormal(
        k,
        b,
        eu,
        edge_domain.evaluate(0.48765),
        true,
        &BinormalOptions::default(),
    )?;
    let (binormal, tangent) = (mid.binormal, mid.tangent);

    // Get angles between Binormal and the facePoints' U and V derivs.
    let ang_bin_u1 = vec_status(du1.angle_between(binormal))?;
    let ang_bin_u2 = vec_status(du2.angle_between(binormal))?;
    let (max_ang_bin_u, min_ang_bin_u) = if ang_bin_u1 > ang_bin_u2 {
        (ang_bin_u1, ang_bin_u2)
    } else {
        (ang_bin_u2, ang_bin_u1)
    };

    let ang_bin_v1 = vec_status(dv1.angle_between(binormal))?;
    let ang_bin_v2 = vec_status(dv2.angle_between(binormal))?;
    let (max_ang_bin_v, min_ang_bin_v) = if ang_bin_v1 > ang_bin_v2 {
        (ang_bin_v1, ang_bin_v2)
    } else {
        (ang_bin_v2, ang_bin_v1)
    };

    // get angles between tangent and the facePoints' U and V tangents
    let mut ang_tan_u1 = vec_status(du1.angle_between(tangent))?;
    let mut ang_tan_v1 = vec_status(dv1.angle_between(tangent))?;
    let mut ang_tan_u2 = vec_status(du2.angle_between(tangent))?;
    let mut ang_tan_v2 = vec_status(dv2.angle_between(tangent))?;

    // The angles with the edge-curve tangent are used only for checking which
    // derivative lines up with the edge. For that, we don't care parallal or
    // anti-parallel, so mirror them about 90 degrees so that 180 degrees maps to 0.
    for a in [
        &mut ang_tan_u1,
        &mut ang_tan_v1,
        &mut ang_tan_u2,
        &mut ang_tan_v2,
    ] {
        if *a > PI / 2.0 {
            *a = PI - *a;
        }
    }

    // The cross-boundary derivative points into the face at the low end of the domain,
    // and out of the face at the high end. The binormal always points into the face. So
    // check whether the CBD and the binormal are in the same or opposite directions.
    // The CBD is the one that does not line up with the curve tangent. We check that
    // here, within two degrees.
    let two_deg = 2.0 * PI / 180.0;

    if ang_tan_v1 < two_deg || ang_tan_v2 < two_deg {
        // V lines up, so U is the cross-boundary deriv (if curve is a seam).
        let keep_first = (PI - max_ang_bin_u < min_ang_bin_u && uv_pnt1.x > uv_pnt2.x) // keep max curve and max curve is 1st
            || (PI - max_ang_bin_u > min_ang_bin_u && uv_pnt1.x < uv_pnt2.x); // keep min curve and min curve is 1st
        remove_seam_curve(b, eu, uv_curves, fail, keep_first)?;
    } else if ang_tan_u1 < two_deg || ang_tan_u2 < two_deg {
        // U lines up, so V is the cross-boundary deriv (if curve is a seam).
        let keep_first = (PI - max_ang_bin_v < min_ang_bin_v && uv_pnt1.y > uv_pnt2.y) // keep max curve and max curve is 1st
            || (PI - max_ang_bin_v > min_ang_bin_v && uv_pnt1.y < uv_pnt2.y); // keep min curve and min curve is 1st
        remove_seam_curve(b, eu, uv_curves, fail, keep_first)?;
    }
    Ok(())
}

/// Removes the 2nd (`keep_first`) or the 1st UV curve of a seam pair.
fn remove_seam_curve(
    b: &Brep,
    eu: EdgeuseId,
    uv_curves: &mut Vec<Curve>,
    fail: &mut DropCurveFail<ObjectHandle>,
    keep_first: bool,
) -> Result<()> {
    if keep_first {
        // remove 2nd UVTrimCurve
        uv_curves.remove(1);
    } else {
        // remove 1st UVTrimCurve
        uv_curves.remove(0);
    }
    fail.create_path_type = CreateUvTrimCurvePathType::PickOneSeamRecovery;
    fail.brep = brep_handle(b, eu)?;
    Ok(())
}

/// How many steps [`brute_force`] samples its edge in: it drops `SAMPLES + 1` points.
const SAMPLES: u32 = 100;

/// Makes room for the edge's last sample `end` in [`brute_force`]'s kept points, when it
/// lies within `uv_tol` of the last of them (not upstream, tangency-labs/solidcore#3370).
///
/// The kept points within `uv_tol` of `end` go (never the first), so the points stay
/// `uv_tol` apart. The samples skipped between the last point left and `end` dropped onto
/// one place, a border the edge runs past within its tolerance: on their own they leave
/// a parameter gap there, after which the interpolating cubic overshoots, out of the face
/// and to a near stop. So each skipped sample gets the point on the straight UV line from
/// the last point to `end`, at its own parameter, when those points stay `uv_tol` apart;
/// `max_dist` takes their distances from the edge. `on_surface` moves a lifted point by
/// whole periods into the surface's natural domain, where it is evaluated: a NURBS
/// evaluates past its domain on its end span, not at the periodic place.
#[allow(clippy::too_many_arguments)]
fn end_on_last_sample(
    k: &Kernel,
    surface: &Surface,
    curve: &Curve,
    edge_domain: &Extent1d,
    uv_tol: f64,
    end: Point3,
    on_surface: impl Fn(Point3) -> Point2,
    points: &mut Vec<Point3>,
    params: &mut Vec<f64>,
    samples: &mut Vec<u32>,
    max_dist: &mut f64,
) -> Result<()> {
    while points.len() > 1 && points.last().is_some_and(|l| end.distance(*l) <= uv_tol) {
        points.pop();
        params.pop();
        samples.pop();
    }
    let (Some(&last), Some(&last_ii)) = (points.last(), samples.last()) else {
        return Ok(());
    };
    let gap = SAMPLES.saturating_sub(last_ii);
    if gap < 2 || end.distance(last) / f64::from(gap) <= uv_tol {
        return Ok(());
    }
    for j in 1..gap {
        let s = f64::from(j) / f64::from(gap);
        let pnt = last + (end - last) * s;
        let ii = last_ii + j;
        let param = edge_domain.evaluate(f64::from(ii) / f64::from(SAMPLES));
        let on_edge = *curve
            .evaluate(k, param, 1, true, true)?
            .first()
            .ok_or_else(|| null("brute force: no point"))?;
        let on_face = surface.evaluate_point(k, on_surface(pnt))?;
        *max_dist = max_dist.max(on_face.distance(on_edge));
        points.push(pnt);
        params.push(param);
        samples.push(ii);
    }
    Ok(())
}

/// The last attempt of `CreateUVTrimCurve`: drops 101 points of the edge curve to the
/// surface and interpolates the sample points that are far enough apart.
#[allow(clippy::too_many_arguments)]
fn brute_force(
    k: &Kernel,
    b: &mut Brep,
    eu: EdgeuseId,
    e: EdgeId,
    surface: &Surface,
    face_domain: &crate::geom::extent2d::Extent2d,
    curve: &Curve,
    edge_domain: &Extent1d,
    want_deviation: bool,
    uv_trim_at_start: bool,
    fail: &mut DropCurveFail<ObjectHandle>,
) -> Result<CreatedUvTrimCurve> {
    let mut max_dist = 0.0_f64;
    let mut max_dev = 0.0_f64;

    // locals for GlobalPointSolve
    let mut points: Vec<Point3> = Vec::new();
    let mut params: Vec<f64> = Vec::new();
    let uv_tol = EFF_ZERO_SQRT * (face_domain.size().length() + 1.0);
    let edge_tol = b.edge(e)?.tolerance;
    // Closure uses the kernel's rounding scale, not the fitting tolerance: a narrow
    // open patch does not acquire a period just because the edge has a large gap.
    let natural = surface.natural_uv_domain_with_nurb(k)?;
    let u_period = surface
        .is_closed(k, &natural, SurfParamType::U, None, false)?
        .0
        .then_some(natural.u_interval().length())
        .filter(|p| p.is_finite() && *p > 0.0);
    let v_period = surface
        .is_closed(k, &natural, SurfParamType::V, None, false)?
        .0
        .then_some(natural.v_interval().length())
        .filter(|p| p.is_finite() && *p > 0.0);

    // The face's own parameter box may be narrower than where its edge's lift goes: an import
    // lifts a rim continuously round a closed surface, past the box the face had before its
    // seams were completed. Solving inside that box pulls every sample beyond it onto its
    // edge, the same point again and again, which the spacing test below then drops: the trim
    // is built over the part of the edge inside the box only. Along a periodic direction every
    // parameter of the period is a place on the face's surface, so solve over all of it.
    let mut solve_u = (face_domain.u_min(), face_domain.u_max());
    let mut solve_v = (face_domain.v_min(), face_domain.v_max());
    if u_period.is_some() {
        solve_u = (
            solve_u.0.min(natural.u_min()),
            solve_u.1.max(natural.u_max()),
        );
    }
    if v_period.is_some() {
        solve_v = (
            solve_v.0.min(natural.v_min()),
            solve_v.1.max(natural.v_max()),
        );
    }
    let solve_domain =
        crate::geom::extent2d::Extent2d::from_bounds(solve_u.0, solve_v.0, solve_u.1, solve_v.1);
    // a lifted point moved by whole periods into the natural domain, to evaluate it
    let on_surface = |p: Point3| {
        Point2::new(
            crate::eval::uv::unwrap(p.x, 0.5 * (natural.u_min() + natural.u_max()), u_period),
            crate::eval::uv::unwrap(p.y, 0.5 * (natural.v_min() + natural.v_max()), v_period),
        )
    };

    // which of the samples each kept point is
    let mut samples: Vec<u32> = Vec::new();

    // for 101 points
    for ii in 0..=SAMPLES {
        // evaluate the curve at evenly spaced parameter points
        let param = edge_domain.evaluate(f64::from(ii) / f64::from(SAMPLES));
        let pv = curve.evaluate(k, param, 1, true, true)?;
        let p0 = *pv.first().ok_or_else(|| null("brute force: no point"))?;

        // find closest point on surface to sample point
        let solutions = surface.global_point_solve::<NoObject>(
            k,
            Some(NoObject),
            &solve_domain,
            SolverOperation::Minimize,
            p0,
            edge_tol,
            None,
            SolutionRequested::All,
        )?;

        // when a closest point was found
        if let Some(sol) = solutions.as_slice().first() {
            // get the surface UV Point from the solution array
            let mut pnt = Point3::new(sol.start.param(0)?, sol.start.param(1)?, 0.0);
            // Interpolate a continuous lift of the surface parameters. A jump between
            // equivalent seam sides is a change of chart, not motion across the patch.
            if let Some(previous) = points.last() {
                pnt.x = crate::eval::uv::unwrap(pnt.x, previous.x, u_period);
                pnt.y = crate::eval::uv::unwrap(pnt.y, previous.y, v_period);
            }

            // save the first sample Point and subsequent ones that are far enough apart
            let far = points.last().is_none_or(|l| pnt.distance(*l) > uv_tol);
            // Not upstream (tangency-labs/solidcore#3370): the edge's last sample is kept even
            // within `uv_tol` of the sample before it, so the trim ends where its edge ends (a
            // pcurve shares its edge's interval, Edgeuse test 25). Dropped, the trim stopped
            // at that earlier sample: a mitre edge whose last two samples both drop onto a
            // round's rail, a ten-millionth apart; an edge whose last samples, past the face's
            // border, all drop onto the same border point.
            let ends_edge =
                ii == SAMPLES && !far && points.len() > 1 && pnt.x.is_finite() && pnt.y.is_finite();
            if ends_edge {
                end_on_last_sample(
                    k,
                    surface,
                    curve,
                    edge_domain,
                    uv_tol,
                    pnt,
                    on_surface,
                    &mut points,
                    &mut params,
                    &mut samples,
                    &mut max_dist,
                )?;
            }
            if far || ends_edge {
                points.push(pnt);
                params.push(param);
                samples.push(ii);

                // (the solution's own first object, as `sm_CalcDistAndDev` reads it:
                // upstream every solution of `pTmpSurface->GlobalPointSolve` names that
                // surface, the fast drops `this` and `GlobalPointSolve_1` its branch owner,
                // while the port's solve returns them without objects; name the solved
                // surface again so the distance and deviation are measured, not -1)
                let mut named = *sol;
                if let Some(first) = named.objects.first_mut() {
                    *first = Some(NoObject);
                }
                let (dist, dev) =
                    calc_dist_and_dev(k, p0, &named, |_| Some(surface), want_deviation)?;
                max_dist = max_dist.max(dist);
                // (Note, dMaxDev is 0 if ptr is Null.)
                max_dev = max_dev.max(dev.unwrap_or(0.0));
            }
        }
    }

    let set_outputs = |max_dist: f64, max_dev: f64| -> (f64, Option<f64>) {
        // Set these anyway, could be useful to the caller.
        if want_deviation {
            (max_dist, Some(max_dev))
        } else {
            (
                crate::geom::vector3d::sqrt(max_dist * max_dist + max_dev * max_dev),
                None,
            )
        }
    };

    // when no sample points projected to the surface
    if params.is_empty() {
        return Err(SolidError::topology(OP, TopologyFailure::NoSampleOnSurface));
    }

    // when just 1 sample point projected to the surface
    if params.len() == 1 {
        // create and use a degenerate curve as the UVTrimCurve
        let first = *points
            .first()
            .ok_or_else(|| null("brute force: no point"))?;
        let degen = BSplineCurve::create_degenerate_curve(2, first)?;
        fail.create_path_type = CreateUvTrimCurvePathType::PointDropDegenCurveRecovery;
        fail.brep = brep_handle(b, eu)?;

        // clean up Surface Cache side-effect of attaching 2nd UVTrimCurve
        if !uv_trim_at_start && uv_trim_curve(b, eu)?.0.is_some() {
            delete_uv_trim_curve(b, eu)?;
        }

        // successfully constructed a UVTrimCurve
        let (d, dv) = set_outputs(max_dist, max_dev);
        return Ok(CreatedUvTrimCurve {
            curve: Curve::from(degen),
            max_dist_to_surf: d,
            max_deviation: dv,
        });
    }

    // else have several sample points - construct UVTrimCurve to interpolate sample
    // points
    fail.create_path_type = CreateUvTrimCurvePathType::PointDropDegenCurveRecovery;
    fail.brep = brep_handle(b, eu)?;

    // of degree 3, or as high as the points carry: degree p needs p + 1 points, and two
    // give the line through them at their parameters (WR-16922: upstream fits a cubic
    // with two or three control points, which no reader accepts)
    let mut new_curve = if let [_, _] = points.as_slice() {
        BSplineCurve::create_canonical(&CanonicalData {
            dim: 3,
            degree: 1,
            control_points: &points,
            form: BSplineCurveForm::Unspecified,
            knot_multiplicities: &[2, 2],
            knots: &params,
            knot_type: KnotType::Unspecified,
            weights: None,
            trim: None,
        })?
    } else {
        BSplineCurve::interpolate_points(
            &points,
            Some(&params),
            (points.len() - 1).min(3), // in : degree
            None,
            None,
            false,
            ParamMethod::ChordLength,
        )?
    };
    new_curve.convert_to_2d()?;

    // Keep the lift on the edge's parameters until the body-level seam edit can split real
    // boundary edges and replace internal cuts. Wrapping individual samples here would fit
    // across the other side of the surface again; returning one selected piece would lose
    // the rest of the edge. Import assembly completes the topology once all lifts are known.

    // clean up Surface Cache side-effect of attaching 2nd UVTrimCurve
    if !uv_trim_at_start && uv_trim_curve(b, eu)?.0.is_some() {
        delete_uv_trim_curve(b, eu)?;
    }

    // successfully constructed a UVTrimCurve
    let (d, dv) = set_outputs(max_dist, max_dev);
    Ok(CreatedUvTrimCurve {
        curve: Curve::from(new_curve),
        max_dist_to_surf: d,
        max_deviation: dv,
    })
}

// ---- GetOrCreateUVTrimCurve -------------------------------------------------------------

/// The outputs of [`get_or_create_uv_trim_curve`].
#[derive(Debug, Clone)]
pub struct UvTrimCurveFetch {
    /// The returned status: `Ok` when the curve is newly built or a well made existing
    /// one; the failing status when `CreateUVTrimCurve` failed (no curve attached) or
    /// the existing curve's record holds one (the curve is attached).
    pub status: std::result::Result<(), SolidError>,
    /// `*pdOptDistToSurf`: the new curve's `MaxDist(DropPt, 3dCurvePt)`; for an old
    /// curve the largest edge/face gap when it is cached, else `-1`.
    pub dist_to_surf: f64,
    /// `*pdOptDeviation`: the new curve's deviation; `-1` for an old curve.
    pub deviation: f64,
}

/// `GetOrCreateUVTrimCurve`: the UV trim curve of the edge use (or its mate), built and
/// attached first when there is none (and `uv_space_ok`). Afterwards the curve is
/// [`uv_trim_curve`]. With `want_dist` / `want_deviation` the outputs are set as
/// upstream's `pdOptDistToSurf` / `pdOptDeviation` (`-1` when not built).
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id; [`SolidError::InvalidInput`] where
/// upstream dereferences null; [`SolidError::Unported`] from `CreateUVTrimCurve`. Other
/// failures are in [`UvTrimCurveFetch::status`].
pub fn get_or_create_uv_trim_curve(
    k: &Kernel,
    b: &mut Brep,
    eu: EdgeuseId,
    want_dist: bool,
    want_deviation: bool,
    uv_space_ok: bool,
) -> Result<UvTrimCurveFetch> {
    // low work - UVTrimCurve already exists
    if let Some(out) = existing_uv_trim_curve(b, eu, want_dist)? {
        return Ok(out);
    }

    // init outputs
    let mut out = UvTrimCurveFetch {
        status: Ok(()),
        dist_to_surf: -1.0,
        deviation: -1.0,
    };

    // no work - no UVTrimCurve and not allowed to build one for fear of DropCurve
    // failure during healing - return NULL
    if !uv_space_ok {
        return Ok(out);
    }

    // arrive here to build UVTrimCurve: create a new UVTrimCurve: err return value =
    // CreateUVTrimCurve err return value
    let created = match create_uv_trim_curve(k, b, eu, want_deviation, None) {
        Ok(c) => c,
        Err(
            e @ (SolidError::Unported { .. }
            | SolidError::Cancelled { .. }
            | SolidError::OutOfFuel { .. }
            | SolidError::InvalidInput { .. }
            | SolidError::PortInvariant { .. }
            | SolidError::NotFound { .. }),
        ) => return Err(e),
        Err(e) => {
            // the failing status
            out.status = Err(e);
            return Ok(out);
        }
    };
    // Not upstream (tangency-labs/solidcore#3399): in a cover test that grows no tolerance, or
    // on a loose edge, a trim that would raise its edge is fitted again, tighter
    // ([`refit_raising_trim`]).
    let created = refit_raising_trim(k, b, eu, want_deviation, created)?;
    // Not upstream (T-5017, T-5010): a trim the body check would refuse for its micro-spans
    // is refitted compact ([`compact_refused_trim`]).
    let created = compact_refused_trim(k, b, eu, created)?;

    // Save max edge to projected TrimCurve distances. If one is Null and the other is
    // non-Null, return the whole distance in the non-Null one. (If pdOptDistToSurf is
    // non-Null and pdOptDeviation is Null, CreateUVTrimCurve takes care of that.)
    if want_dist {
        out.dist_to_surf = created.max_dist_to_surf;
        if let Some(d) = created.max_deviation {
            out.deviation = d;
        }
    } else if let Some(d) = created.max_deviation {
        out.deviation = crate::geom::vector3d::sqrt(
            created.max_dist_to_surf * created.max_dist_to_surf + d * d,
        );
    }

    // Fix duplicate UVTrimCurve Problem: in the process of creating a UV trim curve a
    // trimmed surface cache will be retrieved or created for the face's surface to which
    // this Edgeuse is attached. Constructing this trimmmed surface cache may create and
    // attach another UVTrimCurve to this edgeuse rendering our new one redundant.
    //
    // A call to SetUVTrimCurve will delete the duplicate UVTrimCurve (pass a copy of
    // DropCurveFail when it exists)
    let mut target_fail = drop_curve_fail(b, eu)?.0.map(|old| {
        let mut copy = DropCurveFail::default();
        copy.assign(old);
        copy
    });
    // Not upstream (#18162): the edge tolerance follows the trim's proved distance from the
    // edge curve, not only the drop's reported error, whose fit part is the fit tolerance (the
    // edge's own tolerance) and would raise the edge from its own tolerance on every refit.
    //
    // Not upstream (#21105): in a validate-only pass (`Kernel::with_held_trim_raise`, the
    // pass's `bValidateOnly`) the trim raises nothing, as `SetUVTrimCurve` raises nothing on
    // a B-rep marked validate-only; the raise distance is then not wanted, and not proved.
    let raise_by = if k.caches.hold_trim_raise.get() || b.validate_only() {
        0.0
    } else {
        trim_raise_distance(k, b, eu, &created.curve, created.max_dist_to_surf)?
    };
    set_uv_trim_curve(
        b,
        eu,
        UvTrimCurveArg::New(Box::new(created.curve)),
        raise_by,
        true, // TRUE = delete existing UVTrimCurve
        target_fail.as_mut(),
    )?;
    Ok(out)
}

/// Not upstream (T-5017, T-5010): the share of a trim's domain under which its refit
/// ([`compact_refused_trim`]) keeps no span.
const COMPACT_SPAN_SHARE: f64 = 1e-3;

/// Not upstream (T-5017, T-5010): `created`, the new trim of `eu`, or the same trim refitted
/// compact when the body check would refuse it and the refit passes. A drop fits one cubic per
/// pair of the edge curve's sample parameters, and where the edge curve is a trace (an
/// intersection's marched pieces, written one Hermite piece per trace step) those parameters
/// run in steps of `1e-7` to `5e-5`: the drop's spans there have control legs of `1e-6` and
/// less with small turns, which the check reads as a radius of curvature under its floor or
/// as coincident control points (`SmBSplineCurve` tests 13 and 15), though the trim is smooth.
/// Every trim made where an edge has none comes through here (a trim lost when its edge's curve
/// is set again, `brep.edge_set_curve`, is dropped again through here too).
///
/// The drop's runs under the floor are first collapsed as they are, with no fit
/// ([`crate::intersect::trace_refit::collapse_trace`]: each run becomes one C0 joint, the rest of
/// the drop unchanged), and that trim is kept where it is within the room and the check passes
/// it. Otherwise the refit is the kernel's one compact refit of traced curves
/// ([`crate::intersect::trace_refit::refit_trace`]): the trim as its one member on the face's
/// surface, no span under [`COMPACT_SPAN_SHARE`] of its domain, within the room the edge's
/// tolerance leaves above the drop's distance (`tol / 2 - d`: `SetUVTrimCurve` raises a
/// tolerance below twice the distance, so the refit trim raises nothing the drop did not).
/// The refit is certified in 3D through the surface's partials, on the edge's own parameter,
/// so the trim's distance from the edge curve is at most `d` plus its bound.
///
/// Only a drop with a span under the floor is checked here, on that trim alone (never the
/// body). `created` is kept as it is where it has no such span, where the check passes it
/// (every other trim is unchanged to the bit), where the drop leaves no room under the
/// tolerance, where the refit does not take the trim (`refit_trace`'s `None`) and where the
/// refit is refused by the check as well: no trim is refused here that was not before.
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id; the unported and cancelled statuses of the
/// check and the refit.
fn compact_refused_trim(
    k: &Kernel,
    b: &Brep,
    eu: EdgeuseId,
    created: CreatedUvTrimCurve,
) -> Result<CreatedUvTrimCurve> {
    use crate::geom::assert_array::ObjectKey;
    use crate::intersect::trace_refit::{collapse_trace, refit_trace, TraceMember};
    let CurveKind::BSpline(dense) = created.curve.kind() else {
        return Ok(created);
    };
    let Some(e) = edge(b, eu)? else {
        return Ok(created);
    };
    let room = 0.5 * b.edge(e)?.tolerance - created.max_dist_to_surf;
    if !(room.is_finite() && room > 0.0) {
        return Ok(created);
    }
    let Some(fu) = faceuse(b, eu)? else {
        return Ok(created);
    };
    let Some(f) = faceuse_face(b, fu)? else {
        return Ok(created);
    };
    let Some(surface) = b.face(f)?.surface.as_ref() else {
        return Ok(created);
    };
    let passes = |c: &BSplineCurve| -> Result<bool> {
        Ok(
            ignored(c.assert_valid_on(k, None, true, ObjectKey(0), Some(surface)))?
                .unwrap_or(false),
        )
    };
    let domain = created.curve.natural_interval();
    let floor = COMPACT_SPAN_SHARE * (domain.max() - domain.min());
    if !(floor.is_finite() && floor > 0.0) {
        return Ok(created);
    }
    // only a drop with a span under the floor is checked here: the refit changes nothing
    // else, and every other trim is left to the body check as before
    let (knots, _) = dense.knots(None)?;
    if !knots
        .iter()
        .zip(knots.iter().skip(1))
        .any(|(a, b)| b - a < floor)
    {
        return Ok(created);
    }
    if ignored(dense.assert_valid_on(k, None, true, ObjectKey(0), Some(surface)))?.unwrap_or(true) {
        return Ok(created);
    }
    let members = [TraceMember::OnSurface(&created.curve, surface)];
    // the drop's runs under the floor collapsed as they are first: where they are all the
    // check refuses, the drop's shape is kept everywhere else
    if let Some(c) = ignored(collapse_trace(k, &members, room, floor))?.flatten() {
        if let (Some(curve), Some(&bound)) = (c.curves.first(), c.bounds.first()) {
            if let CurveKind::BSpline(collapsed) = curve.kind() {
                if bound.is_finite() && bound <= room && passes(collapsed)? {
                    return Ok(CreatedUvTrimCurve {
                        curve: curve.clone(),
                        max_dist_to_surf: created.max_dist_to_surf + bound,
                        max_deviation: created.max_deviation,
                    });
                }
            }
        }
    }
    let Some(fit) = ignored(refit_trace(k, &members, room, floor))?.flatten() else {
        return Ok(created);
    };
    let (Some(curve), Some(&bound)) = (fit.curves.into_iter().next(), fit.bounds.first()) else {
        return Ok(created);
    };
    let CurveKind::BSpline(compact) = curve.kind() else {
        return Ok(created);
    };
    if !bound.is_finite() || bound > room || !passes(compact)? {
        return Ok(created);
    }
    Ok(CreatedUvTrimCurve {
        curve,
        max_dist_to_surf: created.max_dist_to_surf + bound,
        max_deviation: created.max_deviation,
    })
}

/// Not upstream (tangency-labs/solidcore#3399): `created`, the new trim of `eu`, or the same
/// trim fitted again at [`REFIT_SHARE`] of the fit tolerance where the raise it gives its edge
/// ([`trim_raise_distance`]) is within [`REFIT_GAIN`] of `created`'s, when `created` lies far
/// enough from the edge to raise its tolerance (`SetUVTrimCurve` raises a tolerance below
/// twice the distance). The drop's fit error (up to the fit tolerance, the edge's own) is part
/// of that distance, and the edge is raised to cover the trim, not the curve it was fitted
/// from: a line dropped onto a cylinder at 4e-5 gave a trim 2.7e-5 from the line where the
/// line is 2.5e-5 from the cylinder, and raised the edge and its two vertices to 5.4e-5
/// instead of 5.0e-5.
///
/// It runs while a boolean's cleanup tests two faces for a cover that grows no tolerance
/// (`Caches::refit_raising_trims`), and while a boolean runs on an edge whose tolerance is
/// above [`LOOSE_EDGE`] (`Caches::refit_loose_trims`; tangency-labs/solidcraft#26422): a
/// trim built outside a boolean (a read, a transform, an offset) is fitted once, as before.
/// Fitted at the edge's own tolerance, a trim lies up to that tolerance from the edge, and
/// `SetUVTrimCurve` raises the edge to twice its distance: each further trim of a loose edge,
/// fitted at the raised tolerance, raised it again. In a union over a 5.6e-3 wide rounding of
/// an imported part the edge along the rounding went from 2.1e-3 to 1.14e-2 in three refits,
/// the rounding's two long edges then within tolerance of each other, and the check refused
/// the result (`SmFace` test 34). Refit tighter, the edge is raised once, to cover what the
/// curve needs. An edge at about the zone tolerance keeps its first fit, as before: refit
/// there too, a fillet corner on a sphere's rim and a round's end cap failed to build.
///
/// A validate-only pass raises nothing (`Kernel::with_held_trim_raise`, `bValidateOnly`), so
/// it fits once. The refit leaves the edge and its vertices at the tolerances they had (a drop
/// at a larger tolerance raises them); the caller raises them for the trim kept. A refit that
/// trims the edge (its drop does not take the edge's start, as on a 0.08 loose edge starting
/// past its patch's side) is refused, and the edge's interval and its other trims, which the
/// drop trims with it, put back.
///
/// # Errors
///
/// Those of [`fit_tolerance`] and [`trim_raise_distance`]; the hard statuses of
/// [`create_uv_trim_curve`].
fn refit_raising_trim(
    k: &Kernel,
    b: &mut Brep,
    eu: EdgeuseId,
    want_deviation: bool,
    created: CreatedUvTrimCurve,
) -> Result<CreatedUvTrimCurve> {
    if k.caches.hold_trim_raise.get() || b.validate_only() {
        return Ok(created);
    }
    let Some(e) = edge(b, eu)? else {
        return Ok(created);
    };
    let loose = k.caches.refit_loose_trims.get() && b.edge(e)?.tolerance > LOOSE_EDGE;
    if !k.caches.refit_raising_trims.get() && !loose {
        return Ok(created);
    }
    if b.edge(e)?.tolerance >= 2.0 * created.max_dist_to_surf {
        return Ok(created);
    }
    let fit = zone_tol3d(k, REFIT_SHARE * fit_tolerance(k, b, e)?);
    let tight = fitted_trim_edge_kept(k, b, eu, want_deviation, fit)?;
    let Some(tight) = tight else {
        return Ok(created);
    };
    // (each judged by the raise it would give, [`trim_raise_distance`], not by its sampled
    // distance alone: a proved bound past twice that distance raises to the bound)
    let first = trim_raise_distance(k, b, eu, &created.curve, created.max_dist_to_surf)?;
    let refit = trim_raise_distance(k, b, eu, &tight.curve, tight.max_dist_to_surf)?;
    Ok(if refit <= REFIT_GAIN * first {
        tight
    } else {
        created
    })
}

/// Not upstream: a trim of `eu` fitted at `fit`, returned and not attached, with the edge as it was
/// before: its tolerance and its vertices' (a drop at a larger tolerance raises them), its interval
/// and the trims of its uses. `None` where no trim is made, or where the drop does not take the
/// edge's start and trims the edge, and its other trims, to the pieces it takes.
///
/// # Errors
///
/// The hard statuses of [`create_uv_trim_curve`]; the edge is put back before they are returned.
fn fitted_trim_edge_kept(
    k: &Kernel,
    b: &mut Brep,
    eu: EdgeuseId,
    want_deviation: bool,
    fit: f64,
) -> Result<Option<CreatedUvTrimCurve>> {
    let Some(e) = edge(b, eu)? else {
        return Ok(None);
    };
    let (v0, v1) = crate::topology::edge::start_end_vertices(b, e)?;
    let mut held = Vec::new();
    for v in [v0, v1].into_iter().flatten() {
        held.push((v, b.vertex(v)?.tolerance));
    }
    let edge_tol = b.edge(e)?.tolerance;
    let interval = crate::topology::edge::interval(b, e)?;
    // the uses' trims as they are: a drop that shortens the edge trims them too
    // (`trim_other_uv_curves`), and they are put back with the edge's interval
    let mut trims = Vec::new();
    for x in crate::topology::edge::edgeuses(b, e, None, None)? {
        if let Some(c) = b.edgeuse(x)?.uv_trim_curve.as_ref() {
            // (an exact copy: a clone has no owner, and is not the use's once it is put back)
            trims.push((x, c.snapshot_copy()?));
        }
    }
    let made = create_uv_trim_curve_fitted(k, b, eu, want_deviation, None, Some(fit));
    crate::topology::edge::set_tolerance(b, e, edge_tol, false, false)?;
    for (v, t) in held {
        crate::topology::vertex::set_tolerance(b, v, t, false, false)?;
    }
    // (such a trim is not for the whole edge, so it is refused)
    if crate::topology::edge::interval(b, e)? != interval {
        crate::topology::edge::set_interval(b, e, &interval)?;
        for (x, c) in trims {
            b.edgeuse_mut(x)?.uv_trim_curve = Some(c);
        }
        ignored(made)?;
        return Ok(None);
    }
    ignored(made)
}

/// Not upstream (tangency-labs/solidcraft#42935): the largest distance between the edge curve
/// `curve` over `ivl` and the image of `trim` on `surface` at the start, the middle and the end. It
/// is what a body written out as data is held to: a trim there has its edge's parameter. The trim is
/// read at the edge's own parameter, its ends where it stops short of them, as it is written out
/// (`curve::from_parameters::record_trim`); a trim on another interval altogether (an end more than
/// a quarter of `ivl` from the edge's, as the unit interval of an edge far off its face) at the same
/// share of its own.
fn written_trim_gap(
    k: &Kernel,
    surface: &Surface,
    curve: &Curve,
    trim: &Curve,
    ivl: &Extent1d,
) -> Result<f64> {
    let own = trim.natural_interval();
    let near = |x: f64, t: f64| (x - t).abs() < 0.25 * ivl.length();
    let on_edge = near(own.min(), ivl.min()) && near(own.max(), ivl.max());
    let mut most = 0.0_f64;
    for share in [0.0, 0.5, 1.0] {
        let t = if on_edge {
            own.clamp_value(ivl.evaluate(share))
        } else {
            own.evaluate(share)
        };
        let w = trim.evaluate_point(k, t)?;
        let p = surface.evaluate_point(k, Point2::new(w.x, w.y))?;
        let gap = (curve.evaluate_point(k, ivl.evaluate(share))? - p).length();
        if !gap.is_finite() {
            return Ok(f64::INFINITY);
        }
        most = most.max(gap);
    }
    Ok(most)
}

/// Not upstream (tangency-labs/solidcraft#42935): fits the trim `eu` holds again where its image
/// has slipped along its edge, and says whether it did.
///
/// The kernel asks of a trim that its image lies on its edge, not that the two are at the same
/// place at the same parameter. A body written out as data asks for both, within twice the zone
/// tolerance of the edge (the largest of its own, the B-rep's and its faces'). A cut between two
/// turned parts 2e-5 apart kept a trim that was 1.65e-4 from its edge at equal parameters, where
/// 8e-5 is allowed: the body was right, and Check Body refused it.
///
/// Only a trim past that limit ([`written_trim_gap`]) is touched. Its replacement is fitted at an
/// eighth of the zone, then at [`REFIT_SHARE`] of it, and is taken only when
///
/// - it lies on the same turn of a closed surface as the old trim, at both ends and the middle, so
///   a use of a seam stays on its side;
/// - its own check passes on the surface;
/// - its distance from the edge at equal parameters is proved within the zone
///   ([`trim_same_parameter_deviation_bound`]); one that nothing encloses is not taken.
///
/// A replacement that ends where the old trim ends is tried first: the loop then closes in the
/// surface's parameters as it did. Where none is taken the old trim stays. The edge, its
/// tolerance and its vertices do not change.
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id; those of the evaluations and of
/// [`create_uv_trim_curve`]. The body is as it was before the call then.
pub(crate) fn refit_slipped_trim(k: &Kernel, b: &mut Brep, eu: EdgeuseId) -> Result<bool> {
    let (zone, ivl) = {
        let Some(old) = b.edgeuse(eu)?.uv_trim_curve.as_ref() else {
            return Ok(false);
        };
        let Some((e, surface)) = trim_pair_surface_ref(b, eu)? else {
            return Ok(false);
        };
        let rec = b.edge(e)?;
        let Some(curve) = rec.curve.as_ref() else {
            return Ok(false);
        };
        let mut zone = rec.tolerance.max(b.tolerance());
        for f in crate::topology::edge::faces(b, e, None)? {
            let t = crate::topology::face::p2::tolerance(b, f)?;
            if t.is_finite() {
                zone = zone.max(t);
            }
        }
        if !(zone.is_finite() && zone > 0.0) {
            return Ok(false);
        }
        if written_trim_gap(k, surface, curve, old, &rec.interval)? <= 2.0 * zone {
            return Ok(false);
        }
        (zone, rec.interval)
    };
    for fit in [zone / 8.0, REFIT_SHARE * zone] {
        let made = k.with_held_trim_raise_ref(|k| fitted_trim_edge_kept(k, b, eu, false, fit))?;
        let Some(made) = made else {
            continue;
        };
        if let Some(trim) = unslipped_trim(k, b, eu, &made.curve, &ivl, fit, zone)? {
            set_uv_trim_curve(b, eu, UvTrimCurveArg::New(Box::new(trim)), 0.0, true, None)?;
            return Ok(true);
        }
    }
    Ok(false)
}

/// Not upstream: `made`, a trim of `eu` fitted at `fit`, as it may replace the trim `eu` holds
/// ([`refit_slipped_trim`]): on the old trim's turn, checked, and within `zone` of the edge at
/// equal parameters. `None` where it may not.
fn unslipped_trim(
    k: &Kernel,
    b: &Brep,
    eu: EdgeuseId,
    made: &Curve,
    ivl: &Extent1d,
    fit: f64,
    zone: f64,
) -> Result<Option<Curve>> {
    use crate::geom::assert_array::ObjectKey;
    use crate::nurbs::math::NOW;
    let Some(old) = b.edgeuse(eu)?.uv_trim_curve.as_ref() else {
        return Ok(None);
    };
    let Some((e, surface)) = trim_pair_surface(b, eu)? else {
        return Ok(None);
    };
    let Some(curve) = b.edge(e)?.curve.as_ref() else {
        return Ok(None);
    };
    let Some(turn) = turn_onto(k, &surface, old, made)? else {
        return Ok(None);
    };
    let domain = surface.natural_uv_domain_with_nurb(k)?;
    let sides = [domain.u_interval(), domain.v_interval()];
    let base = b_spline_part(made)?;
    let cpts = base.control_points()?;
    let rational = cpts.iter().any(|c| c.w != NOW);
    let mut points: Vec<TrimPoint> = Vec::new();
    for c in cpts {
        let w = if c.w == NOW { 1.0 } else { c.w };
        let at = [
            onto_side(c.x / w + turn[0], &sides[0]),
            onto_side(c.y / w + turn[1], &sides[1]),
        ];
        points.push((at, w));
    }
    // the replacement with the old trim's ends, then with its own
    let own = old.natural_interval();
    let (first, last) = (
        old.evaluate_point(k, own.min())?,
        old.evaluate_point(k, own.max())?,
    );
    let mut pinned = points.clone();
    if let Some(p) = pinned.first_mut() {
        p.0 = [first.x, first.y];
    }
    if let Some(p) = pinned.last_mut() {
        p.0 = [last.x, last.y];
    }
    for net in [&pinned, &points] {
        let trim = with_control_points(&base, net, rational)?;
        let valid = ignored(trim.assert_valid_on(k, None, true, ObjectKey(0), Some(&surface)))?;
        if !valid.unwrap_or(false) {
            continue;
        }
        let trim = Curve::from(trim);
        if written_trim_gap(k, &surface, curve, &trim, ivl)? > zone {
            continue;
        }
        let bound = trim_same_parameter_deviation_bound(k, b, eu, &trim, fit, [zone, zone], None)?;
        if bound.is_some_and(|bound| bound <= zone) {
            return Ok(Some(trim));
        }
    }
    Ok(None)
}

/// Not upstream: the whole periods of a closed `surface` that take `made` onto the turn `old` lies
/// on, in `u` and `v`. `None` where the start, the middle and the end do not agree on them: the two
/// trims then run differently round the surface.
fn turn_onto(k: &Kernel, surface: &Surface, old: &Curve, made: &Curve) -> Result<Option<[f64; 2]>> {
    let domain = surface.natural_uv_domain_with_nurb(k)?;
    let period = |param, length: f64| -> Result<Option<f64>> {
        let closed = surface.is_closed(k, &domain, param, None, false)?.0;
        Ok((closed && length > 0.0).then_some(length))
    };
    let periods = [
        period(SurfParamType::U, domain.u_interval().length())?,
        period(SurfParamType::V, domain.v_interval().length())?,
    ];
    let (from, to) = (made.natural_interval(), old.natural_interval());
    let mut turn: Option<[f64; 2]> = None;
    for share in [0.5, 0.0, 1.0] {
        let p = made.evaluate_point(k, from.evaluate(share))?;
        let q = old.evaluate_point(k, to.evaluate(share))?;
        let whole = |period: Option<f64>, apart: f64| {
            period.map_or(0.0, |period| (apart / period).round() * period)
        };
        let here = [whole(periods[0], q.x - p.x), whole(periods[1], q.y - p.y)];
        match turn {
            None => turn = Some(here),
            Some(turn) if turn == here => {}
            Some(_) => return Ok(None),
        }
    }
    Ok(turn)
}

/// Not upstream: `x`, or the end of `side` it lies past by no more than the rounding of a whole
/// period added to it.
fn onto_side(x: f64, side: &Extent1d) -> f64 {
    let rounding = 1e-9 * (1.0 + side.length().abs());
    if side.contains_value(x, rounding) {
        x.max(side.min()).min(side.max())
    } else {
        x
    }
}

/// Not upstream: the knots an edge's curve may have before the proof of a new trim's distance from
/// it ([`trim_raise_distance`]) is held to a budget of pieces.
const LONG_EDGE_KNOTS: usize = 4_096;

/// Not upstream: the knots an edge may have before its trims are sampled, not proved, where a
/// file's import sews a part that [`has_very_long_edges`]. The import cuts a long edge where
/// others end on it, so its pieces are shorter than [`LONG_EDGE_KNOTS`], and there are many.
const SEWN_EDGE_KNOTS: usize = 256;

/// Not upstream: the knots the edges longer than [`SEWN_EDGE_KNOTS`] may have between them before
/// a part [`has_very_long_edges`].
const SEWN_PART_KNOTS: usize = 16_384;

/// Not upstream: how many knots edge `e`'s curve has, 0 for one that is no B-spline.
fn edge_knots(b: &Brep, e: EdgeId) -> Result<usize> {
    let Some(CurveKind::BSpline(rail)) = b.edge(e)?.curve.as_ref().map(Curve::kind) else {
        return Ok(0);
    };
    Ok(rail.gw_nurb().map_or(0, |net| net.knots().len()))
}

/// Not upstream (tangency-labs/solidcraft#37409): whether `b` has an edge of more than 4,096 knots,
/// or edges of more than 256 with more than 16,384 between them: proving how far each of their
/// trims lies from them, each time a sewing asks, takes most of the time a file takes to open.
///
/// # Errors
///
/// A dangling edge id.
pub fn has_very_long_edges(b: &Brep) -> Result<bool> {
    let knots: Vec<usize> = b
        .edge_list()
        .iter()
        .map(|&e| edge_knots(b, e))
        .collect::<Result<_>>()?;
    Ok(are_very_long(&knots))
}

/// Not upstream: [`has_very_long_edges`] of edges with these many knots.
fn are_very_long(knots: &[usize]) -> bool {
    let long = knots.iter().filter(|&&n| n > SEWN_EDGE_KNOTS);
    knots.iter().any(|&n| n > LONG_EDGE_KNOTS)
        || long.fold(0_usize, |sum, &n| sum.saturating_add(n)) > SEWN_PART_KNOTS
}

/// Not upstream (#18162, #18009): the distance `SetUVTrimCurve` raises an edge's tolerance to
/// cover (to twice it) for the new trim `trim` of `eu`, given upstream's distance `upstream`
/// (the drop's reported error, or what the caller passes): the trim's proved distance from
/// the edge curve ([`trim_deviation_bound`], `B`) wherever it is enclosed. The drop's error
/// counts its fit tolerance, which is the edge's own tolerance, so upstream raises the edge
/// from its own tolerance on every refit, whatever the trim's real distance; `B` bounds that
/// distance, so the raise covers the trim by proof. Where `B` is not enclosed, or `upstream`
/// raises nothing (the tolerance already covers twice it), `upstream`, as upstream. A trim that
/// is a UV line (`MateEdges`' exact mate between two planes, WR-495) is bounded by
/// [`line_trim_bound`], as the stitch's cover bounds it.
///
/// Where `B` is above twice `upstream`, upstream's raise (to `2 * upstream`) would leave the
/// edge below a trim it is proved to be farther from: a tolerance below the trim's real
/// distance is invalid, one above it only loose. The raise is then to `B` itself (the distance
/// returned is `B / 2`, which `SetUVTrimCurve` doubles): the tightest tolerance the proof
/// gives. It adds no margin for the edge curve's evaluation rounding: the tolerance it leaves
/// is above upstream's, which counts none either, so it uncovers nothing upstream covers. A
/// lowering below upstream's raise is what must not uncover it, hence the rounding check
/// there (`lowered_covers_rounding`). The bound is the whole bisection's wherever it is above half the tolerance (to its
/// piece and depth limits, not stopped at `upstream`), so a loose enclosure is tightened as
/// far as it goes before the edge is raised to it; it is still a proved bound. Where `B` is
/// from `upstream` to twice it, upstream's raise already covers it, and stays.
///
/// A `B` below `upstream` is taken only where the tolerance it leaves still covers the proved
/// distance of every other UV trim of the edge, and the edge curve's proved distance to the
/// surface of every other face of the edge that holds no trim (`other_trims_bound`);
/// otherwise, or where one of them is not enclosed, `upstream`. A trim set without a raise
/// (read from a file, or attached by an operation that does not raise) may be covered by
/// upstream's larger raise only, and a smaller raise must not uncover it. The tolerance left
/// is `2 * B` below `upstream`, `2 * upstream` up to twice it, and `B` past that within the
/// B-rep check's limit: never decreasing in `B`, and at least `B`, up to that limit (past it,
/// `2 * upstream`, below `B`: the unproved fallback below).
///
/// For a straight edge off a plane and a circle parallel to one, `B` is not bisected where a
/// closed form shows `upstream` to be the largest distance itself, up to the rounding of the
/// points (#39019, [`GapEnclosure::keeps_raise`]): `upstream` is the raise. A `B` could lower
/// it by that rounding at most. A circle tilted against its plane by more is bisected.
///
/// Nor is `B` bisected where the trim is sampled as far from the edge curve as `upstream`
/// (`sampled_trim_gap`, #20170) and twice either distance is past the B-rep check's limit:
/// `upstream` is the raise. Only past the record limit (below) is a `B` asked for there.
/// Under that limit, where the trim is seen at samples as far off as `upstream`, up to the
/// rounding of the points, and that rounding is at most half of `upstream` (`trim_seen_as_far`),
/// `B` is bisected only until it is at most twice `upstream` (#43919): from there down to the
/// distance seen, the raise is `upstream`. Pieces farther off than twice `upstream` are cut as
/// before, so a larger `B` is the same one; but the bisection no longer runs out of pieces below a
/// distance the trim is seen at, which left it with the loose bound of those still open and raised
/// the edge to that.
///
/// [`GapEnclosure::keeps_raise`]: crate::query::curve_surface_gap::GapEnclosure::keeps_raise
///
/// If the resulting raise would take a recordable edge past the record limit, keep its zone
/// when it is proved to cover the new trim, rounding, and the other uses of the edge.
///
/// A `B` above twice `upstream` raises the edge only where the B-rep check accepts the
/// tolerance it leaves ([`within_edge_tolerance_limit`]); past that, upstream's raise. A bound
/// that far above upstream's sampled distance is where the enclosure did not converge (a
/// bisection piece at its deepest whose second-order term does not shrink, or a
/// reparametrisation off the correspondence over a short stretch: `topology.brep_local_operation`
/// fc0000, bounds 0.43 and 8.7e-3 for trims 1.2e-6 from their edges by dense samples); raising
/// the edge to it would leave a body the check refuses, the edit refused with it.
///
/// Not covered: where `upstream` raises nothing, `B` is not computed, and an edge whose trim
/// lies farther than its tolerance keeps it (as upstream); bounding every refit trim there
/// is a follow-up. Nor is a trim whose `B` is past the B-rep check's limit: tightening that
/// enclosure is a follow-up.
///
/// # Errors
///
/// Those of [`trim_deviation_bound`].
pub fn trim_raise_distance(
    k: &Kernel,
    b: &mut Brep,
    eu: EdgeuseId,
    trim: &Curve,
    upstream: f64,
) -> Result<f64> {
    // (`SetUVTrimCurve` raises only a tolerance below twice the distance)
    let Some(e) = edge(b, eu)? else {
        return Ok(upstream);
    };
    let tol = b.edge(e)?.tolerance;
    let raises = tol < 2.0 * upstream;
    // (a file import takes upstream's raise, through [`Kernel::with_sampled_trim_raise`])
    if !raises || !k.caches.prove_lazy_trim_raise {
        return Ok(upstream);
    }
    let knots = edge_knots(b, e)?;
    let long = knots > LONG_EDGE_KNOTS;
    // "Certify geometry" off, or a long edge a file's import sews
    // ([`Kernel::with_long_trims_sampled`]): the trim's distance is sampled, not proved
    // ([`sampled_trim_raise_distance`]). Where it is not sampled, it is proved as with the
    // setting on, but for the import, which takes upstream's raise there as it does everywhere
    // else. Neither is a bound: the sewn body's check measures the edge's gaps at samples too.
    let sewn_import = knots > SEWN_EDGE_KNOTS && k.caches.sample_long_trim_raise;
    if sewn_import || k.uncertified() {
        let sampled = sampled_trim_raise_distance(k, b, eu, e, trim, upstream)?;
        if let Some(distance) = sampled.or_else(|| sewn_import.then_some(upstream)) {
            return Ok(distance);
        }
    }
    if let CurveKind::Line(line) = trim.kind() {
        // On this face line_trim_data has no enclosure at any fit. Keep the
        // performed drop's distance without projecting the rail back onto
        // the very same wall just to determine an unused fit tolerance.
        if single_screw_wall_for_fit(k, b, e, eu).is_some()
            && matches!(line_trim_data(b, eu, line), Ok(None))
        {
            return Ok(upstream);
        }
    }
    // A tolerance the healer raised to cover a gap leaves the fit as it was.
    let fit = fit_tolerance(k, b, e)?;
    // A bound above both twice the drop distance and the check's edge tolerance limit
    // falls back to the drop distance, so stop the enclosure there.
    let over = (crate::geom::tol::LARGE_SMALL_SIZE_RATIO * b.tolerance()).max(2.0 * upstream);
    // (T349: where the kernel asks for it, a budget of the bisection's own piece limit closes
    // every piece whose bound is at most the largest gap already evaluated, which no cut could
    // lower the bound below: without one, each piece along the whole trim is cut until its
    // second-order term is a thousandth of the fit tolerance, about a second a trim for a
    // fillet bead's foot. A gap the pieces run out on while still possibly within `enough` is
    // then not enclosed, so `upstream`. An edge of more than [`LONG_EDGE_KNOTS`] has that budget
    // too: it is cut at each of its knots to begin with, and a thread's edge of 8,192 arcs took
    // minutes a trim. Elsewhere the bound is as before, to the last digit.)
    let budget = (long || k.caches.close_trim_proofs_at_largest_gap.get())
        .then_some(crate::query::curve_surface_gap::MAX_PIECES);
    // A straight edge off its plane, or a circle parallel to it (#39019): the largest distance
    // is known without a bisection. Where it is upstream's distance up to rounding, there is
    // nothing to lower the raise to, and no bound is worked out. That holds whatever the edge's
    // tolerance: it is below `2 * upstream` here, and where it is at least twice the gap (the
    // edge's other flat face raised it), every bound leaves it between the two, which rounding
    // alone tells apart.
    let known = closed_trim_gap(k, b, eu, trim)?.filter(|gap| gap.keeps_raise(upstream));
    // (#20170: where twice `upstream` is at the B-rep check's edge tolerance limit or past it, no
    // bound raises the edge further, and one below `upstream` is all that could change the raise.
    // Where the trim is seen as far from the curve as `upstream`, up to what the bisection
    // resolves, and so far that a raise to it is past the limit too, there is none to find. A
    // sample, no proof: it only keeps upstream's raise)
    let seen = known.is_none()
        && !within_edge_tolerance_limit(b, 2.0 * upstream)
        && match sampled_trim_gap(k, b, eu, trim) {
            Err(err) if err.is_cancelled() => return Err(err),
            Ok(Some(gap)) => {
                gap + TRIM_BOUND_FLOOR * fit >= upstream
                    && !within_edge_tolerance_limit(b, 2.0 * gap)
            }
            // (not sampled, or an evaluation not ported: bounded as before)
            Ok(None) | Err(_) => false,
        };
    // (#43919: under that limit, where the trim is seen as far from the curve as `upstream`, no
    // bound lowers the raise either, and all it is asked is whether it is above twice `upstream`:
    // a piece at most that is not cut. A sample, no proof: it only decides how far the bisection
    // goes. What it returns is a bound either way, but where a `budget` runs out before a gap
    // past twice `upstream` is met: nothing is enclosed then, and `upstream` is the raise)
    let twice = known.is_none()
        && within_edge_tolerance_limit(b, 2.0 * upstream)
        && trim_seen_as_far(k, b, eu, trim, upstream)?;
    let enough = if twice { 2.0 * upstream } else { 0.5 * tol };
    let bound_at = |enough| match trim.kind() {
        CurveKind::Line(line) => line_trim_bound(k, b, eu, line, fit, [enough, over]),
        _ => trim_deviation_bound(k, b, eu, trim, fit, [enough, over], budget),
    };
    // Reduce a raise only when the zone it leaves covers the new trim, its rounding,
    // and other trims or untrimmed faces that may rely on the larger zone.
    let covers = |bound, zone| -> Result<bool> {
        Ok(lowered_covers_rounding(b, e, bound, zone)?
            && other_trims_bound(k, b, eu, fit, zone)?.is_some_and(|gap| gap <= zone))
    };

    let bound = if known.is_some() || seen {
        None
    } else {
        bound_at(enough)?
    };
    let distance = match bound.filter(|bound| bound.is_finite()) {
        Some(bound) if bound > 2.0 * upstream && within_edge_tolerance_limit(b, bound) => {
            // SetUVTrimCurve doubles this back to the bound.
            0.5 * bound
        }
        Some(bound) if bound < upstream && covers(bound, tol.max(2.0 * bound))? => bound,
        _ => upstream,
    };
    let record_limit = crate::curve::from_parameters::MAX_TOLERANCE;
    let record_zone_limit = crate::curve::from_parameters::zone_tolerance(record_limit);
    if tol > record_zone_limit || 2.0 * distance <= record_zone_limit {
        return Ok(distance);
    }
    // A readable record can keep its existing zone when the bound fits inside it (none does
    // where the known gap is above it).
    if known.is_some_and(|gap| gap.least > tol) {
        return Ok(distance);
    }
    let Some(bound) = bound_at(tol)?.filter(|bound| bound.is_finite() && *bound <= tol) else {
        return Ok(distance);
    };
    Ok(if covers(bound, tol)? { 0.0 } else { distance })
}

/// Not upstream: [`trim_raise_distance`] with "Certify geometry" off ([`Kernel::uncertified`]),
/// where the trim's distance from the edge curve is sampled ([`sampled_trim_gap`]) instead of
/// proved, as the setting decides a blend's net by sampling its definition. The tolerance left
/// covers twice the largest distance seen (`2 s`, the factor the setting takes for a blend's
/// sampled error, #25181, and `keep_trim_covered`'s skip in `topology::face::p2`): MEASURED,
/// not a bound.
///
/// - `s` above `upstream`: upstream's raise (`2 * upstream`) is below `2 s`, so the raise is to
///   `2 s` (the distance returned is `s`, which `SetUVTrimCurve` doubles), where the B-rep
///   check accepts it ([`within_edge_tolerance_limit`]); past that, the proof decides as with
///   the setting on (`None`).
/// - `s` below `upstream`: the raise is lowered to `2 s` where that still covers the edge
///   curve's evaluation rounding past `2 s` ([`lowered_covers_rounding`]) and twice the sampled
///   distance of every other UV trim of the edge and of the curve to every other face that
///   holds no trim ([`sampled_other_trims_gap`]), as the proof lowers it only where the proved
///   distances are covered; otherwise upstream's raise, which covers `2 s`.
/// - A raise past the record limit keeps a recordable edge's zone where `2 s` and the other
///   uses' sampled distances are within it, as the proof keeps it; elsewhere the proof decides
///   (`None`): no edge is taken past the record limit on a sample.
///
/// `None` where the trim is not sampled (an evaluation fails): the caller proves it.
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id; the kernel's unported and cancelled statuses.
fn sampled_trim_raise_distance(
    k: &Kernel,
    b: &Brep,
    eu: EdgeuseId,
    e: EdgeId,
    trim: &Curve,
    upstream: f64,
) -> Result<Option<f64>> {
    let Some((along, ends)) = sampled_trim_gap_parts(k, b, eu, trim)? else {
        return Ok(None);
    };
    // (an image seen on the curve all along, within upstream's distance, but off it at an end
    // by more: the trim and the curve run over the edge's interval at different speeds, or one
    // stops short of the other's end. Twice that end gap would raise the edge by the slip, where
    // the proof, which compares the two through a reparametrisation, may not enclose it and then
    // keeps upstream's raise: the proof decides, as for a trim not sampled)
    if ends > upstream && along <= upstream {
        return Ok(None);
    }
    let seen = along.max(ends);
    let tol = b.edge(e)?.tolerance;
    let need = 2.0 * seen;
    let covers = |zone: f64| -> Result<bool> {
        Ok(lowered_covers_rounding(b, e, need, zone)?
            && sampled_other_trims_gap(k, b, eu)?.is_some_and(|gap| 2.0 * gap <= zone))
    };
    // (but for rounding)
    let doubles = seen < upstream && upstream >= tol * (1.0 - 1e-9);
    let record_limit = crate::curve::from_parameters::MAX_TOLERANCE;
    let record_zone_limit = crate::curve::from_parameters::zone_tolerance(record_limit);
    let distance = if seen > upstream {
        // (a raise the B-rep check refuses, or one that takes a recordable edge past what the
        // record holds, is never taken on a sample: the proof decides, which keeps upstream's
        // raise where it does not enclose the trim, as midway through an offset where a trim
        // already lies on the moved face and its edge's curve does not yet)
        if !within_edge_tolerance_limit(b, need)
            || (tol <= record_zone_limit && need > record_zone_limit)
        {
            return Ok(None);
        }
        seen
    } else if seen < upstream && covers(tol.max(need))? {
        seen
    } else if let Some(zone) = rounded_up_zone(b, e, need, tol)?.filter(|_| doubles) {
        // (the tolerance an import gives an edge off its face is twice its gap, the same as
        // `2 s` but for rounding: upstream's raise would double it, #38238. A smaller raise is
        // taken, as for a stitched blend's edges: left narrower, they were raised by the sewn
        // body's next import, past the tolerance the body has to cover them, #39099)
        if covers(zone)? {
            0.5 * zone
        } else {
            upstream
        }
    } else {
        upstream
    };
    if tol > record_zone_limit || 2.0 * distance <= record_zone_limit {
        return Ok(Some(distance));
    }
    // (kept on the samples where they fit the zone twice over; else the proof decides, which
    // keeps the zone where the trim's bound itself fits it: an edge read from a file with a
    // tolerance between its gap and twice that was raised past what the record holds)
    Ok((need <= tol && covers(tol)?).then_some(0.0))
}

/// Not upstream: [`other_trims_bound`] sampled, for [`sampled_trim_raise_distance`]: the
/// largest [`sampled_trim_gap`] of the UV trims of `eu`'s edge other than the one `eu` and its
/// mate share, and [`sampled_face_gap`] of the edge curve to each other face of the edge whose
/// uses hold no trim; `0` without any; `None` where one is not sampled.
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id; the kernel's unported and cancelled statuses.
fn sampled_other_trims_gap(k: &Kernel, b: &Brep, eu: EdgeuseId) -> Result<Option<f64>> {
    let Some(e) = edge(b, eu)? else {
        return Ok(Some(0.0));
    };
    let pair = [Some(eu), mate(b, eu)?];
    let mut worst = 0.0_f64;
    for &x in &b.edge(e)?.edgeuses {
        if pair.contains(&Some(x)) {
            continue;
        }
        let Some(other) = b.edgeuse(x)?.uv_trim_curve.as_ref() else {
            continue;
        };
        match sampled_trim_gap(k, b, x, other)? {
            Some(gap) => worst = worst.max(gap),
            None => return Ok(None),
        }
    }
    let own = match faceuse(b, eu)? {
        Some(fu) => faceuse_face(b, fu)?,
        None => None,
    };
    let mut faces: Vec<(FaceId, bool)> = Vec::new();
    for &x in &b.edge(e)?.edgeuses {
        let Some(fu) = faceuse(b, x)? else {
            continue;
        };
        let Some(f) = faceuse_face(b, fu)? else {
            continue;
        };
        if Some(f) == own {
            continue;
        }
        let trimmed = b.edgeuse(x)?.uv_trim_curve.is_some();
        match faces.iter_mut().find(|(g, _)| *g == f) {
            Some(slot) => slot.1 |= trimmed,
            None => faces.push((f, trimmed)),
        }
    }
    for (f, _) in faces.into_iter().filter(|(_, trimmed)| !trimmed) {
        match sampled_face_gap(k, b, e, f)? {
            Some(gap) if gap.is_finite() => worst = worst.max(gap),
            _ => return Ok(None),
        }
    }
    Ok(Some(worst))
}

/// How many equal pieces of its edge's interval [`sampled_trim_gap`] samples a trim at, at
/// least.
const TRIM_GAP_SAMPLES: u32 = 32;

/// How many equal pieces of each knot span of the trim, and of a B-spline edge curve,
/// [`sampled_trim_gap`] samples besides: a fitted trim's distance from its curve swings once or
/// twice a span, so a few samples in each see its peaks, which even pieces of the whole
/// interval step past on a trim of many spans.
const TRIM_GAP_SPAN_SAMPLES: u32 = 4;

/// The most parameters [`sampled_trim_gap`] samples at (spans past it are sampled by the even
/// pieces only).
const TRIM_GAP_MAX_SAMPLES: usize = 4096;

/// The most Newton steps [`sampled_trim_gap`] takes toward the edge curve's point nearest each
/// sample.
const TRIM_GAP_STEPS: usize = 6;

/// Not upstream: the largest distance seen from the image of `trim` (a UV trim of `eu`, on its
/// edge's parameter) on the surface of `eu`'s face to `eu`'s edge curve, at the ends of
/// [`TRIM_GAP_SAMPLES`] equal pieces of the edge's interval and of [`TRIM_GAP_SPAN_SAMPLES`]
/// equal pieces of each knot span of the trim and of a B-spline edge curve within it: at each,
/// the least distance from the trim's point to the curve's points that Newton steps from the
/// same parameter reach within the interval (MEASURED, not a bound: at least the true distance
/// at that sample, which each point of the curve bounds from above, and nothing between the
/// samples), and the distance between the trim's image and the curve at the interval's two ends
/// (an image that stops short of an end). For "Certify geometry" off ([`sampled_trim_raise_distance`]
/// and `keep_trim_covered`, `topology::face::p2`), and for [`trim_raise_distance`] to tell that no
/// bound lowers a raise, or how far to bisect ([`trim_seen_as_far`]). `None` without an edge, face,
/// surface or curve, where the trim's interval does not hold the edge's, or where an evaluation fails.
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id; the kernel's unported and cancelled statuses.
pub(crate) fn sampled_trim_gap(
    k: &Kernel,
    b: &Brep,
    eu: EdgeuseId,
    trim: &Curve,
) -> Result<Option<f64>> {
    Ok(sampled_trim_gap_parts(k, b, eu, trim)?.map(|(along, ends)| along.max(ends)))
}

/// Not upstream: whether `trim`, a UV trim of `eu`, is seen ([`sampled_trim_gap`]) at least
/// `distance` from its edge, up to the rounding of the points both are measured between
/// ([`GAP_ROUNDING`] of the largest coordinate of the edge curve's two ends). A sample, no
/// proof. False where the trim is not sampled, or an evaluation is not ported, and where
/// `distance` is within twice that rounding: far from the origin, a trim on its edge would be
/// seen that far off too.
///
/// [`GAP_ROUNDING`]: crate::query::curve_surface_gap::GAP_ROUNDING
///
/// # Errors
///
/// The kernel's cancelled status; [`SolidError::NotFound`] for a dangling id.
fn trim_seen_as_far(
    k: &Kernel,
    b: &Brep,
    eu: EdgeuseId,
    trim: &Curve,
    distance: f64,
) -> Result<bool> {
    use crate::query::curve_surface_gap::GAP_ROUNDING;
    let gap = match sampled_trim_gap(k, b, eu, trim) {
        Ok(Some(gap)) => gap,
        Err(err) if err.is_cancelled() => return Err(err),
        Ok(None) | Err(_) => return Ok(false),
    };
    let Some(e) = edge(b, eu)? else {
        return Ok(false);
    };
    let rec = b.edge(e)?;
    let mut size = 0.0_f64;
    for t in [rec.interval.min(), rec.interval.max()] {
        if let Some(Ok(p)) = rec.curve.as_ref().map(|curve| curve.evaluate_point(k, t)) {
            size = size.max(p.x.abs()).max(p.y.abs()).max(p.z.abs());
        }
    }
    let rounding = GAP_ROUNDING * size;
    Ok(distance >= 2.0 * rounding && gap + rounding >= distance)
}

/// Not upstream: [`sampled_trim_gap`] in its two parts: the largest distance seen along the
/// edge's interval (from the trim's image to the curve's nearest points), and the largest at the
/// interval's two ends (at equal parameters). `None` where [`sampled_trim_gap`] is.
///
/// # Errors
///
/// Those of [`sampled_trim_gap`].
fn sampled_trim_gap_parts(
    k: &Kernel,
    b: &Brep,
    eu: EdgeuseId,
    trim: &Curve,
) -> Result<Option<(f64, f64)>> {
    let (Some(e), Some(fu)) = (edge(b, eu)?, faceuse(b, eu)?) else {
        return Ok(None);
    };
    let Some(f) = faceuse_face(b, fu)? else {
        return Ok(None);
    };
    let rec = b.edge(e)?;
    let (Some(curve), Some(surface)) = (rec.curve.as_ref(), b.face(f)?.surface.as_ref()) else {
        return Ok(None);
    };
    // (evaluated without its owner, as the proof evaluates it: not trimmed to the face)
    let mut surface = surface.clone_for_evaluation()?;
    let _ = surface.set_owner(None::<ObjectRef>);
    let ivl = rec.interval;
    let trim_ivl = trim.natural_interval();
    // (a trim whose interval does not hold the edge's is not sampled, as the proof does not
    // enclose it: clamped to its ends, its samples would not see the curve past them)
    if !(trim_ivl.min() <= ivl.min() && ivl.max() <= trim_ivl.max()) {
        return Ok(None);
    }
    let mut along = 0.0_f64;
    for t in trim_gap_parameters(k, curve, trim, &ivl)? {
        k.check_cancelled(OP)?;
        match sampled_gap_at(k, &surface, curve, trim, &ivl, t) {
            Ok(d) if d.is_finite() => along = along.max(d),
            Err(err) if err.is_unported_or_cancelled() => return Err(err),
            // (a distance not finite, or an evaluation that failed: not sampled)
            Ok(_) | Err(_) => return Ok(None),
        }
    }
    // (and the trim's ends from the curve's, at the same parameters: the samples above see how
    // far the trim's image lies from the curve, not whether it reaches the curve's ends; an image
    // that starts and ends at the curve's ends and stays near it all along passes near every
    // point of it. An image that stops short of an end, as one whose surface does not reach
    // it, is seen there)
    let mut ends = 0.0_f64;
    for t in [ivl.min(), ivl.max()] {
        match same_parameter_gap_at(k, &surface, curve, trim, t) {
            Ok(d) if d.is_finite() => ends = ends.max(d),
            Err(err) if err.is_unported_or_cancelled() => return Err(err),
            Ok(_) | Err(_) => return Ok(None),
        }
    }
    Ok(Some((along, ends)))
}

/// Not upstream: the distance [`sampled_trim_gap`] sees at the parameter `t` of `ivl`: from the
/// trim's point on `surface` to the curve's points that Newton steps from `t` reach.
///
/// # Errors
///
/// Those of the evaluations.
fn sampled_gap_at(
    k: &Kernel,
    surface: &Surface,
    curve: &Curve,
    trim: &Curve,
    ivl: &Extent1d,
    t: f64,
) -> Result<f64> {
    let w = trim.evaluate_point(k, trim.natural_interval().clamp_value(t))?;
    let p = surface.evaluate_point(k, Point2::new(w.x, w.y))?;
    let mut s = t;
    let mut least = f64::INFINITY;
    for _ in 0..TRIM_GAP_STEPS {
        let d = curve.evaluate(k, s, 2, false, false)?;
        let (Some(&c), Some(&c1), Some(&c2)) = (d.first(), d.get(1), d.get(2)) else {
            break;
        };
        let r = c - p;
        least = least.min(r.length());
        let slope = c1.dot(c1) + r.dot(c2);
        if !(slope.is_finite() && slope > 0.0) {
            break;
        }
        let next = ivl.clamp_value(s - r.dot(c1) / slope);
        if !next.is_finite() || next == s {
            break;
        }
        s = next;
    }
    Ok(least)
}

/// Not upstream: the largest distance seen between the image of `trim` on `surface` and `curve`
/// at equal parameters ([`same_parameter_gap_at`]), at the parameters [`sampled_trim_gap`]
/// samples (the ends of equal pieces of `ivl` and of each knot span of the trim and of a
/// B-spline curve within it). MEASURED, not a bound. For "Certify geometry" off:
/// [`trim_same_parameter_deviation_bound`]. `None` where the trim's interval does not hold
/// `ivl`, or where an evaluation fails or a distance is not finite.
///
/// # Errors
///
/// The kernel's unported and cancelled statuses.
fn sampled_same_parameter_gap(
    k: &Kernel,
    surface: &Surface,
    curve: &Curve,
    trim: &Curve,
    ivl: &Extent1d,
) -> Result<Option<f64>> {
    let trim_ivl = trim.natural_interval();
    if !(trim_ivl.min() <= ivl.min() && ivl.max() <= trim_ivl.max()) {
        return Ok(None);
    }
    let mut most = 0.0_f64;
    for t in trim_gap_parameters(k, curve, trim, ivl)? {
        k.check_cancelled(OP)?;
        match same_parameter_gap_at(k, surface, curve, trim, t) {
            Ok(d) if d.is_finite() => most = most.max(d),
            Err(err) if err.is_unported_or_cancelled() => return Err(err),
            Ok(_) | Err(_) => return Ok(None),
        }
    }
    Ok(Some(most))
}

/// Not upstream: the distance between the trim's point on `surface` and the curve's point at the
/// same parameter `t`.
///
/// # Errors
///
/// Those of the evaluations.
fn same_parameter_gap_at(
    k: &Kernel,
    surface: &Surface,
    curve: &Curve,
    trim: &Curve,
    t: f64,
) -> Result<f64> {
    let w = trim.evaluate_point(k, t)?;
    let p = surface.evaluate_point(k, Point2::new(w.x, w.y))?;
    Ok((curve.evaluate_point(k, t)? - p).length())
}

/// Not upstream: whether `trim`, a UV trim of `eu`, is seen farther than `tol` from its edge: at
/// the edge's two ends ([`same_parameter_gap_at`]) or at the ends of [`TRIM_GAP_SAMPLES`] equal
/// pieces of its interval ([`sampled_gap_at`]), stopping at the first. A sample, no proof: it
/// only says which of two proofs to try first (`keep_trim_covered` in `topology::face::p2`), so
/// the per-span samples of [`sampled_trim_gap`] are left out: on a dense net they are most of
/// its cost, paid on every covered trim. False where the trim is not sampled. The kernel's
/// cancel token is polled before each sample, as [`sampled_trim_gap`] polls it.
///
/// # Errors
///
/// The kernel's unported and cancelled statuses (any other error only leaves a point unseen).
pub(crate) fn trim_seen_past(
    k: &Kernel,
    b: &Brep,
    eu: EdgeuseId,
    trim: &Curve,
    tol: f64,
) -> Result<bool> {
    let Some(Some((e, surface))) = ignored(trim_pair_surface(b, eu))? else {
        return Ok(false);
    };
    let Some(rec) = ignored(b.edge(e))? else {
        return Ok(false);
    };
    let Some(curve) = rec.curve.as_ref() else {
        return Ok(false);
    };
    let ivl = &rec.interval;
    let past = |d: Option<f64>| d.is_some_and(|d| d.is_finite() && d > tol);
    for t in [ivl.min(), ivl.max()] {
        if past(ignored(same_parameter_gap_at(k, &surface, curve, trim, t))?) {
            return Ok(true);
        }
    }
    for i in 0..=TRIM_GAP_SAMPLES {
        let t = ivl.evaluate(f64::from(i) / f64::from(TRIM_GAP_SAMPLES));
        k.check_cancelled(OP)?;
        if past(ignored(sampled_gap_at(k, &surface, curve, trim, ivl, t))?) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The parameters of `ivl` [`sampled_trim_gap`] samples at, in order: the ends of
/// [`TRIM_GAP_SAMPLES`] equal pieces, and of [`TRIM_GAP_SPAN_SAMPLES`] equal pieces of each
/// knot span of `trim` and, for a B-spline, of `curve` (up to [`TRIM_GAP_MAX_SAMPLES`]).
///
/// # Errors
///
/// The kernel's unported and cancelled statuses (a curve whose knots are not read otherwise
/// adds none).
fn trim_gap_parameters(
    k: &Kernel,
    curve: &Curve,
    trim: &Curve,
    ivl: &Extent1d,
) -> Result<Vec<f64>> {
    let (lo, hi) = (ivl.min(), ivl.max());
    let mut ts: Vec<f64> = (0..=TRIM_GAP_SAMPLES)
        .map(|i| ivl.evaluate(f64::from(i) / f64::from(TRIM_GAP_SAMPLES)))
        .collect();
    for c in [trim, curve] {
        if !matches!(c.kind(), CurveKind::BSpline(_)) {
            continue;
        }
        let knots = match c.knots(k, None) {
            Ok((knots, _)) => knots,
            Err(err) if err.is_unported_or_cancelled() => return Err(err),
            Err(_) => continue,
        };
        let mut breaks = vec![lo];
        breaks.extend(knots.into_iter().filter(|t| *t > lo && *t < hi));
        breaks.push(hi);
        if ts.len() + breaks.len() * TRIM_GAP_SPAN_SAMPLES as usize > TRIM_GAP_MAX_SAMPLES {
            continue;
        }
        for w in breaks.windows(2) {
            let &[a, b] = w else {
                continue;
            };
            for j in 1..TRIM_GAP_SPAN_SAMPLES {
                ts.push(a + (b - a) * f64::from(j) / f64::from(TRIM_GAP_SPAN_SAMPLES));
            }
            ts.push(b);
        }
    }
    ts.retain(|t| t.is_finite());
    ts.sort_by(f64::total_cmp);
    ts.dedup();
    Ok(ts)
}

/// The two uses of a rational rail on the same live offset screw, as it
/// stands while its offset trims are replaced. Require both uses, the
/// evaluable space curve and the owner tolerance the gap function reads.
/// Other surface evaluators and incomplete topology retain the ordinary
/// fit, including its preparation and error reporting.
fn single_screw_wall_for_fit(k: &Kernel, b: &Brep, e: EdgeId, eu: EdgeuseId) -> Option<()> {
    if k.cancel_token()
        .is_some_and(crate::kernel::CancelToken::requires_work_polls)
    {
        return None;
    }
    let rec = b.edge(e).ok()?;
    let CurveKind::BSpline(rail) = rec.curve.as_ref()?.kind() else {
        return None;
    };
    let span = rec.interval;
    let domain = rail.natural_interval();
    if !(domain.min() <= span.min() && span.min() < span.max() && span.max() <= domain.max()) {
        return None;
    }
    let [a, z] = *rec.edgeuses.as_slice() else {
        return None;
    };
    if (eu != a && eu != z) || a == z {
        return None;
    }
    let face = crate::topology::edgeuse::p1::face(b, eu).ok()??;
    for use_id in [a, z] {
        if edge(b, use_id).ok()?? != e
            || crate::topology::edgeuse::p1::face(b, use_id).ok()?? != face
        {
            return None;
        }
    }
    let face_record = b.face(face).ok()?;
    let surface = face_record.surface.as_ref()?;
    let sweep = surface.procedural_sweep()?.sweep;
    sweep.normal_offset_source()?;
    // A replacement face can hold a surface still owned by the source face.
    // The drop reads the zone recorded for the owner the surface reaches.
    // The fit also reads the current face's zone directly from this B-rep.
    let zone = surface.face_zone_tol_3d().ok()??;
    if surface.owner()? != surface.face().ok()??
        || zone.to_bits() != face_record.tolerance.to_bits()
    {
        return None;
    }
    (!surface.has_trim_cache()).then_some(())
}

/// Not upstream (#18166): whether the tolerance `lowered` covers the proved distance `bound`
/// plus the evaluation rounding of `e`'s curve (`sqrt 3` times the larger
/// [`Curve::point_error_bound`] at its interval's ends, rounded up), as
/// [`trim_raise_distance`] requires of a lowering; `false` without a curve or a bound.
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id.
fn lowered_covers_rounding(b: &Brep, e: EdgeId, bound: f64, lowered: f64) -> Result<bool> {
    Ok(with_curve_rounding(b, e, bound)?.is_some_and(|need| need <= lowered))
}

/// Not upstream (#38238): `need` with the edge curve's evaluation rounding added
/// ([`with_curve_rounding`]), for an edge whose tolerance `tol` is `need` already but for
/// rounding. `None` for any other edge.
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id.
fn rounded_up_zone(b: &Brep, e: EdgeId, need: f64, tol: f64) -> Result<Option<f64>> {
    const SAME: f64 = 1e-9;
    if (tol - need).abs() > SAME * need {
        return Ok(None);
    }
    Ok(with_curve_rounding(b, e, need)?.filter(|zone| *zone <= need * (1.0 + SAME)))
}

/// `bound` plus the evaluation rounding of `e`'s curve, rounded up; `None` without a curve or
/// a bound of it, or where the sum is not finite.
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id.
fn with_curve_rounding(b: &Brep, e: EdgeId, bound: f64) -> Result<Option<f64>> {
    let rec = b.edge(e)?;
    let Some(curve) = rec.curve.as_ref() else {
        return Ok(None);
    };
    let (Some(e0), Some(e1)) = (
        curve.point_error_bound(rec.interval.min()),
        curve.point_error_bound(rec.interval.max()),
    ) else {
        return Ok(None);
    };
    // (each of the sum's two roundings and the product's is at most one `EPSILON` relative:
    // `4 EPSILON` covers them, rounding the total up)
    let need = (bound + e0.max(e1) * 3.0_f64.sqrt()) * (1.0 + 4.0 * f64::EPSILON);
    Ok(need.is_finite().then_some(need))
}

/// Not upstream (#19910): the UV trims of a B-rep's edges as they were before a rigid move
/// ([`trims_before_move`]), for [`cover_moved_trims`].
pub(crate) struct TrimsBeforeMove {
    edges: Vec<EdgeBeforeMove>,
}

impl TrimsBeforeMove {
    /// These trims less those of the edge uses `uses`, which the caller proves apart. The other
    /// trims of the same edges stay.
    pub(crate) fn without(self, uses: &std::collections::BTreeSet<EdgeuseId>) -> Self {
        self.kept(|t| !uses.contains(&t.eu))
    }

    /// The trims of these that are on the edge uses `uses`.
    pub(crate) fn only(self, uses: &std::collections::BTreeSet<EdgeuseId>) -> Self {
        self.kept(|t| uses.contains(&t.eu))
    }

    fn kept(mut self, keep: impl Fn(&TrimBeforeMove) -> bool) -> Self {
        for edge in &mut self.edges {
            edge.trims.retain(&keep);
        }
        self.edges.retain(|edge| !edge.trims.is_empty());
        self
    }
}

/// One edge of [`TrimsBeforeMove`]: its tolerance, a copy of its curve and interval, and its
/// trims.
struct EdgeBeforeMove {
    e: EdgeId,
    tolerance: f64,
    curve: Curve,
    range: [f64; 2],
    trims: Vec<TrimBeforeMove>,
}

/// One UV trim of [`EdgeBeforeMove`]: its edge use, a copy of it and of its face's surface.
struct TrimBeforeMove {
    eu: EdgeuseId,
    trim: Curve,
    surface: Surface,
}

/// Not upstream (#19910): copies of the geometry [`cover_moved_trims`] proves `edges` of `b`
/// covered by before a rigid move: each edge's curve, interval and tolerance, and each UV
/// trim of its uses with its face's surface. `None` where no tolerance is proved
/// ([`Kernel::with_sampled_trim_raise`]: a file import takes upstream's tolerances) or the
/// B-rep only validates (its tolerances do not change).
///
/// # Errors
///
/// The kernel's unported and cancelled statuses (an edge whose copy fails otherwise is not checked).
pub(crate) fn trims_before_move(
    k: &Kernel,
    b: &Brep,
    edges: &[EdgeId],
) -> Result<Option<TrimsBeforeMove>> {
    if !k.caches.prove_lazy_trim_raise || b.validate_only() {
        return Ok(None);
    }
    let mut out = Vec::new();
    for &e in edges {
        // (the check is not upstream: an edge it cannot copy is not checked, as before it; only
        // unported and cancelled work is passed on)
        match edge_before_move(b, e) {
            Ok(Some(edge)) => out.push(edge),
            Err(err) if err.is_unported_or_cancelled() => return Err(err),
            Ok(None) | Err(_) => {}
        }
    }
    Ok(Some(TrimsBeforeMove { edges: out }))
}

/// Not upstream (tangency-labs/solidcraft#34228): copies of every UV trim of `b` with its edge's
/// curve and its face's surface, for [`keep_mirrored_trims`]. As [`trims_before_move`], for a
/// B-rep that only validates too: what is kept here is the trims, not a proof. A trim whose
/// drop left a failure on record is not copied, so that it is made again and judged anew.
///
/// # Errors
///
/// As [`trims_before_move`].
pub(crate) fn trims_before_mirror(b: &Brep, edges: &[EdgeId]) -> Result<TrimsBeforeMove> {
    let mut out = Vec::new();
    for &e in edges {
        // (an edge that cannot be copied has its trims made again)
        match edge_before_move(b, e) {
            Ok(Some(mut edge)) => {
                edge.trims.retain(|t| {
                    b.edgeuse(t.eu).is_ok_and(|r| {
                        r.drop_curve_fail
                            .as_deref()
                            .is_none_or(|f| f.outcome.stop().is_none())
                    })
                });
                out.push(edge);
            }
            Err(err) if err.is_unported_or_cancelled() => return Err(err),
            Ok(None) | Err(_) => {}
        }
    }
    Ok(TrimsBeforeMove { edges: out })
}

/// Not upstream (#34228): gives the edge uses of `b`, whose vertices, curves and surfaces a
/// mirror of matrix `m` has just replaced and whose UV trims it removed, their trims of
/// `before` ([`trims_before_mirror`]) back.
///
/// A mirror keeps every distance, and the mirrored curve and surface keep their parameters, so
/// each trim lies on the mirrored surface as far from the mirrored edge as it lay before.
/// Making it again projects the edge onto the surface once more, for the same curve. That the
/// data after is the image of the data before is checked for each trim and not assumed:
/// [`moved_pair_image_room`] gives how far the curve and the surface lie from the exact
/// image of the old ones, in the same knots and weights. The trim is given back where that
/// room is within [`TRIM_BOUND_FLOOR`] of the edge's tolerance, the part of a tolerance the
/// proofs of a move do not resolve either. Every other edge use is left without a trim, for the
/// caller to make.
///
/// No tolerance changes here: the caller proves the kept trims covered over its whole move
/// ([`cover_moved_trims`]).
///
/// [`moved_pair_image_room`]: crate::query::curve_surface_gap::moved_pair_image_room
///
/// # Errors
///
/// The kernel's unported and cancelled statuses (a trim whose check fails otherwise is not kept).
pub(crate) fn keep_mirrored_trims(
    k: &Kernel,
    b: &mut Brep,
    before: &TrimsBeforeMove,
    m: [[f64; 4]; 4],
) -> Result<()> {
    for edge in &before.edges {
        for t in &edge.trims {
            match mirrored_trim(k, b, edge, t, m) {
                Ok(Some(trim)) => {
                    // (no distance to raise the edge by: status ignored as at every trim set)
                    crate::error::ignore_status(set_uv_trim_curve(
                        b,
                        t.eu,
                        UvTrimCurveArg::New(Box::new(trim)),
                        0.0,
                        true,
                        None,
                    ))?;
                }
                Err(err) if err.is_unported_or_cancelled() => return Err(err),
                Ok(None) | Err(_) => {}
            }
        }
    }
    Ok(())
}

/// The edge uses of `edges` in `b` that have no UV trim, their own or their mate's.
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id.
pub(crate) fn untrimmed_uses(
    b: &Brep,
    edges: &[EdgeId],
) -> Result<std::collections::BTreeSet<EdgeuseId>> {
    let mut out = std::collections::BTreeSet::new();
    for &e in edges {
        for &eu in &b.edge(e)?.edgeuses {
            if uv_trim_curve(b, eu)?.0.is_none() {
                out.insert(eu);
            }
        }
    }
    Ok(out)
}

/// The trim `t` of `edge` where [`keep_mirrored_trims`] keeps it, else `None`.
fn mirrored_trim(
    k: &Kernel,
    b: &Brep,
    edge: &EdgeBeforeMove,
    t: &TrimBeforeMove,
    m: [[f64; 4]; 4],
) -> Result<Option<Curve>> {
    let rec = b.edge(edge.e)?;
    let range = [rec.interval.min(), rec.interval.max()];
    let Some(curve) = rec.curve.as_ref() else {
        return Ok(None);
    };
    if range != edge.range {
        return Ok(None);
    }
    let Some((_, surface)) = trim_pair_surface_ref(b, t.eu)? else {
        return Ok(None);
    };
    let room = crate::query::curve_surface_gap::moved_pair_image_room(
        k,
        (&t.surface, &edge.curve),
        (surface, curve),
        &t.trim,
        range,
        m,
    )?;
    if !room.is_some_and(|room| room <= TRIM_BOUND_FLOOR * edge.tolerance) {
        return Ok(None);
    }
    t.trim.clone_for_evaluation().map(Some)
}

/// [`trims_before_move`] for one edge: `None` without a curve or a trim.
fn edge_before_move(b: &Brep, e: EdgeId) -> Result<Option<EdgeBeforeMove>> {
    let rec = b.edge(e)?;
    let Some(curve) = rec.curve.as_ref() else {
        return Ok(None);
    };
    let mut trims = Vec::new();
    for &eu in &rec.edgeuses {
        let Some(trim) = b.edgeuse(eu)?.uv_trim_curve.as_ref() else {
            continue;
        };
        let Some((_, surface)) = trim_pair_surface(b, eu)? else {
            continue;
        };
        trims.push(TrimBeforeMove {
            eu,
            trim: trim.clone_for_evaluation()?,
            surface,
        });
    }
    if trims.is_empty() {
        return Ok(None);
    }
    Ok(Some(EdgeBeforeMove {
        e,
        tolerance: rec.tolerance,
        curve: curve.clone_for_evaluation()?,
        range: [rec.interval.min(), rec.interval.max()],
        trims,
    }))
}

/// Not upstream (#19910): raises the tolerance of each edge a rigid move left farther from
/// one of its UV trims than the tolerance covered before the move. `m` is the move's matrix
/// ([`crate::geom::axis2_placement::Axis2Placement::matrix`]) and `before` the B-rep's trims
/// before it ([`trims_before_move`]).
///
/// The move rounds every control point of the edge curve and of the face's surface, so the
/// distance a tolerance was proved to cover (#18166) can grow by that rounding. For each trim
/// whose distance `B0` before the move is proved within the edge tolerance `T`
/// ([`trim_image_gap_bound_within`]), the distance after it is at most `‖A‖ B0 + room`
/// ([`moved_pair_data`]: the control points' rounding measured from the data before and after,
/// enclosed, with the curve's slack and the net's residual after; `‖A‖` from
/// [`affine_linear_norm_upper`]). That bound over-states the distance by up to `room`, so where
/// it is above `T` the distance after the move is also proved directly on the moved geometry
/// (the same certified enclosure): the edge is left alone where that proof shows it within
/// `T`, and raised otherwise to the smaller of the two proved bounds
/// ([`crate::topology::edge::set_tolerance`], raising its vertices with it, as
/// `SetUVTrimCurve` raises). Where the trims' data before and after differ in structure
/// ([`moved_pair_data`] is `None`), the distance after the move is proved directly instead and
/// the edge raised to it the same way. A raise is kept only where neither the raised edge's
/// tube nor a raised vertex's ball may reach topology it does not bound ([`raise_moved_edge`],
/// as [`raise_joined_edge`] keeps one); a tube that already reached at `T` withholds every
/// raise of its edge.
///
/// The tolerance covers a distance. The evaluation rounding a lowering also had to cover where
/// it was made ([`lowered_covers_rounding`]) grows with the distance from the origin and is
/// not added here: upstream's own raise does not cover it far from the origin either.
///
/// Left as the move leaves it (as upstream): a trim not proved within `T` before the move
/// (nothing was covered), a raise past the B-rep check's limit
/// ([`within_edge_tolerance_limit`]: a body the check refuses), a raise withheld because its
/// tube or a vertex ball may reach other topology, and the edge curve's distance to a face
/// whose uses hold no trim (a follow-up).
///
/// The bounds are cut at [`TRIM_BOUND_FLOOR`] of `T` (of `room` where that is larger; the
/// direct proof after the move at the raise less `T` where that is smaller), not of the fit
/// tolerance ([`fit_tolerance`] measures gaps): a bound only matters here where it is close to
/// `T`, or to the raise.
///
/// [`trim_image_gap_bound_within`]: crate::query::curve_surface_gap::trim_image_gap_bound_within
/// [`moved_pair_data`]: crate::query::curve_surface_gap::moved_pair_data
/// [`affine_linear_norm_upper`]: crate::query::curve_surface_gap::affine_linear_norm_upper
///
/// # Errors
///
/// The kernel's unported and cancelled statuses (an edge whose check fails otherwise keeps what the
/// move left it).
pub(crate) fn cover_moved_trims(
    k: &Kernel,
    b: &mut Brep,
    before: &TrimsBeforeMove,
    m: [[f64; 4]; 4],
) -> Result<()> {
    cover_moved_trims_in(k, b, before, m, false, None)
}

/// [`cover_moved_trims`]; with `direct_past_tol` (#22596: a temporary move's round trip,
/// [`prove_temporary_move`]), a trim whose data before and after differ by the tolerance or
/// more (`room`, an edge the operation in between changed) is proved directly on the data
/// after, as where they differ in structure, instead of bisecting the data before down to a
/// cutoff at or below zero. With `left` (#22596: the move back's proof after the round trip's,
/// [`prove_temporary_move`]), each edge's tolerance as the move left it, before an earlier
/// proof raised it: an edge that proof raised is still proved, against the tolerance its trims
/// were covered within before the move, and raised further only past the earlier raise.
fn cover_moved_trims_in(
    k: &Kernel,
    b: &mut Brep,
    before: &TrimsBeforeMove,
    m: [[f64; 4]; 4],
    direct_past_tol: bool,
    left: Option<&std::collections::BTreeMap<EdgeId, f64>>,
) -> Result<()> {
    let Some(norm) = crate::query::curve_surface_gap::affine_linear_norm_upper(m) else {
        return Ok(());
    };
    let limit = crate::geom::tol::LARGE_SMALL_SIZE_RATIO * b.tolerance();
    for edge in &before.edges {
        // (the check is not upstream: an edge it cannot read or raise keeps what the move left
        // it, as before it; only unported and cancelled work is passed on)
        let moved_left = left.and_then(|l| l.get(&edge.e)).copied();
        if let Err(err) = cover_moved_edge(k, b, edge, m, norm, limit, direct_past_tol, moved_left)
        {
            if err.is_unported_or_cancelled() {
                return Err(err);
            }
        }
    }
    Ok(())
}

/// Not upstream (#22596): what a temporary move of a B-rep keeps between the move away and the
/// move back ([`crate::topology::brep::p5::transform_temporarily`]): the geometry the move back
/// sets back where the operation in between left it as the move away left it, and the trims the
/// move back proves against.
///
/// A boolean whose operands lie far from the origin moves both to the origin and back
/// (`boolean::merge::p1::temporary_brep_transform`). Each rigid move proves every trim of the
/// moved body covered again ([`cover_moved_trims`]), so the trims of every earlier cut were
/// bisected on both moves of every later boolean, and the round trip rounded the body's
/// geometry a little each time: far from the origin, each cut cost more than the one before.
/// Empty until the move away, which fills it; the move back takes it.
#[derive(Default)]
pub struct TemporaryMove {
    away: Option<MovedAway>,
    /// The geometry before the move away and its content after it
    /// ([`crate::topology::brep::p5`]'s `KeptGeometry`).
    pub(crate) geometry: Option<crate::topology::brep::p5::KeptGeometry>,
}

/// [`TemporaryMove`] after the move away: the trims as they were before it of the edges the
/// move away left unproved (for the move back's proof, [`TrimsBeforeMove`]; `None` where the
/// B-rep proves no trims), and the content of each of those edges before and after it
/// ([`edge_move_content`]).
struct MovedAway {
    before: Option<TrimsBeforeMove>,
    contents: std::collections::BTreeMap<EdgeId, [ContentId; 2]>,
}

/// Not upstream (#22596): the content of edge `e` that its trim proof ([`cover_moved_edge`])
/// reads, bit for bit ([`crate::geom::content`]): the edge's tolerance, interval and curve, and
/// each use's UV trim and its face's surface, in the edge's use order. Two edges with equal
/// contents lie at the same distances from their trims' images. `None` where a part has no
/// digest, the edge no curve, or a face's surface keeps a definition (it moves with its net, so
/// the move back does not set it back: [`crate::surface::surface::Surface::restore_kind`]).
fn edge_move_content(b: &Brep, e: EdgeId) -> Result<Option<ContentId>> {
    let rec = b.edge(e)?;
    let Some(curve) = rec.curve.as_ref() else {
        return Ok(None);
    };
    let mut d = Digest::new();
    d.tag(0x7E_AD_5A_1F);
    d.f64(rec.tolerance);
    if rec.interval.content(&mut d).is_none() || curve.content(&mut d).is_none() {
        return Ok(None);
    }
    d.usize(rec.edgeuses.len());
    for &eu in &rec.edgeuses {
        let surface = match faceuse(b, eu)? {
            Some(fu) => match faceuse_face(b, fu)? {
                Some(f) => b.face(f)?.surface.as_ref(),
                None => None,
            },
            None => None,
        };
        if surface.is_some_and(Surface::keeps_definition) {
            return Ok(None);
        }
        if b.edgeuse(eu)?.uv_trim_curve.content(&mut d).is_none()
            || surface.content(&mut d).is_none()
        {
            return Ok(None);
        }
    }
    Ok(Some(d.finish()))
}

/// [`edge_move_content`] of each of `edges` that has one.
fn edge_move_contents(
    b: &Brep,
    edges: &[EdgeId],
) -> Result<std::collections::BTreeMap<EdgeId, ContentId>> {
    let mut out = std::collections::BTreeMap::new();
    for &e in edges {
        if let Some(c) = edge_move_content(b, e)? {
            out.insert(e, c);
        }
    }
    Ok(out)
}

/// What [`prove_temporary_move`] needs from before a temporary move: the trims to prove
/// against and, on the move away, the edges' contents before it.
pub(crate) struct BeforeTemporaryMove {
    trims: Option<TrimsBeforeMove>,
    contents: Option<std::collections::BTreeMap<EdgeId, ContentId>>,
    /// On the move back: what the move away kept, and the edges the operation in between left
    /// as the move away left them.
    back: Option<(MovedAway, std::collections::BTreeSet<EdgeId>)>,
}

/// Not upstream (#22596): [`trims_before_move`] for a temporary move of `b` (`kept`, see
/// [`TemporaryMove`]). On the move away, every edge's trims and the content of each edge that
/// has one. On the move back, only the trims of the edges the operation in between changed (or
/// that the move away could not keep): an edge whose content is the one the move away left it
/// (the operation did not touch it) is set back, or proved against its trims from before the
/// move away instead ([`prove_temporary_move`]).
///
/// # Errors
///
/// As [`trims_before_move`].
pub(crate) fn before_temporary_move(
    k: &Kernel,
    b: &Brep,
    kept: &mut TemporaryMove,
) -> Result<BeforeTemporaryMove> {
    let edges = crate::topology::brep::p5::brep_edges(b)?;
    let Some(away) = kept.away.take() else {
        let trims = trims_before_move(k, b, &edges)?;
        let contents = match trims {
            Some(_) => Some(edge_move_contents(b, &edges)?),
            None => None,
        };
        return Ok(BeforeTemporaryMove {
            trims,
            contents,
            back: None,
        });
    };
    let now = edge_move_contents(b, &edges)?;
    let (untouched, changed): (Vec<EdgeId>, Vec<EdgeId>) =
        edges
            .iter()
            .copied()
            .partition(|e| match (now.get(e), away.contents.get(e)) {
                (Some(now), Some([_, after_away])) => now == after_away,
                _ => false,
            });
    Ok(BeforeTemporaryMove {
        trims: trims_before_move(k, b, &changed)?,
        contents: None,
        back: Some((away, untouched.into_iter().collect())),
    })
}

/// Not upstream (#22596): [`cover_moved_trims`] for a temporary move of `b` by `m`, with what
/// [`before_temporary_move`] kept before it.
///
/// The move away proves, as any move, the trims of each edge it cannot keep: an edge without a
/// content ([`edge_move_content`]: a curve or surface without a digest, such as a blend's, or a
/// surface that keeps a definition). The move back cannot set such an edge back, and proves it
/// again as any move. The move away keeps the trims and contents of every other edge for the
/// move back, which proves:
///
/// - each edge the operation in between changed, first against its trims before the move away
///   with the identity for the map: the bound is measured from the data before the move away
///   and after the move back ([`moved_pair_data`]'s `room`, which holds for any map the data
///   after lies within that room of, and where the data differ in structure, or by more than the
///   tolerance, the distance after is proved directly on the data after), so it covers both
///   moves and the operation's change; then against its trims before the move back, as any move
///   proves it, against the tolerance the move back left the edge where the first raised it
///   (those trims include the uses the operation made, which the first does not know), and
///   raised only past the first's raise;
/// - each edge it did not change whose content is again the one it had before the move away
///   (the move back set it back bit for bit): nothing, since its distances to its trims'
///   images are the ones before the move away;
/// - each other edge it did not change (the round trip still rounded its data, which setting
///   back makes the exception) against its trims before the move away, with the identity.
///
/// While the operands lie away, the trims of the edges kept are not proved: the operation works
/// on the tolerances those edges had before the move away, as it does on operands near the
/// origin, which do not move.
///
/// A trim kept from before the move away whose edge use the edge no longer has (the operation
/// rebuilt the edge's uses) is not proved against: the proof reads the trim by its use. An edge
/// the operation did not change keeps its uses, so this drops trims of changed edges only
/// (checked in debug builds); those are proved against their trims before the move back.
///
/// [`moved_pair_data`]: crate::query::curve_surface_gap::moved_pair_data
///
/// # Errors
///
/// As [`cover_moved_trims`].
pub(crate) fn prove_temporary_move(
    k: &Kernel,
    b: &mut Brep,
    before: BeforeTemporaryMove,
    m: [[f64; 4]; 4],
    kept: &mut TemporaryMove,
) -> Result<()> {
    let BeforeTemporaryMove {
        trims,
        contents,
        back,
    } = before;
    let Some((away, untouched)) = back else {
        let (Some(trims), Some(before_away)) = (trims, contents) else {
            return Ok(());
        };
        let edges: Vec<EdgeId> = before_away.keys().copied().collect();
        let after = edge_move_contents(b, &edges)?;
        let contents: std::collections::BTreeMap<EdgeId, [ContentId; 2]> = before_away
            .into_iter()
            .filter_map(|(e, c0)| after.get(&e).map(|&c1| (e, [c0, c1])))
            .collect();
        let (keep, prove): (Vec<EdgeBeforeMove>, Vec<EdgeBeforeMove>) = trims
            .edges
            .into_iter()
            .partition(|edge| contents.contains_key(&edge.e));
        cover_moved_trims(k, b, &TrimsBeforeMove { edges: prove }, m)?;
        kept.away = Some(MovedAway {
            before: Some(TrimsBeforeMove { edges: keep }),
            contents,
        });
        return Ok(());
    };
    // (the edges kept from before the move away that the round trip did not bring back bit for
    // bit: those the operation changed, and any it did not that setting back missed)
    let mut round_trip = away.before.unwrap_or(TrimsBeforeMove { edges: Vec::new() });
    let mut proved = Vec::new();
    for mut edge in std::mem::take(&mut round_trip.edges) {
        let Some([before_away, _]) = away.contents.get(&edge.e) else {
            continue;
        };
        let Ok(rec) = b.edge(edge.e) else {
            continue;
        };
        let is_untouched = untouched.contains(&edge.e);
        if is_untouched && edge_move_content(b, edge.e)? == Some(*before_away) {
            continue;
        }
        let uses = rec.edgeuses.clone();
        let had = edge.trims.len();
        edge.trims.retain(|t| uses.contains(&t.eu));
        debug_assert!(
            !is_untouched || edge.trims.len() == had,
            "an edge the operation did not change lost an edge use"
        );
        if !edge.trims.is_empty() {
            proved.push(edge);
        }
    }
    round_trip.edges = proved;
    // (the tolerances the move back left the edges it proves next: the round trip's proof
    // below may raise one of them, and that edge's trims before the move back, which include
    // the uses the operation made and the round trip does not know, are still proved against
    // the tolerance they were covered within; CodeRabbit on #26342)
    let left: std::collections::BTreeMap<EdgeId, f64> = match &trims {
        Some(trims) => trims
            .edges
            .iter()
            .filter_map(|edge| Some((edge.e, b.edge(edge.e).ok()?.tolerance)))
            .collect(),
        None => std::collections::BTreeMap::new(),
    };
    cover_moved_trims_in(k, b, &round_trip, ROUND_TRIP, true, None)?;
    if let Some(trims) = &trims {
        cover_moved_trims_in(k, b, trims, m, false, Some(&left))?;
    }
    Ok(())
}

/// The map [`prove_temporary_move`] proves a temporary move's round trip as: the identity, the
/// data after the move back measured from the data before the move away.
const ROUND_TRIP: [[f64; 4]; 4] = [
    [1.0, 0.0, 0.0, 0.0],
    [0.0, 1.0, 0.0, 0.0],
    [0.0, 0.0, 1.0, 0.0],
    [0.0, 0.0, 0.0, 1.0],
];

/// Not upstream (#22467): the most pieces [`cover_moved_edge`]'s pre-move bound bisects a trim
/// into while its evaluated endpoints stay within its cutoff (`covered`, or the step
/// [`pre_move_cutoff`] gives; as `KEEP_COVERED_PIECES` in `topology::face::p2`): enough to close smooth arcs in one halving of the 32 first pieces
/// (`32 + 64 = 96 <= 128`) while stopping trims running into a collapsed pole from bisecting
/// to `MAX_PIECES`. Once any endpoint exceeds the cutoff, the bisection lifts the cap to
/// `MAX_PIECES` and proves the full bound.
const MOVE_COVER_PIECES: usize = 128;

/// Not upstream (solidcore#3513): the steps of [`pre_move_cutoff`]'s ladder, in
/// [`TRIM_BOUND_FLOOR`]s of `T` below `T`. The last is about half of `T`: a move whose rounding
/// takes more than half of the tolerance (far from the origin) is asked at its own `covered`,
/// as every move was before.
const PRE_MOVE_CUTOFF_STEPS: [f64; 10] =
    [1.0, 2.0, 4.0, 8.0, 16.0, 32.0, 64.0, 128.0, 256.0, 512.0];

/// Not upstream (solidcore#3513): the cutoff [`cover_moved_edge`] asks the bound before a move
/// at, for an edge tolerance `tol` that the move leaves a distance `covered` of: the largest step
/// `tol - s TRIM_BOUND_FLOOR tol` ([`PRE_MOVE_CUTOFF_STEPS`]) at most `covered`, or `None` where
/// none is (the caller asks at `covered`).
///
/// The bound before the move is a question about the trims before it, which every copy of one
/// body holds bit for bit; it depends on the move only through its cutoff, and `covered` comes
/// from the move's rounding and its norm. Asked at `covered`, the memo of trim bounds (keyed by
/// the cutoff bit for bit) answered it for no other move, so each instance of an assembly placed
/// by its own move proved every trim of its body again. A step depends on `tol` alone: moves
/// whose `covered` falls between the same two steps ask the same question, and the memo answers
/// it after the first. A bound within the step is within `covered`. The caller asks a bound
/// above `covered` and an unproved trim again at `covered`, and raises on that answer. It takes
/// two other answers from the step, as asking at `covered` would take them, leaving the edge as
/// the move left it: a capped bisection (every end it evaluated is within the step, so within
/// `covered`) and a gap past `T`. Asked at `covered`, whose bisection cuts fewer pieces, such a
/// trim may instead close within `T` above `covered` and be raised; asking again for these
/// would bisect them for every move again. The step's margin below `T` is at most twice the
/// one `covered` leaves, or one [`TRIM_BOUND_FLOOR`] of `T` where that is smaller. The step
/// needs no enclosure: it is only compared with `covered`, exactly.
fn pre_move_cutoff(tol: f64, covered: f64) -> Option<f64> {
    PRE_MOVE_CUTOFF_STEPS
        .iter()
        .map(|&s| tol - s * TRIM_BOUND_FLOOR * tol)
        .find(|&step| step <= covered)
}

/// Whether the upper 3x3 linear block of `m` is the exact identity (a pure translation).
fn is_identity_linear(m: [[f64; 4]; 4]) -> bool {
    let [[a, b, c, _], [d, e, f, _], [g, h, i, _], _] = m;
    a == 1.0
        && b == 0.0
        && c == 0.0
        && d == 0.0
        && e == 1.0
        && f == 0.0
        && g == 0.0
        && h == 0.0
        && i == 1.0
}

/// [`cover_moved_trims`] for one edge: `m` is the move's matrix, `norm` its `‖A‖` and `limit`
/// the B-rep check's edge tolerance limit; `direct_past_tol` as [`cover_moved_trims_in`];
/// `moved_left`, where an earlier proof may have raised the edge since the move, the
/// tolerance the move left it ([`cover_moved_trims_in`]'s `left`).
#[allow(clippy::too_many_arguments)]
fn cover_moved_edge(
    k: &Kernel,
    b: &mut Brep,
    edge: &EdgeBeforeMove,
    m: [[f64; 4]; 4],
    norm: f64,
    limit: f64,
    direct_past_tol: bool,
    moved_left: Option<f64>,
) -> Result<()> {
    use crate::blend::fillet_section::interval::Ivl;
    use crate::query::curve_surface_gap::{
        moved_pair_data, trim_image_gap_bound_for_move, TrimBoundOutcome,
    };

    // (each of a sum's or product's roundings is at most one `EPSILON` relative: `4 EPSILON`
    // rounds the few here up)
    let up = |x: f64| x * (1.0 + 4.0 * f64::EPSILON);
    let pure_translation = is_identity_linear(m);
    let rec = b.edge(edge.e)?;
    // (`now` the edge's tolerance; `tol` the one the move left it, which an earlier proof of
    // the same move back may have raised to `now`: the trims are proved against `tol`, and the
    // edge raised only past `now`)
    let now = rec.tolerance;
    let tol = moved_left.unwrap_or(now);
    let range = [rec.interval.min(), rec.interval.max()];
    let Some(curve) = rec.curve.as_ref() else {
        return Ok(());
    };
    let curve = curve.clone_for_evaluation()?;
    // (a tolerance the move changed is not the one proved; nor one lowered since)
    if tol.to_bits() != edge.tolerance.to_bits() || !(tol.is_finite() && tol > 0.0) || now < tol {
        return Ok(());
    }
    let floor = TRIM_BOUND_FLOOR * tol;
    let mut need = 0.0_f64;
    for t in &edge.trims {
        let Some(trim) = b.edgeuse(t.eu)?.uv_trim_curve.as_ref() else {
            continue;
        };
        k.work_counters.add_moved_trim_proved();
        let trim = trim.clone_for_evaluation()?;
        let Some((_, surface)) = trim_pair_surface(b, t.eu)? else {
            continue;
        };
        let moved = if range == edge.range {
            moved_pair_data(
                k,
                (&t.surface, &edge.curve, &t.trim),
                (&surface, &curve, &trim),
                range,
                m,
            )?
        } else {
            None
        }
        .filter(|p| !(direct_past_tol && p.room() >= tol));
        if let Some(moved) = moved {
            let room = moved.room();
            // (a pure translation with zero rounding room cannot enlarge any covered distance)
            if pure_translation && room == 0.0 {
                continue;
            }
            // (a distance before the move within `covered` stays within `T` after it)
            let covered = ((Ivl::from(tol) - Ivl::from(room)) / Ivl::from(norm)).lo;
            // (the raise `‖A‖ B0 + room` is wanted to [`TRIM_BOUND_FLOOR`] of itself, not
            // of `T`: where `room` passes `T`, a `B0` cut finer than a thousandth of
            // `room` changes the raise by less, and a floor of `T` cuts each piece of a
            // tightly lowered edge down to its own rounding)
            let bound_floor = TRIM_BOUND_FLOOR * tol.max(room);
            // (while `covered > bound_floor`, every bound <= `covered` skips without using its
            // value, and capping bisection to [`MOVE_COVER_PIECES`] stops trims that never close
            // — such as a ball corner's collapsed-pole trims — from spending `MAX_PIECES`,
            // lifting the cap to `MAX_PIECES` as soon as any endpoint exceeds the cutoff, as
            // `keep_trim_covered` in `topology::face::p2` caps at `KEEP_COVERED_PIECES` and
            // raises nothing when stopped. Where `room` itself threatens `T`
            // (`covered <= bound_floor`), run uncapped and without the within-`enough` fast
            // paths so `b0`'s exact value matches upstream.)
            let can_fast_cover = covered > bound_floor;
            let budget = can_fast_cover.then_some(MOVE_COVER_PIECES);
            let ask = |enough: f64| {
                moved.bound_before(
                    k,
                    &t.surface,
                    &edge.curve,
                    &t.trim,
                    bound_floor,
                    [enough, tol],
                    budget,
                    can_fast_cover,
                )
            };
            // (solidcore#3513: asked first at a step of `T` at most `covered`, so later copies
            // moved by other moves read it back from the memo of trim bounds. Only a bound
            // within `covered`, a capped bisection and a gap past `T` are taken from the step
            // ([`pre_move_cutoff`]); a bound above `covered` and an unproved trim are asked
            // again at `covered`, so a raise is decided on the answer asking at `covered` gives.)
            let at_covered = covered.max(bound_floor);
            let step = pre_move_cutoff(tol, covered).filter(|_| can_fast_cover);
            let mut outcome = ask(step.unwrap_or(at_covered))?;
            let settled = |o: TrimBoundOutcome| match o {
                TrimBoundOutcome::Proved(b0) => b0 <= covered,
                TrimBoundOutcome::BudgetStopped | TrimBoundOutcome::ExceedsOver => true,
                TrimBoundOutcome::Unproved => false,
            };
            if step.is_some() && !settled(outcome) {
                outcome = ask(at_covered)?;
            }
            let b0 = match outcome {
                TrimBoundOutcome::Proved(b0) if b0.is_finite() => b0,
                TrimBoundOutcome::BudgetStopped
                | TrimBoundOutcome::ExceedsOver
                | TrimBoundOutcome::Unproved
                | TrimBoundOutcome::Proved(_) => continue,
            };
            let raise = up((Ivl::from(norm) * Ivl::from(b0) + Ivl::from(room)).hi);
            if b0 <= covered || !(raise.is_finite() && raise > tol) {
                continue;
            }
            // (`‖A‖ B0 + room` encloses the distance after the move from the one before it,
            // and over-states it by up to `room`: where it passes `T`, the distance after the
            // move is proved directly too, on the moved geometry, and the edge is raised only
            // where that proof does not show it within `T`, to the smaller of the two proved
            // bounds. The direct bound is the same certified enclosure over the whole trim as
            // `B0` (rounded interval arithmetic, outward); its floor only says where pieces
            // stop being cut, never what the bound is. It is `raise - T`, at most
            // [`TRIM_BOUND_FLOOR`] of `T`: a direct bound coarser than the raise itself cannot
            // replace it. `topology.brep_mirror` edge 13: `T` 6.931683163198159e-3,
            // `‖A‖ B0 + room` 6.931683163276889e-3, proved directly within
            // 6.9316831631875565e-3, so not raised.)
            let direct_floor = (raise - tol).min(TRIM_BOUND_FLOOR * tol);
            let direct = moved.bound_after(
                k,
                &surface,
                &curve,
                &trim,
                direct_floor,
                [tol, raise],
                None,
                true,
            )?;
            match direct {
                TrimBoundOutcome::Proved(b1) if b1.is_finite() && b1 <= tol => {}
                TrimBoundOutcome::Proved(b1) if b1.is_finite() => need = need.max(b1.min(raise)),
                _ => need = need.max(raise),
            }
            continue;
        }
        // (the structure changed or the trim's control points lie outside the net's knot
        // box: the distance after the move is proved directly, for a trim covered before it,
        // using the same `MOVE_COVER_PIECES` budget as the `moved` branch so trims that never
        // close on a pole or C^0 knot line do not spend `MAX_PIECES` while every endpoint
        // stays within `tol`, while lifting the cap to `MAX_PIECES` if any endpoint of `b1`
        // exceeds `tol`)
        let covered_before = trim_image_gap_bound_for_move(
            k,
            &t.surface,
            &edge.curve,
            &t.trim,
            edge.range,
            floor,
            [tol, tol],
            Some(MOVE_COVER_PIECES),
        )?;
        if !matches!(covered_before, Some(b0) if b0.is_finite()) {
            continue;
        }
        let b1 = trim_image_gap_bound_for_move(
            k,
            &surface,
            &curve,
            &trim,
            range,
            floor,
            [tol, limit],
            Some(MOVE_COVER_PIECES),
        )?;
        if let Some(b1) = b1.filter(|&b1| b1.is_finite() && b1 > tol) {
            need = need.max(b1);
        }
    }
    if need > now && need.is_finite() && within_edge_tolerance_limit(b, need) {
        raise_moved_edge(k, b, edge.e, need)?;
    }
    Ok(())
}

/// [`cover_moved_edge`]'s raise of `e` to `need`, as [`raise_joined_edge`] keeps one: the edge
/// is raised with its end vertices ([`crate::topology::edge::set_tolerance`]), and the raise is
/// kept only where neither the edge's tube nor a raised vertex's ball may reach topology it
/// does not bound (a proof that fails counts as reaching); otherwise the edge and its end
/// vertices get back the tolerances the move left them.
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id; the reach proofs' unported and cancelled
/// statuses (the tolerances restored first).
fn raise_moved_edge(k: &Kernel, b: &mut Brep, e: EdgeId, need: f64) -> Result<()> {
    let was = b.edge(e)?.tolerance;
    let mut ends = Vec::new();
    let (v0, v1) = crate::topology::edge::start_end_vertices(b, e)?;
    for v in [v0, v1].into_iter().flatten() {
        if !ends.iter().any(|&(u, _)| u == v) {
            ends.push((v, b.vertex(v)?.tolerance));
        }
    }
    let restore = |b: &mut Brep| -> Result<()> {
        b.edge_mut(e)?.tolerance = was;
        for &(v, t) in &ends {
            b.vertex_mut(v)?.tolerance = t;
        }
        Ok(())
    };
    let reaches = (|| -> Result<bool> {
        crate::topology::edge::set_tolerance(b, e, need, true, true)?;
        let mut reaches = ignored(crate::topology::brep::validation::edge_tube_reaches(
            k, b, e,
        ))?
        .unwrap_or(true);
        for &(v, t) in &ends {
            if !reaches && b.vertex(v)?.tolerance > t {
                reaches = ignored(crate::topology::brep::validation::vertex_ball_reaches(
                    k, b, v,
                ))?
                .unwrap_or(true);
            }
        }
        Ok(reaches)
    })();
    match reaches {
        Ok(false) => Ok(()),
        Ok(true) => restore(b),
        Err(err) => {
            restore(b)?;
            Err(err)
        }
    }
}

/// Not upstream (#18166): whether `tolerance` is one the B-rep check accepts for an edge of
/// `b`: below [`LARGE_SMALL_SIZE_RATIO`](crate::geom::tol::LARGE_SMALL_SIZE_RATIO) times the
/// B-rep's tolerance (`ValidatePointers` test 59, the limit the validation's own tolerance
/// growth keeps under). A raise past it leaves a body the check refuses. The stitch's cover
/// raises past it on purpose where the gap is seen that wide ([`cover_joined_faces`]): the
/// edge then covers its face, and the body is one the check refuses for that edge, where
/// upstream's is accepted with the face uncovered.
pub(crate) fn within_edge_tolerance_limit(b: &Brep, tolerance: f64) -> bool {
    tolerance < crate::geom::tol::LARGE_SMALL_SIZE_RATIO * b.tolerance()
}

/// Not upstream (#18162): the largest [`trim_deviation_bound`] of the UV trims of `eu`'s
/// edge other than the one `eu` and its mate share (the one being replaced), and of the edge
/// curve's distance to the surface of each other face of the edge whose uses hold no trim
/// ([`edge_face_gap_bound`]), `0` without any; `None` where one is not enclosed or is above
/// `lowered` (the caller only asks whether they are all within it).
///
/// # Errors
///
/// Those of [`trim_deviation_bound`].
fn other_trims_bound(
    k: &Kernel,
    b: &Brep,
    eu: EdgeuseId,
    fit: f64,
    lowered: f64,
) -> Result<Option<f64>> {
    let Some(e) = edge(b, eu)? else {
        return Ok(Some(0.0));
    };
    let pair = [Some(eu), mate(b, eu)?];
    let mut worst = 0.0_f64;
    for &x in &b.edge(e)?.edgeuses {
        if pair.contains(&Some(x)) {
            continue;
        }
        let Some(other) = b.edgeuse(x)?.uv_trim_curve.as_ref() else {
            continue;
        };
        let bounds = [lowered, lowered];
        let bound = match other.kind() {
            CurveKind::Line(line) => line_trim_bound(k, b, x, line, fit, bounds)?,
            _ => trim_deviation_bound_exact(k, b, x, other, fit, bounds, None)?,
        };
        match bound {
            Some(bound) if bound.is_finite() => worst = worst.max(bound),
            _ => return Ok(None),
        }
    }
    // A face of the edge none of whose uses holds a trim (other than `eu`'s, which the new
    // trim covers) is covered only by the edge curve's own distance to its surface: upstream's
    // larger raise may be all that covers it, as for a trim set without a raise (#18166:
    // `primitive.api_primitives` gen0083, `heal.stitch_p2` cov_cube2_do).
    let own = match faceuse(b, eu)? {
        Some(fu) => faceuse_face(b, fu)?,
        None => None,
    };
    let mut faces: Vec<(FaceId, bool)> = Vec::new();
    for &x in &b.edge(e)?.edgeuses {
        let Some(fu) = faceuse(b, x)? else {
            continue;
        };
        let Some(f) = faceuse_face(b, fu)? else {
            continue;
        };
        if Some(f) == own {
            continue;
        }
        let trimmed = b.edgeuse(x)?.uv_trim_curve.is_some();
        match faces.iter_mut().find(|(g, _)| *g == f) {
            Some(slot) => slot.1 |= trimmed,
            None => faces.push((f, trimmed)),
        }
    }
    for (f, _) in faces.into_iter().filter(|(_, trimmed)| !trimmed) {
        match edge_face_gap_bound(k, b, e, f, fit, [lowered, lowered])? {
            Some(gap) if gap.is_finite() && gap <= lowered => worst = worst.max(gap),
            _ => return Ok(None),
        }
    }
    Ok(Some(worst))
}

/// Not upstream (#18166): raises `e`'s tolerance to cover the proved distance of its curve to
/// the surface of each face of `faces` that a stitch's joins gave it (`GlueEdges`: the faces
/// of the edges they deleted), where none of `e`'s uses on that face holds a UV trim (a trim
/// raised the tolerance for its own face when it was set). The stitch runs this when its
/// operation ends, on the final trims, faces and curve
/// ([`crate::heal::stitch::p1::Stitch::finish_joins`]). A join keeps `e`'s curve for the
/// deleted edge's faces and raises the tolerance to the two curves' distance only
/// (`UpdateObjectTolerance`), which does not cover that curve's distance to those faces: the
/// deleted edge's own tolerance covered its own curve there (`heal.stitch_p2` `cov_tjunc8`: a
/// face joined 2.43e-4 from the kept curve under a tolerance of 2.18e-4). A face with no
/// finite bound, or whose bound is within the tolerance, is left as upstream leaves it, and
/// so is one whose bound is past the B-rep check's edge tolerance limit
/// ([`within_edge_tolerance_limit`]) and either more than [`COVER_CONVERGED`] times the largest
/// distance sampled from the edge to its surface ([`sampled_face_gap`]) or not sampled at all
/// (no curve or surface, or a sample not evaluated or dropped): UNPROVED, below. A bound past
/// the limit within that factor of the samples is still a proved raise: the tolerance goes to
/// the proved bound, which covers the face whatever the samples say, and the samples only rule
/// out a bound so loose it is an enclosure that did not converge (a bound the samples let
/// through is still a proved cover, at worst a loose one).
///
/// The tolerance is raised to the face's proved bound only, never to a sample (a raise covers a
/// proved distance, never an assumed one: `primitive.api_primitives` gen0353, an ellipse at
/// `z = 4.5e8` 1.2e-7 from its faces by samples, is bounded far from the origin only at
/// 4.76e4, and to 1e-6 by the enclosure moved to the curve, `query::curve_surface_gap`
/// `recentred_retry`). The join's own distance is no bound: the stitch samples it (five or
/// ten points, none for two lines), and on `cov_tjunc8` it is 0 under a deleted-edge
/// tolerance of 1e-5, where the kept curve is 2.43e-4 from the face.
///
/// After a raise, the faces' own bounds are settled at the raised tolerance
/// ([`settle_face_bounds`]): each bound is cut to a thousandth of the fit, and the fit after
/// the raise is the raised tolerance, at which a bound can come out a rounding above the one
/// it raised to, leaving the edge short of the face by its own measure. The raised edge is
/// then raised to cover its UV trims ([`cover_raised_trims`]) and its vertices the ends of
/// their edges ([`cover_vertex_ends`]). A joined edge no face raised covers its trims after
/// the stitch's orientation, on the trims the B-rep ends with ([`cover_joined_trims`]).
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id; those of `curve_face_gap_bound_within`.
pub(crate) fn cover_joined_faces(
    k: &Kernel,
    b: &mut Brep,
    e: EdgeId,
    faces: &[FaceId],
    ahead: &mut JoinedBoundsAhead,
) -> Result<()> {
    let trimmed = trimmed_faces(b, e)?;
    let mut done: Vec<FaceId> = Vec::new();
    // (the faces with a proved bound, and whether any face raised)
    let mut settle: Vec<(FaceId, f64)> = Vec::new();
    let mut raised = false;
    for &f in faces {
        if done.contains(&f) || trimmed.contains(&f) {
            continue;
        }
        done.push(f);
        if !crate::topology::edge::faces(b, e, None)?.contains(&f) {
            continue;
        }
        let tol = b.edge(e)?.tolerance;
        let fit = fit_tolerance(k, b, e)?;
        // (the bound worked out ahead where it was taken at this tolerance and fit, else here:
        // the same query on the same curve and surface, so the same bound)
        let bound = match ahead.take(k, e, f, tol, fit) {
            Some(taken) => taken.gap,
            None => edge_face_gap_bound(k, b, e, f, fit, [tol, f64::INFINITY])?,
        };
        let Some(gap) = bound.filter(|g| g.is_finite()) else {
            continue;
        };
        // Past the limit (#18166): a bound the B-rep check refuses as an edge tolerance is a
        // proved raise taken only where the edge is seen that far from the face: at least
        // `1 / COVER_CONVERGED` (half) of it at a sample ([`sampled_face_gap`]; a stitch
        // over a real gap, as in `heal.stitch_p1`/`heal.stitch_p2`, where the gaps measured
        // 1.01e-2 to 1.02; the edge then covers
        // the face, and fails the B-rep check's test 59 as
        // [`within_edge_tolerance_limit`] says). Otherwise (the UNPROVED fallback) it is the
        // enclosure not converging (`create_cylindrical_box` at radius 1e4, thickness 1e-3:
        // 3.49 for a joined arc whose samples lie within rounding of the cylinder, B-rep
        // tolerance 1e-5), and the edge is left as upstream leaves it, not proved to cover the
        // face. The sample never stands in for a proof: it only chooses between the proved bound
        // and upstream's value, and the tolerance is set to one of those, never to a sample.
        // It may choose because the distance from a point of the curve to the surface is a
        // lower bound on the greatest gap, which the proved bound encloses: a bound within
        // twice it has converged. A sample as computed is that distance only when the
        // surface's drop finds the nearest point, which it does not certify; otherwise it is
        // larger (see [`sampled_face_gap`]). An overstated sample can only take the proved
        // bound (covering the face, if loosely), never an unproved value.
        // (the settling's re-bound, at the coarser fit of the raised tolerance, is held to the
        // same rule: under the limit for a bound taken under it, within the sampled gate's
        // reach for one taken past it)
        let reach = if within_edge_tolerance_limit(b, gap) {
            crate::geom::tol::LARGE_SMALL_SIZE_RATIO * b.tolerance()
        } else {
            match sampled_face_gap(k, b, e, f)? {
                Some(seen) if gap <= COVER_CONVERGED * seen => COVER_CONVERGED * seen,
                _ => continue,
            }
        };
        settle.push((f, reach));
        if gap > tol {
            crate::topology::edge::set_tolerance(b, e, gap, true, true)?;
            raised = true;
        }
    }
    if raised {
        settle_face_bounds(k, b, e, &settle)?;
        cover_raised_trims(k, b, e, true)?;
        cover_vertex_ends(k, b, e)?;
    }
    Ok(())
}

/// The faces of `e` whose edge use has a UV trim (the faces [`cover_joined_faces`] leaves to
/// [`cover_joined_trims`]).
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id.
fn trimmed_faces(b: &Brep, e: EdgeId) -> Result<Vec<FaceId>> {
    let mut trimmed: Vec<FaceId> = Vec::new();
    for &x in &b.edge(e)?.edgeuses {
        if b.edgeuse(x)?.uv_trim_curve.is_none() {
            continue;
        }
        if let Some(fu) = faceuse(b, x)? {
            if let Some(f) = faceuse_face(b, fu)? {
                trimmed.push(f);
            }
        }
    }
    Ok(trimmed)
}

/// Not upstream: the face bounds [`cover_joined_faces`] takes for the edges a stitch joined,
/// worked out ahead, beside each other ([`crate::beside::work_out_beside`]), on the B-rep as the
/// stitch's covers start. Each is kept with the edge tolerance and fit it was taken at
/// ([`edge_face_gap_bound`]'s only inputs besides the edge's curve and interval and the face's
/// surface and domain, which no cover changes: a cover only raises edge and vertex
/// tolerances). The cover takes a bound from here only where its edge's tolerance and fit are
/// still those, bit for bit, so it takes the same bound it would work out itself, with the work
/// that bound counted; any other is worked out by the cover as before.
#[derive(Default)]
pub(crate) struct JoinedBoundsAhead {
    bounds: std::collections::BTreeMap<(EdgeId, FaceId), BoundAhead>,
}

/// A bound [`JoinedBoundsAhead::take`] gave: `gap` as [`edge_face_gap_bound`] answers (`None`
/// where it is not enclosed).
struct TakenBound {
    gap: Option<f64>,
}

/// One bound of [`JoinedBoundsAhead`]: the tolerance and fit it was taken at (their bits) and
/// the bound with the work it counted.
struct BoundAhead {
    tolerance: u64,
    fit: u64,
    bound: crate::beside::Beside<Option<f64>>,
}

impl JoinedBoundsAhead {
    /// The bounds of `edges` (each with the faces the stitch joined it to, as
    /// [`cover_joined_faces`] is given them) worked out beside each other on `b`: those the
    /// covers will ask for first, each edge's faces that hold it without a UV trim, at the
    /// edge's tolerance and fit as they stand. Empty where the kernel works alone
    /// ([`crate::beside::works_alone`]), for fewer than two bounds, or where the workers do
    /// not run. Nothing here fails: an edge whose faces, trims or fit cannot be read, and a
    /// bound that fails, are left out, and the cover works them out (and fails) itself.
    pub(crate) fn new(k: &Kernel, b: &mut Brep, edges: &[(EdgeId, Vec<FaceId>)]) -> Self {
        if crate::beside::works_alone(k) {
            return Self::default();
        }
        let mut pairs: Vec<(EdgeId, FaceId, f64, f64)> = Vec::new();
        for (e, faces) in edges {
            let e = *e;
            let (Ok(tol), Ok(trimmed), Ok(holding)) = (
                b.edge(e).map(|edge| edge.tolerance),
                trimmed_faces(b, e),
                crate::topology::edge::faces(b, e, None),
            ) else {
                continue;
            };
            let mut asked: Vec<FaceId> = Vec::new();
            for &f in faces {
                if asked.contains(&f) || trimmed.contains(&f) || !holding.contains(&f) {
                    continue;
                }
                asked.push(f);
            }
            if asked.is_empty() {
                continue;
            }
            let Ok(fit) = fit_tolerance(k, b, e) else {
                continue;
            };
            pairs.extend(asked.into_iter().map(|f| (e, f, tol, fit)));
        }
        if pairs.len() < 2 {
            return Self::default();
        }
        let b: &Brep = b;
        let made = crate::beside::work_out_beside(k, pairs.len(), |wk, i| {
            let &(e, f, tol, fit) = pairs.get(i)?;
            edge_face_gap_bound(wk, b, e, f, fit, [tol, f64::INFINITY]).ok()
        });
        let Some(made) = made else {
            return Self::default();
        };
        let mut bounds = std::collections::BTreeMap::new();
        for (&(e, f, tol, fit), answer) in pairs.iter().zip(made) {
            if answer.answer().is_none() {
                continue;
            }
            bounds.insert(
                (e, f),
                BoundAhead {
                    tolerance: tol.to_bits(),
                    fit: fit.to_bits(),
                    bound: answer.map(Option::flatten),
                },
            );
        }
        Self { bounds }
    }

    /// The bound of `e` on face `f` worked out ahead, its counted work added to `k`'s, where it
    /// was taken at tolerance `tol` and fit `fit`; `None` (and the bound dropped) otherwise.
    fn take(&mut self, k: &Kernel, e: EdgeId, f: FaceId, tol: f64, fit: f64) -> Option<TakenBound> {
        let ahead = self.bounds.remove(&(e, f))?;
        (ahead.tolerance == tol.to_bits() && ahead.fit == fit.to_bits()).then(|| TakenBound {
            gap: ahead.bound.take(k),
        })
    }
}

/// How many times the largest sampled distance ([`sampled_face_gap`]) a face bound past the
/// B-rep check's edge tolerance limit may be and still be taken by [`cover_joined_faces`]: a
/// bound within a small factor of what is seen is an enclosure that converged (the goal
/// #19784 sets for trim bounds), one far above it is not.
const COVER_CONVERGED: f64 = 2.0;

/// How many pieces [`sampled_face_gap`] cuts the edge's interval into.
const COVER_SAMPLES: u32 = 32;

/// Not upstream (#18166): the largest distance from `e`'s curve, at the ends of
/// [`COVER_SAMPLES`] equal pieces of its interval, to the closest point found on the surface
/// of face `f` (`surface_closest_point`), measured from the curve's point to the point found.
/// Each is a distance to a point of the surface, so
/// at least the true distance at that sample (MEASURED, not a bound): equal to it when the
/// drop's global search finds the nearest point, which it does not certify, and larger
/// otherwise; the evaluated point and the distance carry a few ulps of rounding of the
/// coordinates. Used only to tell a real gap from an enclosure that did not converge
/// ([`cover_joined_faces`]). `None` without a curve or surface, or where a sample is not
/// evaluated or dropped.
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id; the kernel's unported and cancelled statuses.
fn sampled_face_gap(k: &Kernel, b: &Brep, e: EdgeId, f: FaceId) -> Result<Option<f64>> {
    let rec = b.edge(e)?;
    let (Some(curve), Some(surface)) = (rec.curve.as_ref(), b.face(f)?.surface.as_ref()) else {
        return Ok(None);
    };
    let surface = surface.clone_for_evaluation()?;
    let mut most = 0.0_f64;
    for i in 0..=COVER_SAMPLES {
        let t = rec
            .interval
            .evaluate(f64::from(i) / f64::from(COVER_SAMPLES));
        let p = match curve.evaluate_point(k, t) {
            Ok(p) => p,
            Err(err) if err.is_unported_or_cancelled() => return Err(err),
            Err(_) => return Ok(None),
        };
        match crate::query::api_queries::surface_closest_point(k, &surface, p) {
            Ok(c) => most = most.max(p.distance(c.closest.point)),
            Err(err) if err.is_unported_or_cancelled() => return Err(err),
            Err(_) => return Ok(None),
        }
    }
    Ok(Some(most))
}

/// Not upstream (#18166, #20373): for an edge `e` the cover raised ([`cover_joined_faces`]),
/// or an edge the stitch joined ([`cover_joined_trims`]), raises it once to the largest
/// proved bound of its UV trims ([`raised_trim_bound`]) that its tolerance does not cover. With
/// `within`, a bound shown within the tolerance is taken as soon as it is shown (as every
/// cover in the stitch takes it); without, as [`cover_joined_edge_trims`] settles a raise,
/// each bound is taken in full at the fit, and only up to [`SETTLE_RISE`] above the tolerance
/// (an acceptance cap: a bound above it is not taken). In the stitch each bound is taken
/// once: a proved bound holds whatever the edge's tolerance, and bounding again at each
/// raised tolerance only coarsens the fit (gen1108 edge 9 climbed 2.48e-5, 2.97e-5, ...
/// 5.83e-5 in eight such rounds, for one trim bounded at 2.48e-5). A joined edge covers
/// everything it lies on: a trim set by an edit raised the tolerance when it was set
/// (`keep_trim_covered`), but a trim the operation was given is bounded only here
/// (`primitive.api_primitives` gen1108: a line 5.5e8 long, proved within its tolerance of
/// 1e-5 of its trimless plane face, with a trim bounded at 2.8e-5 under that tolerance).
/// A trim whose bound is not enclosed, or is past the B-rep check's limit
/// ([`within_edge_tolerance_limit`]), is left as upstream leaves it (UNPROVED; stricter
/// than [`cover_joined_faces`], which takes a face bound past the limit where it is seen).
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id; those of [`trim_deviation_bound`].
fn cover_raised_trims(k: &Kernel, b: &mut Brep, e: EdgeId, within: bool) -> Result<()> {
    let tol = b.edge(e)?.tolerance;
    let cap = if within {
        f64::INFINITY
    } else {
        tol * (1.0 + SETTLE_RISE) * (1.0 + 4.0 * f64::EPSILON)
    };
    let mut reach = tol;
    for &x in &b.edge(e)?.edgeuses {
        let Some(trim) = b.edgeuse(x)?.uv_trim_curve.as_ref() else {
            continue;
        };
        if let Some(bound) = raised_trim_bound(k, b, x, trim, tol, within)? {
            // (UNPROVED fallback: a bound past the B-rep check's limit is left as upstream
            // leaves it, with no sampled gate as [`cover_joined_faces`] has for a face; after a
            // raise past the limit no bound above the raised tolerance is taken, and a trim
            // whose bound is above it stays uncovered)
            if bound.is_finite()
                && bound > reach
                && bound <= cap
                && within_edge_tolerance_limit(b, bound)
            {
                reach = bound;
            }
        }
    }
    if reach > tol {
        crate::topology::edge::set_tolerance(b, e, reach, true, true)?;
    }
    Ok(())
}

/// The proved bound of the UV trim `trim` of `eu` ([`trim_deviation_bound`] at the fit `tol`,
/// shown within `tol` where `within`; in full otherwise, except that a bound within `tol` that
/// the trim's structure gives at once, whatever the fit, is taken as it is
/// ([`structured_trim_deviation_bound`]: the trim is covered either way, and the bisection it
/// spares is the cost #20373 removed), for [`cover_raised_trims`]. A UV line is bounded by
/// [`line_trim_bound`]. `None` where it is not enclosed (a UV line on another surface).
///
/// # Errors
///
/// Those of [`trim_deviation_bound`].
pub fn raised_trim_bound(
    k: &Kernel,
    b: &Brep,
    eu: EdgeuseId,
    trim: &Curve,
    tol: f64,
    within: bool,
) -> Result<Option<f64>> {
    let reach = if within { tol } else { 0.0 };
    let over = [reach, f64::INFINITY];
    let CurveKind::Line(l) = trim.kind() else {
        if within && !k.uncertified() && tol.is_finite() && tol >= 0.0 {
            if let Some(bound) = plane_affine_trim_bound_ref(b, eu, trim, tol)? {
                if bound <= tol {
                    k.check_cancelled(OP)?;
                    k.work_counters.add_trim_deviation_bound();
                    return Ok(Some(bound));
                }
            }
        }
        if !within {
            if let Some(at_once) = structured_trim_deviation_bound(k, b, eu, trim)? {
                if at_once <= tol {
                    return Ok(Some(at_once));
                }
            }
        }
        // "Certify geometry" off (`Kernel::uncertified`): a trim whose sampled distance from
        // the edge is within half of `tol` is covered by it, not proved (twice what is seen is
        // the distance taken, as `keep_trim_covered` takes it, #25181). One seen past that, or
        // not sampled, is proved as with the setting on, so every raise is the proved one.
        if k.uncertified() {
            if let Some(seen) = sampled_trim_gap(k, b, eu, trim)? {
                if 2.0 * seen <= tol {
                    return Ok(Some(2.0 * seen));
                }
            }
        }
        // (its only caller, `cover_raised_trims`, raises past `tol` alone: any bound at most
        // `tol` is alike to it, so the bisection may leap, [`trim_deviation_bound_with`])
        return trim_deviation_bound_with(k, b, eu, trim, tol, over, None, true, true, None);
    };
    if within && tol.is_finite() && tol >= 0.0 {
        if let Some(bound) = plane_affine_line_bound_ref(b, eu, l, tol)? {
            if bound <= tol {
                k.check_cancelled(OP)?;
                k.work_counters.add_trim_deviation_bound();
                return Ok(Some(bound));
            }
        }
    }
    line_trim_bound(k, b, eu, l, tol, over)
}

/// Not upstream (#18166): [`trim_deviation_bound`] of the UV line `l`, a trim of `eu`, at the
/// fit `fit` and with its `[enough, over]`. A UV line is evaluated analytically, so its points
/// can be off its NURB's by its rounding: [`trim_deviation_bound`] refuses it as it stands. It
/// is bounded as its NURB, plus how far the line's analytic evaluation can be from that NURB in
/// UV ([`line_evaluation_slack`]) carried to the surface where it is a plane
/// ([`plane_uv_lipschitz`]). The NURB's bound is shown within `enough` less that slack, so a
/// bound found within it still leaves the line within `enough` up to its rounding. `None`
/// where it is not enclosed (a UV line on another surface).
///
/// # Errors
///
/// Those of [`trim_deviation_bound`].
fn line_trim_bound(
    k: &Kernel,
    b: &Brep,
    eu: EdgeuseId,
    l: &crate::curve::line::Line,
    fit: f64,
    [enough, over]: [f64; 2],
) -> Result<Option<f64>> {
    if fit.is_finite() && fit >= 0.0 && enough.is_finite() && enough > 0.0 {
        if let Some(bound) = plane_affine_line_bound_ref(b, eu, l, enough.min(over))? {
            if bound <= enough && bound <= over {
                k.check_cancelled(OP)?;
                k.work_counters.add_trim_deviation_bound();
                return Ok(Some(bound));
            }
        }
    }
    let Some((nurb, slack)) = line_trim_data(b, eu, l)? else {
        return Ok(None);
    };
    // (the NURB's bound is shown within `enough` less the slack, so that a bound found within
    // it still leaves the line within `enough` up to its rounding)
    let enough = ((enough - slack) * (1.0 - 4.0 * f64::EPSILON)).max(0.0);
    let Some(x) = trim_deviation_bound(k, b, eu, &Curve::from(nurb), fit, [enough, over], None)?
    else {
        return Ok(None);
    };
    let bound = if slack == 0.0 {
        x
    } else {
        (x + slack) * (1.0 + 4.0 * f64::EPSILON)
    };
    Ok(bound.is_finite().then_some(bound))
}

/// The NURB and the surface-space slack of a UV line. No fit tolerance is
/// used until both are available.
fn line_trim_data(
    b: &Brep,
    eu: EdgeuseId,
    line: &crate::curve::line::Line,
) -> Result<Option<(BSplineCurve, f64)>> {
    use crate::query::curve_surface_gap::{line_evaluation_slack, plane_uv_lipschitz};
    let Some(fu) = faceuse(b, eu)? else {
        return Ok(None);
    };
    let Some(f) = faceuse_face(b, fu)? else {
        return Ok(None);
    };
    let Some(surface) = b.face(f)?.surface.as_ref() else {
        return Ok(None);
    };
    let nurb = line.base_with_nurb()?.into_owned();
    let cpts = nurb.control_points()?.to_vec();
    let Some(d) = line_evaluation_slack(line, true) else {
        return Ok(None);
    };
    let Some(lip) = plane_uv_lipschitz(surface, &cpts, d) else {
        return Ok(None);
    };
    let slack = lip * d * (1.0 + 4.0 * f64::EPSILON);
    Ok(Some((nurb, slack)))
}

/// Not upstream (#18166): raises each vertex of `e` to cover its distance to the ends of all
/// its edges, after the cover raised `e` ([`cover_joined_faces`]): a vertex stands for the
/// ends of its edges, and the stitch's joins can leave an edge's end farther from its vertex
/// than the vertex's tolerance (`heal.stitch_p1` `cov_tjunc9_into_shell`: a vertex 1.02 from
/// the end of an edge the stitch joined, under a tolerance of 1.1e-3). Each distance is the
/// evaluated end point's distance plus the evaluation's error, bounded per coordinate from
/// the curve's own data ([`Curve::point_error_bound`]: its control points, not the size of
/// the point it returns) times `√3`, each step rounded up. An end not evaluated, or with no
/// such bound, raises nothing.
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id.
fn cover_vertex_ends(k: &Kernel, b: &mut Brep, e: EdgeId) -> Result<()> {
    let (v0, v1) = crate::topology::edge::start_end_vertices(b, e)?;
    let mut vertices: Vec<crate::topology::VertexId> = Vec::new();
    for v in [v0, v1].into_iter().flatten() {
        if !vertices.contains(&v) {
            vertices.push(v);
        }
    }
    for v in vertices {
        // (an end not evaluated, or with no bound on its evaluation's error, raises
        // nothing: the vertex is left as upstream leaves it for that end)
        let reach = crate::topology::vertex::edge_end_reach(k, b, v)?;
        if reach > b.vertex(v)?.tolerance {
            crate::topology::vertex::set_tolerance(b, v, reach, true, true)?;
        }
    }
    Ok(())
}

/// The faces of `e` none of whose uses of `e` holds a UV trim, in the order of the edge's uses.
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id.
fn trimless_faces(b: &Brep, e: EdgeId) -> Result<Vec<FaceId>> {
    let mut faces: Vec<(FaceId, bool)> = Vec::new();
    for &x in &b.edge(e)?.edgeuses {
        let Some(fu) = faceuse(b, x)? else {
            continue;
        };
        let Some(f) = faceuse_face(b, fu)? else {
            continue;
        };
        let trimmed = b.edgeuse(x)?.uv_trim_curve.is_some();
        match faces.iter_mut().find(|(g, _)| *g == f) {
            Some(slot) => slot.1 |= trimmed,
            None => faces.push((f, trimmed)),
        }
    }
    Ok(faces
        .into_iter()
        .filter(|(_, trimmed)| !trimmed)
        .map(|(f, _)| f)
        .collect())
}

/// Not upstream (#18166): of each edge of `edges`, the faces it holds no UV trim on whose
/// proved distance from its curve, bounded at its tolerance ([`edge_face_gap_bound`] with the
/// tolerance as fit and target), is within that tolerance. [`keep_trimless_faces_covered`]
/// keeps them covered across an edit of the faces' surfaces.
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id; those of [`edge_face_gap_bound`].
pub(crate) fn covered_trimless_faces(
    k: &Kernel,
    b: &Brep,
    edges: &[EdgeId],
) -> Result<Vec<(EdgeId, FaceId)>> {
    let mut out = Vec::new();
    for &e in edges {
        let tol = b.edge(e)?.tolerance;
        for f in trimless_faces(b, e)? {
            if matches!(edge_face_gap_bound(k, b, e, f, tol, [tol, tol])?, Some(g) if g <= tol) {
                out.push((e, f));
            }
        }
    }
    Ok(out)
}

/// Not upstream (#20373): raises each edge of `edges` (the edges a stitch joined,
/// [`crate::topology::brep::p5`]'s `StitchRaises`) that holds a UV trim to cover its
/// trims ([`cover_raised_trims`]), and, where that raised it, its vertices the ends of their
/// edges ([`cover_vertex_ends`]). It runs after the stitch's orientation, which rewrites the
/// trims of the surfaces it reverses: a UV line trim, bounded with the slack of its analytic
/// evaluation, comes out of it a B-spline without that slack (`primitive.api_primitives`
/// gen1108 edges 0 to 3: 3.29e-5 to 3.90e-5 on the lines, 3.13e-5 to 3.54e-5 on the trims
/// the body ends with). A joined edge covers everything it lies on; before #20373 its trims
/// were covered only through a face raise, which a face bound proved within the tolerance no
/// longer makes (gen1108 edges 6, 9 and 15), and an edge the join itself raised
/// (`UpdateObjectTolerance`) but no face bound did had them covered nowhere. An edge a face
/// bound raised is covered again here, on its final trims. An edge that is gone, or whose
/// cover fails (other than unported or cancelled), is left as it stands. So is an edge of more
/// than [`SEWN_EDGE_KNOTS`] knots while a file's import sews a part that
/// [`has_very_long_edges`]: the import holds such an edge to its trims by their sampled distance
/// when they are set ([`trim_raise_distance`]), because proving them took hours
/// (tangency-labs/solidcraft#37409).
///
/// # Errors
///
/// The kernel's unported and cancelled statuses.
pub(crate) fn cover_joined_trims(k: &Kernel, b: &mut Brep, edges: &[EdgeId]) -> Result<()> {
    for &e in edges {
        if k.caches.sample_long_trim_raise
            && ignored(edge_knots(b, e))?.is_some_and(|knots| knots > SEWN_EDGE_KNOTS)
        {
            continue;
        }
        ignored(cover_joined_edge_trims(k, b, e))?;
    }
    Ok(())
}

/// [`cover_joined_trims`] of one edge. A raise is settled as [`settle_face_bounds`] settles a
/// face's: each trim bound is cut to a thousandth of the fit, the fit after a raise is the
/// raised tolerance, and at it a bound can come out a rounding above the one found before
/// (gen1108 edge 0: 3.12378e-5 at the fit 1e-5, 3.12542e-5 at the fit 3.12378e-5), so after a
/// raise the cover is taken again, each bound in full at the raised tolerance and taken only
/// up to [`SETTLE_RISE`] above it (a heuristic cap; a bound refused leaves the edge at the
/// tolerance proved before), for at most
/// [`SETTLE_ROUNDS`] rounds, until it raises no further. Each bound is proved, so each raise
/// covers a proved distance. A raise is kept only where the raised edge's tube
/// ([`edge_tube_reaches`](crate::topology::brep::validation::edge_tube_reaches)) and each
/// vertex ball it grew ([`vertex_ball_reaches`](crate::topology::brep::validation::vertex_ball_reaches))
/// are proved not to reach topology they do not bound: otherwise the edge and its vertices
/// keep the tolerances they came with, the gap left for validation to see, as before #20373.
/// They keep them too where any step after the snapshot fails: the error is returned with
/// the old tolerances put back, so no raise stays without its reach proof.
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id; those of [`cover_raised_trims`],
/// [`cover_vertex_ends`] and the reach proofs' unported and cancelled statuses.
fn cover_joined_edge_trims(k: &Kernel, b: &mut Brep, e: EdgeId) -> Result<()> {
    let rec = b.edge(e)?;
    let before = rec.tolerance;
    let mut trimmed = false;
    for &x in &rec.edgeuses {
        trimmed |= b.edgeuse(x)?.uv_trim_curve.is_some();
    }
    if !trimmed {
        return Ok(());
    }
    // (the edge's vertices and their tolerances, put back if the raise is withheld)
    let (v0, v1) = crate::topology::edge::start_end_vertices(b, e)?;
    let mut ends: Vec<(crate::topology::VertexId, f64)> = Vec::new();
    for v in [v0, v1].into_iter().flatten() {
        if !ends.iter().any(|&(w, _)| w == v) {
            ends.push((v, b.vertex(v)?.tolerance));
        }
    }
    // (any error once the edge may be raised puts the old tolerances back before it is
    // returned: no raise is kept without the reach proof, #20373 review r4)
    let restore = |b: &mut Brep| -> Result<()> {
        b.edge_mut(e)?.tolerance = before;
        for &(v, was) in &ends {
            b.vertex_mut(v)?.tolerance = was;
        }
        Ok(())
    };
    match raise_joined_edge(k, b, e, before, &ends) {
        Ok(true) => Ok(()),
        Ok(false) => restore(b),
        Err(err) => {
            restore(b)?;
            Err(err)
        }
    }
}

/// The raise of [`cover_joined_edge_trims`]: covers the trims of `e` (tolerance `before`,
/// its end vertices and their tolerances `ends`) and its vertex ends, and answers whether
/// the raise may be kept: `true` where nothing was raised or neither the edge's tube nor
/// a raised vertex's ball may reach topology it does not bound (a proof that fails counts
/// as reaching).
///
/// # Errors
///
/// Those of [`cover_raised_trims`], [`cover_vertex_ends`] and the reach proofs' unported
/// and cancelled statuses.
fn raise_joined_edge(
    k: &Kernel,
    b: &mut Brep,
    e: EdgeId,
    before: f64,
    ends: &[(crate::topology::VertexId, f64)],
) -> Result<bool> {
    for round in 0..SETTLE_ROUNDS {
        let was = b.edge(e)?.tolerance;
        cover_raised_trims(k, b, e, round == 0)?;
        if b.edge(e)?.tolerance <= was {
            break;
        }
    }
    if b.edge(e)?.tolerance <= before {
        return Ok(true);
    }
    cover_vertex_ends(k, b, e)?;
    let mut reaches = ignored(crate::topology::brep::validation::edge_tube_reaches(
        k, b, e,
    ))?
    .unwrap_or(true);
    for &(v, was) in ends {
        if !reaches && b.vertex(v)?.tolerance > was {
            reaches = ignored(crate::topology::brep::validation::vertex_ball_reaches(
                k, b, v,
            ))?
            .unwrap_or(true);
        }
    }
    Ok(!reaches)
}

/// Not upstream (#18166): keeps each edge of `covered` ([`covered_trimless_faces`]) covering
/// its face after an edit that rewrote the face's surface without moving it
/// (`OrientTrimmedSurfaces` reverses a surface: its knots are reflected, with rounding), where
/// the edge is still on the face and still holds no trim there: the face's bound, which
/// comes out a rounding apart on the rewritten surface (`heal.stitch_p1` `cov_tjunc11_stitch`
/// edge 12: 1.0687382852519145e-5 before the stitch's orientation, 1.0687382852519804e-5
/// after it), is settled at the edge's tolerance ([`settle_face_bounds`]), up to twice the
/// tolerance the edge had (a bound past that is no rounding, and is left as upstream leaves
/// it).
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id; those of [`edge_face_gap_bound`].
pub(crate) fn keep_trimless_faces_covered(
    k: &Kernel,
    b: &mut Brep,
    covered: &[(EdgeId, FaceId)],
) -> Result<()> {
    let mut edges: Vec<EdgeId> = Vec::new();
    for &(e, _) in covered {
        if !edges.contains(&e) {
            edges.push(e);
        }
    }
    for e in edges {
        if b.edge(e).is_err() {
            continue;
        }
        let now = trimless_faces(b, e)?;
        let cap = 2.0 * b.edge(e)?.tolerance;
        let faces: Vec<(FaceId, f64)> = covered
            .iter()
            .filter(|&&(x, f)| x == e && now.contains(&f))
            .map(|&(_, f)| (f, cap))
            .collect();
        settle_face_bounds(k, b, e, &faces)?;
    }
    Ok(())
}

/// The most rounds [`settle_face_bounds`] takes.
const SETTLE_ROUNDS: usize = 8;

/// Not upstream (#20373): how far above the tolerance `t` a bound taken in full at the fit `t`
/// may come out in a settle round of [`cover_joined_edge_trims`] and still be taken: an
/// acceptance cap, a heuristic, not a proved limit. Each round rebuilds the bound at its own
/// fit (the floor is [`TRIM_BOUND_FLOOR`] times the fit), so it bounds a different function
/// from the one the round before proved within `t`, and nothing proves how far above `t` a
/// bound at the coarser fit may come out: the stitch's cover, bounding again at each raise,
/// climbed gen1108 edge 9 from 2.48e-5 to 5.83e-5 in eight rounds. The cap admits the
/// rounding-sized rises the settle is for (gen1108 edge 0: 3.12378e-5 at the fit 1e-5,
/// 3.12542e-5 at the fit 3.12378e-5, a rise of 5e-4) and refuses the larger ones. It is safe
/// either way: every bound taken is proved, and a bound refused leaves the edge at the
/// tolerance it has, which covers the bound proved in the round before (round 0 takes its
/// bounds uncapped). The [`SETTLE_ROUNDS`] rounds raise by at most 1.6 % together.
const SETTLE_RISE: f64 = 2.0e-3;

/// Not upstream (#18166): after a raise of `e`, makes its tolerance cover each face of
/// `faces` (each with a bound past which it is not raised) by the face's own bound, as that
/// bound comes out at the raised tolerance: the bound is cut to a thousandth of the fit, and the
/// fit after the raise is the raised tolerance ([`edge_face_gap_bound`] with the tolerance as
/// both fit and target), at which a bound can come out a rounding above the one found before
/// (the bisection stops at a coarser floor). Raised again to such a bound (below the
/// face's cap: for a joined face the B-rep check's edge tolerance limit, or past it the
/// sampled gate's reach, [`cover_joined_faces`]; the one [`keep_trimless_faces_covered`]
/// gives) for at most
/// [`SETTLE_ROUNDS`] rounds; each bound is proved, so each raise covers a proved distance.
///
/// # Errors
///
/// Those of [`edge_face_gap_bound`].
fn settle_face_bounds(k: &Kernel, b: &mut Brep, e: EdgeId, faces: &[(FaceId, f64)]) -> Result<()> {
    for _ in 0..SETTLE_ROUNDS {
        let mut raised = false;
        for &(f, reach) in faces {
            let tol = b.edge(e)?.tolerance;
            match edge_face_gap_bound(k, b, e, f, tol, [tol, f64::INFINITY])? {
                Some(again) if again.is_finite() && again > tol && again < reach => {
                    crate::topology::edge::set_tolerance(b, e, again, true, true)?;
                    raised = true;
                }
                _ => {}
            }
        }
        if !raised {
            break;
        }
    }
    Ok(())
}

/// Not upstream (#18166): a proved bound on the distance from `e`'s curve over its interval to
/// the surface of its face `f` (`curve_face_gap_bound_within`, cut to a thousandth of `fit` as
/// [`trim_deviation_bound`], and until shown within `within` where it is; a bound whose end
/// values pass `over` may be infinite), plus the rounding of a line's analytic evaluation
/// against its NURBS data (`line_evaluation_slack`); `None` where it is not enclosed or the
/// curve is not a B-spline, an ellipse or a line.
///
/// # Errors
///
/// Those of `curve_face_gap_bound_within`.
pub fn edge_face_gap_bound(
    k: &Kernel,
    b: &Brep,
    e: EdgeId,
    f: FaceId,
    fit: f64,
    [within, over]: [f64; 2],
) -> Result<Option<f64>> {
    let rec = b.edge(e)?;
    let Some(curve) = rec.curve.as_ref() else {
        return Ok(None);
    };
    curve_face_gap_bound(k, b, (curve, &rec.interval), f, fit, [within, over])
}

/// [`edge_face_gap_bound`] for `curve` over `interval`, which need not be an edge's own: a
/// proved bound on their distance to the surface of face `f`, with a line's evaluation
/// slack; `None` where it is not enclosed or the curve is not a B-spline, an ellipse or a
/// line. Not upstream (#21898: [`crate::topology::vertex::carry_far_edge_ends`] bounds the
/// span an edit adds before it sets it).
///
/// # Errors
///
/// Those of `curve_face_gap_bound_within`.
pub(crate) fn curve_face_gap_bound(
    k: &Kernel,
    b: &Brep,
    (curve, interval): (&Curve, &Extent1d),
    f: FaceId,
    fit: f64,
    [within, over]: [f64; 2],
) -> Result<Option<f64>> {
    let line;
    let (bs, slack) = match curve.kind() {
        CurveKind::BSpline(bs) => (bs, 0.0),
        CurveKind::Ellipse(el) => (el.base(), 0.0),
        CurveKind::Line(l) => {
            line = l.base_with_nurb()?;
            let Some(slack) = crate::query::curve_surface_gap::line_evaluation_slack(l, false)
            else {
                return Ok(None);
            };
            (&*line, slack)
        }
        _ => return Ok(None),
    };
    let ivl = *interval;
    // (the caller only asks whether the bound is within `within`)
    let enough = within / (1.0 + 4.0 * f64::EPSILON) - slack;
    let gap = crate::query::curve_surface_gap::curve_face_gap_bound_within(
        k,
        b,
        f,
        bs,
        [ivl.min(), ivl.max()],
        TRIM_BOUND_FLOOR * fit,
        [enough, over],
    )?;
    Ok(gap.map(|g| (g + slack) * (1.0 + 4.0 * f64::EPSILON)))
}

/// Not upstream (#18162): a proved upper bound on how far the image of `trim` (a UV trim of
/// `eu`, on the edge's parameter) on the surface of `eu`'s face lies from the edge's curve,
/// over the edge's interval ([`trim_image_gap_bound`]): the distance `SetUVTrimCurve` raises
/// the edge tolerance to cover. `None` when the bound is not enclosed (the caller then keeps
/// upstream's distance) or the edge use has no face, surface, edge or curve.
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id; the kernel's unported and cancelled statuses.
///
/// A bound above `over` is `Some(f64::INFINITY)`, found without bounding the rest of the trim
/// ([`trim_image_gap_bound_up_to`]): every caller only compares such a bound with `over`, and
/// on a surface with a dense net the full bound of a trim far off its edge costs many times
/// more (a union in the `crashes/2992` rig case took 153 s instead of 43 s). A bound at most
/// `enough` is any proved bound up to `enough` ([`trim_image_gap_bound_within`]): every caller
/// treats all such bounds alike, and tightening a trim that lies well within its tolerance on
/// a dense net is what made the same union take 274 s instead of 3.5 s.
///
/// `fit` is the tolerance the trim is fitted at ([`fit_tolerance`]): the bound is cut to a
/// thousandth of it ([`TRIM_BOUND_FLOOR`]). It is not the edge's tolerance, which the healer
/// raises to cover a gap without changing the fit: a bound at that tolerance would give a
/// trim made at the same fit a different raise on a healed edge than on one at the
/// tolerance before the gap cover (`Fillet/sphere_plane.smb`, by 7e-8 of it).
///
/// [`trim_image_gap_bound`]: crate::query::curve_surface_gap::trim_image_gap_bound
/// [`trim_image_gap_bound_up_to`]: crate::query::curve_surface_gap::trim_image_gap_bound_up_to
/// [`trim_image_gap_bound_within`]: crate::query::curve_surface_gap::trim_image_gap_bound_within
pub fn trim_deviation_bound(
    k: &Kernel,
    b: &Brep,
    eu: EdgeuseId,
    trim: &Curve,
    fit: f64,
    [enough, over]: [f64; 2],
    budget: Option<usize>,
) -> Result<Option<f64>> {
    trim_deviation_bound_with(
        k,
        b,
        eu,
        trim,
        fit,
        [enough, over],
        budget,
        true,
        false,
        None,
    )
}

/// Not upstream: [`trim_deviation_bound`] with `[enough, f64::INFINITY]` and a budget, for a
/// caller that may have no use for a bound past `enough`: `needed` is asked once the trim is
/// seen past it, and where it says no, the trim is not bounded further (`None`): a bound past
/// `enough` is cut as far as the bisection goes. Where it says yes, the bound is the same number.
///
/// # Errors
///
/// Those of [`trim_deviation_bound`] and of `needed`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn trim_deviation_bound_if_needed(
    k: &Kernel,
    b: &Brep,
    eu: EdgeuseId,
    trim: &Curve,
    fit: f64,
    enough: f64,
    budget: usize,
    needed: crate::query::curve_surface_gap::Needed<'_>,
) -> Result<Option<f64>> {
    let limits = [enough, f64::INFINITY];
    trim_deviation_bound_with(
        k,
        b,
        eu,
        trim,
        fit,
        limits,
        Some(budget),
        true,
        false,
        Some(needed),
    )
}

/// Not upstream: whether [`trim_deviation_bound`] with `[tol; 2]` and no budget is at most
/// `tol`, the one thing a caller asks of it, without bisecting a trim shown past `tol`
/// ([`crate::query::curve_surface_gap::trim_image_gap_within`]).
///
/// # Errors
///
/// Those of [`trim_deviation_bound`].
pub(crate) fn trim_deviation_within(
    k: &Kernel,
    b: &Brep,
    eu: EdgeuseId,
    trim: &Curve,
    fit: f64,
    tol: f64,
) -> Result<bool> {
    if fit.is_finite() && fit >= 0.0 && tol.is_finite() && tol >= 0.0 {
        if let Some(bound) = plane_affine_trim_bound_ref(b, eu, trim, tol)? {
            if bound <= tol {
                k.check_cancelled(OP)?;
                k.work_counters.add_trim_deviation_bound();
                return Ok(true);
            }
        }
    }
    let Some((e, surface)) = trim_pair_surface(b, eu)? else {
        return Ok(false);
    };
    let edge_rec = b.edge(e)?;
    let Some(curve) = edge_rec.curve.as_ref() else {
        return Ok(false);
    };
    k.work_counters.add_trim_deviation_bound();
    crate::query::curve_surface_gap::trim_image_gap_within(
        k,
        &surface,
        curve,
        trim,
        [edge_rec.interval.min(), edge_rec.interval.max()],
        TRIM_BOUND_FLOOR * fit,
        tol,
    )
}

fn trim_deviation_bound_exact(
    k: &Kernel,
    b: &Brep,
    eu: EdgeuseId,
    trim: &Curve,
    fit: f64,
    [enough, over]: [f64; 2],
    budget: Option<usize>,
) -> Result<Option<f64>> {
    trim_deviation_bound_with(
        k,
        b,
        eu,
        trim,
        fit,
        [enough, over],
        budget,
        false,
        false,
        None,
    )
}

fn trim_deviation_bound_with(
    k: &Kernel,
    b: &Brep,
    eu: EdgeuseId,
    trim: &Curve,
    fit: f64,
    [enough, over]: [f64; 2],
    budget: Option<usize>,
    any_within_enough: bool,
    leap: bool,
    needed: Option<crate::query::curve_surface_gap::Needed<'_>>,
) -> Result<Option<f64>> {
    if any_within_enough && fit.is_finite() && fit >= 0.0 && enough.is_finite() && enough >= 0.0 {
        if let Some(bound) = plane_affine_trim_bound_ref(b, eu, trim, enough.min(over))? {
            if bound <= enough && bound <= over {
                k.check_cancelled(OP)?;
                k.work_counters.add_trim_deviation_bound();
                return Ok(Some(bound));
            }
        }
    }
    let Some((e, surface)) = trim_pair_surface(b, eu)? else {
        return Ok(None);
    };
    let edge_rec = b.edge(e)?;
    let Some(curve) = edge_rec.curve.as_ref() else {
        return Ok(None);
    };
    let ivl = edge_rec.interval;
    // (below a thousandth of the fit tolerance a tighter bound changes nothing)
    let floor = TRIM_BOUND_FLOOR * fit;
    k.work_counters.add_trim_deviation_bound();
    if let (Some(needed), Some(budget)) = (needed, budget) {
        crate::query::curve_surface_gap::trim_image_gap_bound_if_needed(
            k,
            &surface,
            curve,
            trim,
            [ivl.min(), ivl.max()],
            floor,
            enough,
            budget,
            needed,
        )
    } else if any_within_enough {
        crate::query::curve_surface_gap::trim_image_gap_bound_within_any(
            k,
            &surface,
            curve,
            trim,
            [ivl.min(), ivl.max()],
            floor,
            [enough, over],
            budget,
            leap,
        )
    } else {
        crate::query::curve_surface_gap::trim_image_gap_bound_within(
            k,
            &surface,
            curve,
            trim,
            [ivl.min(), ivl.max()],
            floor,
            [enough, over],
            budget,
        )
    }
}

/// Not upstream (WR-450, #18923): [`trim_deviation_bound`] at equal parameters
/// ([`trim_same_parameter_gap_bound_within`]): a proved bound on how far the image of the UV
/// trim `trim` of `eu` at each parameter of its edge's interval is from the edge curve's point
/// at that parameter, so also how far the two parameters slip. `fit`, `enough`, `over` and
/// `budget` mean what they mean there. `None` where the pair has no exact data to bound it
/// from (no surface or curve, or as [`trim_same_parameter_gap_bound_within`] says);
/// `Some(f64::INFINITY)` where it has but the gap is not enclosed.
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id; the kernel's unported and cancelled statuses.
///
/// [`trim_same_parameter_gap_bound_within`]: crate::query::curve_surface_gap::trim_same_parameter_gap_bound_within
pub(crate) fn trim_same_parameter_deviation_bound(
    k: &Kernel,
    b: &Brep,
    eu: EdgeuseId,
    trim: &Curve,
    fit: f64,
    [enough, over]: [f64; 2],
    budget: Option<usize>,
) -> Result<Option<f64>> {
    if !k.uncertified() && fit.is_finite() && fit >= 0.0 && enough.is_finite() && enough >= 0.0 {
        if let Some(bound) = analytic_affine_trim_bound_ref(b, eu, trim, enough.min(over))? {
            if bound <= enough && bound <= over {
                k.check_cancelled(OP)?;
                k.work_counters.add_trim_deviation_bound();
                return Ok(Some(bound));
            }
        }
    }
    let Some((e, surface)) = trim_pair_surface(b, eu)? else {
        return Ok(None);
    };
    let edge_rec = b.edge(e)?;
    let Some(curve) = edge_rec.curve.as_ref() else {
        return Ok(None);
    };
    let ivl = edge_rec.interval;
    // "Certify geometry" off (`Kernel::uncertified`): twice the largest gap sampled at equal
    // parameters is the bound taken, where it is within `enough`, as the setting takes a trim's
    // sampled distance (`keep_trim_covered`, #25181). A trim seen past half of `enough`, or not
    // sampled, is proved as with the setting on, so every bound past it is the proved one.
    if k.uncertified() {
        if let Some(seen) = sampled_same_parameter_gap(k, &surface, curve, trim, &ivl)? {
            if 2.0 * seen <= enough {
                return Ok(Some(2.0 * seen));
            }
        }
    }
    let floor = TRIM_BOUND_FLOOR * fit;
    k.work_counters.add_trim_deviation_bound();
    crate::query::curve_surface_gap::trim_same_parameter_gap_bound_within(
        k,
        &surface,
        curve,
        trim,
        [ivl.min(), ivl.max()],
        floor,
        [enough, over],
        budget,
    )
}

/// Not upstream (#20373): the bound of the UV trim `trim` of `eu` that its structure gives at
/// once, whatever the fit ([`crate::query::curve_surface_gap::structured_trim_image_gap_bound`],
/// the one [`trim_deviation_bound`] takes first where it is within `enough`); `None` where the
/// trim has no such structure.
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id; the kernel's unported and cancelled statuses.
pub fn structured_trim_deviation_bound(
    k: &Kernel,
    b: &Brep,
    eu: EdgeuseId,
    trim: &Curve,
) -> Result<Option<f64>> {
    let Some((e, surface)) = trim_pair_surface(b, eu)? else {
        return Ok(None);
    };
    let edge_rec = b.edge(e)?;
    let Some(curve) = edge_rec.curve.as_ref() else {
        return Ok(None);
    };
    let ivl = edge_rec.interval;
    crate::query::curve_surface_gap::structured_trim_image_gap_bound(
        k,
        &surface,
        curve,
        trim,
        [ivl.min(), ivl.max()],
    )
}

/// Zero-clone borrow counterpart of [`trim_pair_surface`] for read-only analytic plane checks
/// that never evaluate trimmed face ownership.
fn trim_pair_surface_ref(b: &Brep, eu: EdgeuseId) -> Result<Option<(EdgeId, &Surface)>> {
    let (Some(e), Some(fu)) = (edge(b, eu)?, faceuse(b, eu)?) else {
        return Ok(None);
    };
    let Some(f) = faceuse_face(b, fu)? else {
        return Ok(None);
    };
    let (Some(_), Some(surface)) = (b.edge(e)?.curve.as_ref(), b.face(f)?.surface.as_ref()) else {
        return Ok(None);
    };
    Ok(Some((e, surface)))
}

/// Zero-clone certified plane-affine bound for a [`CurveKind::BSpline`] UV trim on `eu`
/// (planes only, avoiding `cone_net_residual_within` vs end-snap ruling asymmetry in
/// before/after tolerance-raise checks such as `keep_trim_covered`).
fn plane_affine_trim_bound_ref(
    b: &Brep,
    eu: EdgeuseId,
    trim: &Curve,
    target: f64,
) -> Result<Option<f64>> {
    if !matches!(trim.kind(), CurveKind::BSpline(_)) {
        return Ok(None);
    }
    let Some((e, surface)) = trim_pair_surface_ref(b, eu)? else {
        return Ok(None);
    };
    let edge_rec = b.edge(e)?;
    let Some(curve) = edge_rec.curve.as_ref() else {
        return Ok(None);
    };
    let ivl = edge_rec.interval;
    Ok(
        crate::query::curve_surface_gap::plane_affine_trim_gap_bound(
            surface,
            curve,
            trim,
            [ivl.min(), ivl.max()],
            target,
        ),
    )
}

/// Zero-clone certified analytic-affine bound (planes and constant-sweep cone rulings) for a
/// [`CurveKind::BSpline`] UV trim on `eu` in same-parameter checks.
fn analytic_affine_trim_bound_ref(
    b: &Brep,
    eu: EdgeuseId,
    trim: &Curve,
    target: f64,
) -> Result<Option<f64>> {
    if !matches!(trim.kind(), CurveKind::BSpline(_)) {
        return Ok(None);
    }
    let Some((e, surface)) = trim_pair_surface_ref(b, eu)? else {
        return Ok(None);
    };
    let edge_rec = b.edge(e)?;
    let Some(curve) = edge_rec.curve.as_ref() else {
        return Ok(None);
    };
    let ivl = edge_rec.interval;
    Ok(
        crate::query::curve_surface_gap::analytic_affine_trim_gap_bound(
            surface,
            curve,
            trim,
            [ivl.min(), ivl.max()],
            target,
        ),
    )
}

/// Zero-clone certified plane-affine bound for a UV [`Line`] trim on `eu`.
fn plane_affine_line_bound_ref(
    b: &Brep,
    eu: EdgeuseId,
    line: &crate::curve::line::Line,
    target: f64,
) -> Result<Option<f64>> {
    let Some((e, surface)) = trim_pair_surface_ref(b, eu)? else {
        return Ok(None);
    };
    let edge_rec = b.edge(e)?;
    let Some(curve) = edge_rec.curve.as_ref() else {
        return Ok(None);
    };
    let ivl = edge_rec.interval;
    Ok(
        crate::query::curve_surface_gap::plane_affine_line_trim_gap_bound(
            surface,
            curve,
            line,
            [ivl.min(), ivl.max()],
            target,
        ),
    )
}

/// The distance of the trim `trim` of `eu` from its edge where a closed form gives it and
/// where it is largest ([`crate::query::curve_surface_gap::closed_trim_gap`]: a straight edge
/// on a plane, or a circle parallel to one); `None` where it gives none.
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id; the kernel's unported and cancelled statuses.
fn closed_trim_gap(
    k: &Kernel,
    b: &Brep,
    eu: EdgeuseId,
    trim: &Curve,
) -> Result<Option<crate::query::curve_surface_gap::GapEnclosure>> {
    let Some((e, surface)) = trim_pair_surface_ref(b, eu)? else {
        return Ok(None);
    };
    let edge_rec = b.edge(e)?;
    let Some(curve) = edge_rec.curve.as_ref() else {
        return Ok(None);
    };
    let ivl = edge_rec.interval;
    crate::query::curve_surface_gap::closed_trim_gap(
        k,
        surface,
        curve,
        trim,
        [ivl.min(), ivl.max()],
    )
}

/// The edge of `eu` and a copy of its face's surface without owner, as the drops use (its
/// evaluations do not trim to the face), for [`trim_deviation_bound`] and
/// [`structured_trim_deviation_bound`]; `None` where `eu` has no edge, face, surface or edge
/// curve.
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id; those of the surface's copy.
fn trim_pair_surface(b: &Brep, eu: EdgeuseId) -> Result<Option<(EdgeId, Surface)>> {
    let (Some(e), Some(fu)) = (edge(b, eu)?, faceuse(b, eu)?) else {
        return Ok(None);
    };
    let Some(f) = faceuse_face(b, fu)? else {
        return Ok(None);
    };
    // (an edge without a curve is `None` before the surface is copied, as before the copy
    // moved here: a copy that fails is then no error)
    let (Some(_), Some(surface)) = (b.edge(e)?.curve.as_ref(), b.face(f)?.surface.as_ref()) else {
        return Ok(None);
    };
    let mut surface = surface.clone_for_evaluation()?;
    let _ = surface.set_owner(None::<ObjectRef>);
    Ok(Some((e, surface)))
}

/// The fraction of the fit tolerance below which [`trim_deviation_bound`] stops tightening.
const TRIM_BOUND_FLOOR: f64 = 1.0e-3;

/// [`get_or_create_uv_trim_curve`] of an edge use that has a UV trim curve (its own or
/// its mate's), which reads the B-rep only; `None` without one.
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id.
pub(crate) fn existing_uv_trim_curve(
    b: &Brep,
    eu: EdgeuseId,
    want_dist: bool,
) -> Result<Option<UvTrimCurveFetch>> {
    // get cached UVTrimCurve (if any)
    if uv_trim_curve(b, eu)?.0.is_none() {
        return Ok(None);
    }
    let mut out = UvTrimCurveFetch {
        status: Ok(()),
        dist_to_surf: -1.0,
        deviation: -1.0,
    };
    // prevent infinite loop - only ask for FaceEdge Gap if it already exists (so it is
    // read, not calculated)
    if want_dist && crate::topology::edgeuse::p1::is_max_edge_face_gap_init(b, eu)? {
        let gap = crate::topology::edgeuse::p1::cached_max_edge_face_gap(b, eu)?;
        out.dist_to_surf = gap.map_or(0.0, |g| g.gap_3d);
    }
    // `m_pDropCurveFail` itself, not `GetDropCurveFail()`: the record of this edge
    // use only (`SetUVTrimCurve` nulls the non-owner's)
    if let Some(f) = b.edgeuse(eu)?.drop_curve_fail.as_deref() {
        if let Some(stop) = f.outcome.stop() {
            out.status = Err(SolidError::topology(
                OP,
                TopologyFailure::DropFailed { stop },
            ));
        }
    }
    Ok(Some(out))
}

// ---- EvaluateBinormal -------------------------------------------------------------------

/// Two solutions that both lie on a seam: the first one's parameters (`sols.len() == 2 &&
/// IsOnSeam(first) && IsOnSeam(second)`); `None` otherwise.
fn seam_pair_uv(
    k: &Kernel,
    surface: &Surface,
    sols: &[crate::geom::solution_array::Solution<NoObject>],
) -> Result<Option<Point2>> {
    let [first, second] = sols else {
        return Ok(None);
    };
    let uv0 = Point2::new(first.start.param(0)?, first.start.param(1)?);
    if !surface.is_on_seam(k, uv0, None)?.on_seam {
        return Ok(None);
    }
    let uv1 = Point2::new(second.start.param(0)?, second.start.param(1)?);
    if !surface.is_on_seam(k, uv1, None)?.on_seam {
        return Ok(None);
    }
    Ok(Some(uv0))
}

/// The position and the first two derivatives of a curve evaluation (zero-filled where
/// the evaluation returned fewer).
fn pv3(v: &[Vec3]) -> [Vec3; 3] {
    let at = |i: usize| v.get(i).copied().unwrap_or(Vec3::new(0.0, 0.0, 0.0));
    [at(0), at(1), at(2)]
}

/// The optional outputs of [`evaluate_binormal`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BinormalOptions {
    /// `pOptUVVector`: also compute the surface parameter direction of the binormal
    /// ([`BinormalUv::uv_vector`]).
    pub want_uv_vector: bool,
}

/// [`evaluate_binormal`]'s result with the optional parameter direction.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BinormalUv {
    /// The binormal point, binormal, tangent, face use normal and surface parameters.
    pub eval: BinormalEval,
    /// `pOptUVVector`: the (not unitised) parameter direction of the binormal
    /// (`ComputeParamDirection`), when asked.
    pub uv_vector: Option<Vec2>,
}

/// The binormal point and vector at `parameter` on an edge use: a 3D point on the edge
/// and a unit vector perpendicular to the face use normal and the edge use tangent,
/// pointing into the face. With `use_3d_only` the edge point is dropped onto the surface
/// unless the edge use has a UV trim curve; without it a missing UV trim curve is
/// built first (`GetOrCreateUVTrimCurve`). A parameter outside the edge's interval is
/// snapped to it. Where the tangent or the binormal vanishes the tangent is taken from
/// the second derivative or from points stepped along the curve or the surface.
///
/// # Errors
///
/// `SM_ERR` (a `TopologyFailure`) for an edge use not in a loop, for no usable
/// tangent or binormal and when the edge point does not drop to the surface;
/// [`SolidError::NotFound`] for a dangling id; [`SolidError::InvalidInput`] where
/// upstream dereferences null; the evaluators' errors; [`SolidError::Unported`]
/// (module docs).
#[allow(clippy::too_many_lines)]
pub fn evaluate_binormal(
    k: &Kernel,
    b: &mut Brep,
    eu: EdgeuseId,
    parameter: f64,
    use_3d_only: bool,
    options: &BinormalOptions,
) -> Result<BinormalEval> {
    Ok(evaluate_binormal_uv(k, b, eu, parameter, use_3d_only, options)?.eval)
}

/// [`evaluate_binormal`] with the optional parameter direction.
///
/// # Errors
///
/// As [`evaluate_binormal`].
#[allow(clippy::too_many_lines)]
pub fn evaluate_binormal_uv(
    k: &Kernel,
    b: &mut Brep,
    eu: EdgeuseId,
    parameter: f64,
    use_3d_only: bool,
    options: &BinormalOptions,
) -> Result<BinormalUv> {
    evaluate_binormal_in(k, &mut b.into(), eu, parameter, use_3d_only, *options)
}

/// The same evaluation with edits deferred until a trim or face cache needs to be built.
#[allow(clippy::too_many_lines)]
pub(crate) fn evaluate_binormal_in(
    k: &Kernel,
    brep: &mut LazyBrep<'_>,
    eu: EdgeuseId,
    parameter: f64,
    use_3d_only: bool,
    options: BinormalOptions,
) -> Result<BinormalUv> {
    let b = brep.get();
    let mut parameter = parameter;
    let mut use_3d_only = use_3d_only;

    // check state - only Edgeuses in loops have a binormal vector
    if !crate::topology::edgeuse::p1::is_loop_edgeuse(b, eu)? {
        return Err(SolidError::topology(OP, TopologyFailure::EdgeUseNotInLoop));
    }

    let e = edge(b, eu)?.ok_or_else(|| null("EvaluateBinormal: edge use without edge"))?;

    // check state - dParameter not within Edge->Ivl
    if !b.edge(e)?.interval.contains_value(parameter, EFF_ZERO) {
        // inform the public - this is a bug and should be examined. A lot of these
        // calls seem to be coming from CurveOnClassify where Edges are found that stop
        // near but not on the Curve being classified. snap Param value to Edge->Ivl
        // endPoint
        parameter = b.edge(e)?.interval.clamp_value(parameter);
    }

    // locals
    let edge_ivl = b.edge(e)?.interval;
    let curve_3d = b
        .edge(e)?
        .curve
        .clone()
        // NER(p3DCurve)
        .ok_or_else(|| SolidError::topology(OP, TopologyFailure::EdgeWithoutCurve))?;
    let eu_orientation = orientation(b, eu)?;

    // Evaluate on the span inside the edge's own parameter interval so a sub-interval
    // edge meeting a C0 knot of a composite curve reads its own side of the kink:
    // `Curve::evaluate`'s `from_left` flag selects `knots::Side::Left` (`[u, u+)`, the
    // span starting at `u`) when `true` and `knots::Side::Right` (`(u-, u]`, the span
    // ending at `u`) when `false`, so the upper endpoint `edge_ivl.max()` needs `false`.
    let from_left = !(edge_ivl.length() > 0.0
        && (parameter - edge_ivl.max()).abs() <= EFF_ZERO * (1.0 + edge_ivl.max().abs()));
    let mut curve_pv = pv3(&curve_3d.evaluate(k, parameter, 1, from_left, true)?);

    // while tangent length is zero - step along curve looking for a nonDegenerate
    // tangent direction
    let mut steps: u64 = 0;
    while curve_pv
        .get(1)
        .copied()
        .unwrap_or(Vec3::UNDEF)
        .length_squared()
        < EFF_ZERO_SQ
        && steps < 10
    {
        steps += 1;

        // First: check second derivative. If it's not zero, then its direction is what
        // the first deriv's direction will be as soon as we leave the singularity.
        // [bd, 13 Sep 05]

        // Try eval from right
        curve_pv = pv3(&curve_3d.evaluate(k, parameter, 2, true, true)?);
        if curve_pv[2].length_squared() >= EFF_ZERO_SQ {
            // assume 2nd deriv points pos at edge beg where parameterization is
            // expected to be increasing and neg at edge ends where parameterization is
            // expected to be decreasing
            curve_pv[1] = if edge_ivl.mid() > parameter {
                curve_pv[2]
            } else {
                -curve_pv[2]
            };
            break;
        }

        // Else try eval from left
        curve_pv = pv3(&curve_3d.evaluate(k, parameter, 2, false, true)?);
        if curve_pv[2].length_squared() >= EFF_ZERO_SQ {
            curve_pv[1] = if edge_ivl.mid() > parameter {
                curve_pv[2]
            } else {
                -curve_pv[2]
            };
            break;
        }

        // pick sequence of new param values progressively farther away from orig param
        let next_step = if steps % 2 == 0 {
            steps as f64 * EFF_ZERO_SQRT
        } else {
            steps as f64 * -EFF_ZERO_SQRT
        };
        let step_param = if edge_ivl.contains_value(parameter + next_step, 0.0) {
            parameter + next_step
        } else if edge_ivl.contains_value(parameter - next_step, 0.0) {
            parameter - next_step
        } else {
            return Err(SolidError::topology(
                OP,
                TopologyFailure::NoStepInsideInterval,
            ));
        };

        // evaluate unoriented curve at modified param value
        let pv2 = curve_3d.evaluate(k, step_param, 1, true, true)?;
        curve_pv[1] = pv2
            .get(1)
            .copied()
            .ok_or_else(|| null("curve evaluation"))?;
    } // end while tang vector length == 0.0 - seek nonDegenerate Tangent evals

    // Reverse orientation of curve tangent to conform to edgeuse tangent.
    if eu_orientation == OrientType::Opposite {
        curve_pv[1] = -curve_pv[1];
    }

    // face and surface locals
    let f = crate::topology::edgeuse::p1::face(b, eu)?
        .ok_or_else(|| null("EvaluateBinormal: edge use without face"))?;
    let face_rec = b.face(f)?;
    let face_surface = {
        // `SmEdgeuse::EvaluateBinormal` holds `pFace->GetSurface()` directly
        // (`SmEdgeuse.cpp:2875`), so the evaluation snapshot must retain the live
        // surface's owner, exact NURBS and shared cache slot instead of running
        // `Surface`'s copy constructor.
        face_rec
            .surface
            .as_ref()
            .ok_or_else(|| null("EvaluateBinormal: face without surface"))?
            .clone_for_evaluation()?
    };
    let domain = face_rec.uv_domain;
    let face_uv_orientation = {
        let fu = faceuse(b, eu)?.ok_or_else(|| null("EvaluateBinormal: no face use"))?;
        b.faceuse(fu)?.orientation
    };

    // If we already have a uv trim curve, then we can assume it's valid. [B556]
    let has_trim = uv_trim_curve(b, eu)?.0.is_some();
    let outcome = drop_curve_fail(b, eu)?.0.map(|f| f.outcome);

    // Work in UV Space when good pUVTrimCurve is available
    if has_trim && outcome.is_none_or(|o| !matches!(o, DropOutcome::Dropped | DropOutcome::Unset)) {
        use_3d_only = false;
    }

    // when trying to work in UVSpace - make sure to get a UVTrimCurve
    if !has_trim && !use_3d_only && outcome.is_none_or(|o| o != DropOutcome::Unset) {
        // Get our uv trim curve. Create it if necessary. [B438] Note: a bit of a
        // hack. (Besides the non-const cast.) CreateUVTrimCurve() can call this method
        // (EvaluateBinormal), which would seem to invite infinite recursion. However,
        // that method calls this one only with bUse3DOnly set to TRUE, so this will
        // never happen. (status ignored upstream, passed on by the fork)
        //
        // Not upstream (tangency-labs/solidcore#3399): a trim built here that would raise its
        // edge is fitted again tightly (`Caches::refit_raising_trims`, [`refit_raising_trim`]),
        // as a boolean's cover test fits its trims. Fitted at the edge's own tolerance, the
        // trim lies anywhere within that tolerance of the edge, and `SetUVTrimCurve` raises the
        // edge to twice its distance: an r1 fillet's stitch over a box union's corner
        // (`issue_17896_plane_line_trims_are_not_copied`) raised a 4e-5 edge to 6.54e-5 for a
        // trim fitted 3.27e-5 from it, and kept 4e-5 where the same fit came out 1.97e-5 away;
        // which of the two the fit gives turns on the last bits of the edge's geometry.
        let refit = k.caches.refit_raising_trims.replace(true);
        let fetch = get_or_create_uv_trim_curve(k, brep.get_mut()?, eu, false, false, true);
        k.caches.refit_raising_trims.set(refit);
        let fetch = fetch?;
        fetch.status?;
    }
    let b = brep.get();
    let uv_trim: Option<Curve> = uv_trim_curve(b, eu)?.0.cloned();

    // the face's surface; its owner is cleared (a copy, `solve_surface`) only around
    // `GlobalPointSolve` and `IsOnSeam` below, as upstream's `SmTemporaryChangeValue`
    // scope does
    let surface = face_surface;

    let mut uv = Point2::UNDEF;
    let mut got_uv = false;
    let edge_tol = b.edge(e)?.tolerance;

    // eval pUVTrimCurve on clamped param values and clamp resulting uv point
    if let Some(trim) = uv_trim.as_ref() {
        // clamp the parameter value
        parameter = trim.natural_interval().clamp_value(parameter);

        // compute UVTrimCurve Point and clamp that to SurfaceDomain
        let pnt = trim.evaluate_point(k, parameter)?;
        uv = domain.clamp_point(Point2::new(pnt.x, pnt.y));
        got_uv = true;

        // Double check the validity of this uv point.
        let tol = edge_tol * 2.0;
        if tol > 0.0 {
            // Allow for the 3d curve point being off the surface. (It happens.) Check
            // the dist from the 3d curve point to the surface normal.
            // (status ignored upstream, passed on by the fork)
            let (this_srf_pt, this_su, this_sv) =
                surface.evaluate_1st_derivatives(k, uv, false, false)?;

            // try a cheap eval for surface normal
            let mut this_norm = this_su.cross(this_sv);
            let len = this_norm.length();
            if len > crate::surface::surface::p2::normal_limit() {
                this_norm /= len;
            } else {
                // when cheap is degenerate - try expensive normal eval (status ignored
                // upstream, passed on by the fork; sThisNorm is returned unitized)
                this_norm = surface.evaluate_normal(
                    k,
                    uv,
                    crate::nurbs::knots::Side::Right,
                    crate::nurbs::knots::Side::Right,
                )?;
            }

            // When minDist(surfacePt/surfaceNorm line, EdgePoint) < dTol - use the UV
            // point
            let gap = curve_pv[0] - this_srf_pt;
            let dot = gap.dot(this_norm);
            let norm_pt = this_srf_pt + dot * this_norm;

            got_uv = norm_pt.closer_than(tol, curve_pv[0]);

            // When edge point is too far from surface normal line, try a LocalSolve
            // using sUV as a guess. (Much cheaper than GlobalPointSolve, next.)
            if !got_uv {
                let (found, sol_uv, sol_value) =
                    surface_local_point_solve(k, &surface, &domain, curve_pv[0], uv)?;
                got_uv = found;
                if got_uv && sol_value > tol {
                    got_uv = false;
                }
                if got_uv {
                    uv = sol_uv;
                }
            }
        } // end if double-checking result of pUVTrimCurve (dTol > 0)
    } // end if have pUVTrimCurve

    // arrive here with or without a sUV point marking the face point for the given edge
    // point. May have a sUV point if(bUse3DOnly == TRUE) and UVTrimPoint projected to
    // surface was close to edge point.

    // when the edgePoint isn't matched to a surface sUV point
    if !got_uv {
        // Drop edge point to surface to get uv point.
        let mut tol = edge_tol;

        // get and lock the surface cache (of the face's surface: its owner is cleared
        // only below)
        face_surface_cache(k, brep.get_mut()?, f)?;

        // Turn off point testing so GlobalPointSolve() will keep all point solutions
        // without classifying the solution point against the trim boundaries
        // (`global_point_solve_point_test_off`; the boundary-curve flag is not
        // modelled, module docs). Use surface's domain instead of Face's domain.
        let srf_domain = surface.natural_uv_domain_with_nurb(k)?;

        // This 'turns off point testing' when GPS does not use the cache (a copy of
        // the surface without owner stands for upstream's temporary change)
        let mut solve_surface = surface.clone();
        let _ = solve_surface.set_owner(None::<ObjectRef>);

        // Find Surface sUV point for EdgePoint
        let mut solutions = solve_surface.global_point_solve_point_test_off::<NoObject>(
            k,
            Some(NoObject),
            &srf_domain,
            SolverOperation::Minimize,
            curve_pv[0],
            tol,
            None,
            SolutionRequested::All,
        )?;
        if solutions.is_empty() {
            // try again with a bigger tolerance
            tol *= 1000.0;
            solutions = solve_surface.global_point_solve_point_test_off::<NoObject>(
                k,
                Some(NoObject),
                &srf_domain,
                SolverOperation::Minimize,
                curve_pv[0],
                tol,
                None,
                SolutionRequested::All,
            )?;
        } // end no solutions check

        let sols = solutions.as_slice();
        if sols.is_empty() {
            // We should now have a UV curve, so use it unless indicated otherwise.
            if use_3d_only {
                // no hope - can't get edge point to project to surface
                return Err(SolidError::topology(OP, TopologyFailure::NoFootOnSurface));
            }
            // get sUVTrimCurve
            let trim = match uv_trim_curve(brep.get(), eu)?.0.cloned() {
                Some(c) => c,
                None => {
                    // (See Hack warning, above.) SER, then NER
                    create_uv_trim_curve(k, brep.get_mut()?, eu, false, None)?.curve
                }
            };

            // set sUV based on sUVTrimCurve eval clamped to surface domain
            parameter = trim.natural_interval().clamp_value(parameter);
            let pnt = trim.evaluate_point(k, parameter)?;
            uv = domain.clamp_point(Point2::new(pnt.x, pnt.y));
        } else if let [sol] = sols {
            // the solution is the sUV point
            uv = Point2::new(sol.start.param(0)?, sol.start.param(1)?);
        } else if let Some(seam_uv) = seam_pair_uv(k, &solve_surface, sols)? {
            // If on a seam, doesn't matter which we use, the normal vector will be the
            // same. either solution can be the sUVPoint and we have no way of telling
            // which to choose
            uv = seam_uv;
        } else {
            // Multiple solutions or not seam: let sUV be the solution closest to the
            // EdgePoint
            let mut min_dist = BIG_DOUBLE;
            for sol in sols {
                let uv2 = Point2::new(sol.start.param(0)?, sol.start.param(1)?);
                let dist = sol.start.solution_value;
                if dist < min_dist {
                    min_dist = dist;
                    uv = uv2;
                }
            }
        }
    } // end no pUVTrimCurve to use to get a surface uv point branch

    // State: we have the surface parameter in sUV.

    // get oriented Faceuse Normal vector and Binormal, which is Normal <cross> edge
    // tangent
    let mut normal = Vec3::new(0.0, 0.0, 0.0);
    let mut binormal = Vec3::new(0.0, 0.0, 0.0);

    // Deal with potential discontinuities in the curve or surface. If we get a zero
    // binormal, try small step-offs. [230227_crease]
    let crv_step = edge_ivl.length() / 1000.0;
    let srf_step = domain.size() / 1000.0;
    let mut step_uv = uv;
    let tol_uv = srf_step.x.min(srf_step.y) / 2.0;

    // Don't re-evaluate the curve step-offs on each surface iteration.
    let mut crv_eval_lo: Option<Vec3> = None;
    let mut crv_eval_hi: Option<Vec3> = None;

    // Loop over four step-off directions on the surface. In each iteration, try two
    // curve step-offs.
    for ii in 0..5_u32 {
        match ii {
            1 => step_uv = Point2::new(uv.x + srf_step.x, uv.y),
            2 => step_uv = Point2::new(uv.x - srf_step.x, uv.y),
            3 => step_uv = Point2::new(uv.x, uv.y + srf_step.y),
            4 => step_uv = Point2::new(uv.x, uv.y - srf_step.y),
            _ => {}
        }

        // If the step puts us outside the basic domain, don't use it. (But if the input
        // uv is out, skipping it could skip everything.)
        if ii > 0 && !domain.contains_point(step_uv, tol_uv) {
            continue;
        }

        normal = surface.evaluate_normal(
            k,
            step_uv,
            crate::nurbs::knots::Side::Left,
            crate::nurbs::knots::Side::Left,
        )?;

        if face_uv_orientation == OrientType::Opposite {
            normal = -normal;
        }

        // let binormal = crossProduct(Faceuse->Normal, Edgeuse->Normal). A person
        // walking along the Edgeuse from Start to End will have the interior of the
        // face to his lefthand side.
        binormal = normal.cross(curve_pv[1]);

        if binormal.length_squared() > EFF_ZERO_SQ {
            break; // we're good.
        }

        // when Binormal is zero length - try curve eval just below given param point
        if edge_ivl.min() < parameter - crv_step {
            if crv_eval_lo.is_none() {
                let pv = curve_3d.evaluate(k, parameter - crv_step, 1, true, true)?;
                crv_eval_lo = pv.get(1).copied();
            }
            curve_pv[1] = crv_eval_lo.ok_or_else(|| null("curve evaluation"))?;

            // Reverse orientation of curve tangent to conform to edgeuse tangent.
            if eu_orientation == OrientType::Opposite {
                curve_pv[1] = -curve_pv[1];
            }

            binormal = normal.cross(curve_pv[1]);

            if binormal.length_squared() > EFF_ZERO_SQ {
                break; // we're good.
            }
        }

        // when binormal is still zero length - try curve eval just above given param
        // point
        if edge_ivl.max() > parameter + crv_step {
            if crv_eval_hi.is_none() {
                let pv = curve_3d.evaluate(k, parameter + crv_step, 1, true, true)?;
                crv_eval_hi = pv.get(1).copied();
            }
            curve_pv[1] = crv_eval_hi.ok_or_else(|| null("curve evaluation"))?;

            // Reverse orientation of curve tangent to conform to edgeuse tangent.
            if eu_orientation == OrientType::Opposite {
                curve_pv[1] = -curve_pv[1];
            }

            binormal = normal.cross(curve_pv[1]);

            if binormal.length_squared() > EFF_ZERO_SQ {
                break; // we're good.
            }
        }
    } // end loop on surface-evaluation step-offs.

    // give up if binormal is still zero
    if binormal.length_squared() < EFF_ZERO_SQ {
        return Err(SolidError::topology(OP, TopologyFailure::BinormalStaysZero));
    }

    // normalize the return vector
    binormal = binormal.unitize_or_z();

    // store optional output values (ComputeParamDirection: status ignored upstream,
    // passed on by the fork)
    let uv_vector = if options.want_uv_vector {
        Some(surface.compute_param_direction(k, uv, binormal)?)
    } else {
        None
    };

    Ok(BinormalUv {
        eval: BinormalEval {
            point: curve_pv[0],
            binormal,
            tangent: curve_pv[1],
            face_normal: normal,
            uv,
        },
        uv_vector,
    })
}

// ---- NormalizedEvaluate -----------------------------------------------------------------

/// The outputs of [`normalized_evaluate`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NormalizedEval {
    /// `rPoint`: the UV point (`z = 0`) or the XYZ point along the edge use.
    pub point: Point3,
    /// `*pOptFirstDeriv`: the first derivative along the edge use (with
    /// `want_first_deriv`).
    pub first_deriv: Option<Vec3>,
}

/// The evaluation of `curve` over `ivl` at the oriented normalised parameter.
fn eval_on_curve(
    k: &Kernel,
    curve: &Curve,
    ivl: &Extent1d,
    orient: OrientType,
    normalized_parameter: f64,
    want_first_deriv: bool,
) -> Result<NormalizedEval> {
    // invert parameter for opposite running Edgeuses
    let mut oriented_param = normalized_parameter;
    if orient == OrientType::Opposite {
        oriented_param = 1.0 - oriented_param;
    }

    // get requested evaluation
    if want_first_deriv {
        let pv = curve.evaluate(k, ivl.evaluate(oriented_param), 1, true, true)?;
        let p = *pv
            .first()
            .ok_or_else(|| null("NormalizedEvaluate: no point"))?;
        let mut d = *pv
            .get(1)
            .ok_or_else(|| null("NormalizedEvaluate: no tangent"))?;

        // invert tangents for opposite running Edgeuses
        if orient == OrientType::Opposite {
            d = -d;
        }
        Ok(NormalizedEval {
            point: p,
            first_deriv: Some(d),
        })
    } else {
        Ok(NormalizedEval {
            point: curve.evaluate_point(k, ivl.evaluate(oriented_param))?,
            first_deriv: None,
        })
    }
}

/// `NormalizedEvaluate`: the edge use evaluated at the normalised parameter `0..1`
/// (orientation accounted for): in UV space (`parameter_space`, evaluating the UV trim
/// curve, built first when missing and `ok_to_make_uv_trim_curve`; without one the 3D
/// point is evaluated and dropped to the surface) or in 3D (the edge curve).
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id; [`SolidError::InvalidInput`] where
/// upstream dereferences null; `SM_ERR` for a point that does not drop to the surface;
/// the evaluators' errors; [`SolidError::Unported`] (module docs).
#[allow(clippy::too_many_arguments)]
pub fn normalized_evaluate(
    k: &Kernel,
    b: &mut Brep,
    eu: EdgeuseId,
    normalized_parameter: f64,
    parameter_space: bool,
    want_first_deriv: bool,
    ok_to_make_uv_trim_curve: bool,
) -> Result<NormalizedEval> {
    if !(parameter_space && ok_to_make_uv_trim_curve) {
        return normalized_evaluate_read_only(
            k,
            b,
            eu,
            normalized_parameter,
            parameter_space,
            want_first_deriv,
        );
    }
    orientation(b, eu)?;
    // fetch or create UVTrimCurve (status ignored; the outputs are for the
    // suspicious-result debug check)
    let _ = get_or_create_uv_trim_curve(k, b, eu, true, true, true)?;
    evaluate_with_trim(k, b, eu, normalized_parameter, want_first_deriv)
}

/// [`normalized_evaluate`] in UV space with `ok_to_make_uv_trim_curve` of an edge use
/// whose UV trim curve exists (its own or its mate's): the same evaluation, reading the
/// B-rep only.
///
/// # Errors
///
/// As [`normalized_evaluate`]; [`SolidError::PreparationRequired`] where the edge use
/// has no UV trim curve (nothing is made).
pub(crate) fn normalized_evaluate_existing_uv(
    k: &Kernel,
    b: &Brep,
    eu: EdgeuseId,
    normalized_parameter: f64,
    want_first_deriv: bool,
) -> Result<NormalizedEval> {
    orientation(b, eu)?;
    if existing_uv_trim_curve(b, eu, true)?.is_none() {
        return Err(SolidError::PreparationRequired { operation: OP });
    }
    evaluate_with_trim(k, b, eu, normalized_parameter, want_first_deriv)
}

/// The UV evaluation of [`normalized_evaluate`] once the edge use's UV trim curve is
/// fetched (shared by [`normalized_evaluate_existing_uv`]).
fn evaluate_with_trim(
    k: &Kernel,
    b: &Brep,
    eu: EdgeuseId,
    normalized_parameter: f64,
    want_first_deriv: bool,
) -> Result<NormalizedEval> {
    on_own_surfaces(evaluate_fetched(
        k,
        b,
        eu,
        normalized_parameter,
        true,
        want_first_deriv,
        &own_surface(b),
    ))
}

/// [`normalized_evaluate`] without making a UV trim curve (`ok_to_make_uv_trim_curve`
/// false), which only reads the B-rep: the UV trim curve the edge use has, else its 3D
/// point dropped to the surface.
///
/// # Errors
///
/// As [`normalized_evaluate`].
pub fn normalized_evaluate_read_only(
    k: &Kernel,
    b: &Brep,
    eu: EdgeuseId,
    normalized_parameter: f64,
    parameter_space: bool,
    want_first_deriv: bool,
) -> Result<NormalizedEval> {
    on_own_surfaces(normalized_evaluate_reading(
        k,
        b,
        eu,
        normalized_parameter,
        parameter_space,
        want_first_deriv,
        &own_surface(b),
    ))
}

/// [`normalized_evaluate_read_only`] reading the face surface it drops onto through
/// `surface` (for face `f`: `Some` of the face's surface, or `Some(None)` for a face
/// without one); `Ok(None)` when `surface` gives no answer (`None`) for the face.
///
/// # Errors
///
/// As [`normalized_evaluate`].
pub(crate) fn normalized_evaluate_reading<'s, S: Fn(FaceId) -> Option<Option<&'s Surface>>>(
    k: &Kernel,
    b: &'s Brep,
    eu: EdgeuseId,
    normalized_parameter: f64,
    parameter_space: bool,
    want_first_deriv: bool,
    surface: &S,
) -> Result<Option<NormalizedEval>> {
    if parameter_space {
        orientation(b, eu)?;
        // fetch UVTrimCurve, making none (status ignored; the outputs are for the
        // suspicious-result debug check)
        let _ = existing_uv_trim_curve(b, eu, true)?;
    }
    evaluate_fetched(
        k,
        b,
        eu,
        normalized_parameter,
        parameter_space,
        want_first_deriv,
        surface,
    )
}

/// The face surfaces of `b` itself, for [`evaluate_fetched`].
fn own_surface<'s>(b: &'s Brep) -> impl Fn(FaceId) -> Option<Option<&'s Surface>> + 's {
    move |f| Some(b.face(f).ok().and_then(|face| face.surface.as_ref()))
}

/// The evaluation on the B-rep's own surfaces ([`own_surface`]), which always answer.
fn on_own_surfaces(r: Result<Option<NormalizedEval>>) -> Result<NormalizedEval> {
    r?.ok_or_else(|| SolidError::port_invariant(OP, "NormalizedEvaluate read no face surface"))
}

/// [`normalized_evaluate`] once its UV trim curve is fetched (or made), reading the face
/// surface it drops onto through `surface`; `Ok(None)` when `surface` gives no answer.
fn evaluate_fetched<'s, S: Fn(FaceId) -> Option<Option<&'s Surface>>>(
    k: &Kernel,
    b: &'s Brep,
    eu: EdgeuseId,
    normalized_parameter: f64,
    parameter_space: bool,
    want_first_deriv: bool,
    surface: &S,
) -> Result<Option<NormalizedEval>> {
    let orient = orientation(b, eu)?;

    // when looking for parameter space evaluations let p3dOrUVCurve = UVTrimCurve
    if parameter_space {
        if let Some(trim) = uv_trim_curve(b, eu)?.0 {
            let ivl = trim.natural_interval();
            return eval_on_curve(
                k,
                trim,
                &ivl,
                orient,
                normalized_parameter,
                want_first_deriv,
            )
            .map(Some);
        }
        {
            {
                // Could do: If a uv trim curve cannot be created, then evalute in 3d
                // and drop to the surface. And don't forget pOptFirstDeriv.

                // Evaluate in 3d, then drop to surface.
                let three_d = normalized_evaluate_3d(
                    k,
                    b,
                    eu,
                    orient,
                    normalized_parameter,
                    want_first_deriv,
                )?;
                let f = crate::topology::edgeuse::p1::face(b, eu)?
                    .ok_or_else(|| null("NormalizedEvaluate: edge use without face"))?;
                b.face(f)?;
                let Some(surf) = surface(f) else {
                    return Ok(None);
                };
                let surf = surf
                    // NER(pSurf)
                    .ok_or_else(|| SolidError::topology(OP, TopologyFailure::FaceWithoutSurface))?;
                let domain = surf.natural_uv_domain_with_nurb(k)?;
                let drop = surface_drop_point(k, surf, three_d.point, &domain)?;
                if !drop.found {
                    return Err(SolidError::topology(OP, TopologyFailure::NoFootOnSurface));
                }
                let uv = drop.uv;

                let mut first_deriv = None;
                if let Some(d3) = three_d.first_deriv {
                    // (status ignored upstream, passed on by the fork)
                    let (_, s_su, s_sv) = surf.evaluate_1st_derivatives(k, uv, false, false)?;
                    first_deriv = Some(match vec_lin_comb_two_vectors(s_su, s_sv, d3) {
                        Ok(d) => Vec3::new(d.x, d.y, 0.0),
                        Err(e) if e.is_unported_or_cancelled() => return Err(e),
                        Err(_) => {
                            // Probably a zero vector. Set that one to zero, the other to
                            // the dot product.
                            if s_su.length() < s_sv.length() {
                                Vec3::new(0.0, d3.dot(s_sv), 0.0)
                            } else {
                                Vec3::new(d3.dot(s_su), 0.0, 0.0)
                            }
                        }
                    });
                }

                // All done.
                return Ok(Some(NormalizedEval {
                    point: Vec3::new(uv.x, uv.y, 0.0),
                    first_deriv,
                }));
            }
        }
    }

    // xyzSpace - let p3dOrUVCurve = 3DCurve and sIvl = Edge domain.
    normalized_evaluate_3d(k, b, eu, orient, normalized_parameter, want_first_deriv).map(Some)
}

/// `NormalizedEvaluate(t, FALSE, ..)`: the edge curve evaluated at the oriented
/// normalised parameter.
fn normalized_evaluate_3d(
    k: &Kernel,
    b: &Brep,
    eu: EdgeuseId,
    orient: OrientType,
    normalized_parameter: f64,
    want_first_deriv: bool,
) -> Result<NormalizedEval> {
    // NER(pE)
    let e = edge(b, eu)?.ok_or_else(|| {
        Failure::new(
            OP,
            TopologyFailure::Defect {
                why: "the edge use names no edge; the kernel makes an edge's edge \
                    uses with the edge and deletes them with it",
            },
        )
        .with_status(SM_ERR_NULL_POINTER)
        .into_error()
    })?;
    let rec = b.edge(e)?;
    let curve = rec
        .curve
        .as_ref()
        // NER(p3dOrUVCurve)
        .ok_or_else(|| SolidError::topology(OP, TopologyFailure::EdgeWithoutCurve))?;
    eval_on_curve(
        k,
        curve,
        &rec.interval,
        orient,
        normalized_parameter,
        want_first_deriv,
    )
}

/// Not upstream (WR-543; the fork's tangency-labs/smlib@e36feb1, `sm_LongestDropRun`):
/// of a drop that came back in pieces (`DropAndTrimCurve` splits it where the curve
/// leaves the face's domain or crosses a seam), the longest run (in edge parameter) of
/// pieces that meet end to end, as one UV trim curve: the second starts at the edge
/// parameter where the first ends (`SM_ARE_SAME`) and at the same `(u, v)`, to within
/// the drop's UV tolerances (`tol_3d` over one plus the surface's derivative lengths)
/// and within the join's own end-to-end tolerance
/// ([`BSplineCurve::ends_meet_for_join`]). A run of several pieces is joined exactly
/// (`CreateByJoining`); no piece is reparameterized. `uv_curves` keeps the one run.
///
/// The join's test matters where the drop's UV tolerances are the looser ones (a large
/// `tol_3d` over a slow surface): pieces that end up to `u_tol` apart are not end to end,
/// and joining them fails (`segments not end to end`) instead of the longest piece being
/// kept. (Not in the fork, whose run test is the UV tolerances alone.)
///
/// # Errors
///
/// Those of the derivative lengths, the end evaluations and the join.
fn longest_drop_run(
    k: &Kernel,
    surface: &Surface,
    tol_3d: f64,
    uv_curves: &mut Vec<Curve>,
) -> Result<()> {
    if uv_curves.len() < 2 {
        return Ok(());
    }

    // UV tolerances proportional to the surface's 3d/UV mapping, as DropCurve's
    let speeds = crate::surface::surface::p7::approx_derivative_lengths(
        k,
        surface,
        &surface.natural_uv_domain_with_nurb(k)?,
    )?;
    let u_tol = tol_3d / (speeds.x + 1.0);
    let v_tol = tol_3d / (speeds.y + 1.0);

    // by the start of the edge interval each piece was dropped from
    uv_curves.sort_by(|a, b| {
        a.natural_interval()
            .min()
            .total_cmp(&b.natural_interval().min())
    });

    let pieces = core::mem::take(uv_curves);
    let mut ends = Vec::with_capacity(pieces.len());
    for piece in &pieces {
        let e = piece.ends(k)?;
        ends.push((piece.natural_interval(), e.start, e.end));
    }
    let mut best: Option<Curve> = None;
    let mut best_len = -1.0;
    let mut first = 0;
    while first < pieces.len() {
        // extend the run from `first` through every piece that meets the previous one
        let mut last = first;
        while let (Some(prev), Some(next)) = (ends.get(last), ends.get(last + 1)) {
            if !are_same(prev.0.max(), next.0.min())
                || (prev.2.x - next.1.x).abs() > u_tol
                || (prev.2.y - next.1.y).abs() > v_tol
                || !BSplineCurve::ends_meet_for_join(prev.2, next.1)
            {
                break;
            }
            last += 1;
        }

        // the run as one curve
        let run_pieces = pieces.get(first..=last).unwrap_or_default();
        let run = if let [one] = run_pieces {
            one.clone()
        } else {
            let mut segments = Vec::with_capacity(run_pieces.len());
            for piece in run_pieces {
                segments.push(b_spline_part(piece)?);
            }
            Curve::from(BSplineCurve::create_by_joining(&mut segments, None)?)
        };

        // keep the longest run
        let len = run.natural_interval().length();
        if len > best_len {
            best = Some(run);
            best_len = len;
        }
        first = last + 1;
    }
    uv_curves.extend(best);
    Ok(())
}

/// The B-spline data of a UV trim piece (an `SmBSplineCurve` kind: a B-spline, line or
/// conic; a line's NURB is made when it has none), as `CreateByJoining` reads it.
fn b_spline_part(c: &Curve) -> Result<BSplineCurve> {
    Ok(match c.kind() {
        CurveKind::BSpline(b) => b.clone(),
        CurveKind::Line(l) => l.base_with_nurb()?.into_owned(),
        CurveKind::Ellipse(e) => e.base().clone(),
        CurveKind::Hyperbola(h) => h.base().clone(),
        CurveKind::Parabola(p) => p.base().clone(),
        _ => return Err(null("CreateUVTrimCurve: a dropped piece is not a B-spline")),
    })
}

/// `SmEdgeuse::CalcSectorAngle`: the sector angle, in radians, from `eu` to its radial
/// edge use at the edge parameter `parameter` (in the edge's interval). The two
/// binormals are evaluated with `bUse3DOnly = FALSE` (a missing UV trim curve is built);
/// the angle between them is taken through the binormals' average when it lies inside
/// the sector from `eu`'s binormal round its face normal, otherwise its complement to a
/// whole turn. Where the average vanishes the angle between the binormals stands.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for an edge use without radial (upstream dereferences
/// null) or zero binormals (`AngleBetween`); those of [`evaluate_binormal`].
pub fn calc_sector_angle(k: &Kernel, b: &mut Brep, eu: EdgeuseId, parameter: f64) -> Result<f64> {
    let eu2 = crate::topology::edgeuse::p1::radial(b, eu)?.ok_or(SolidError::InvalidInput {
        operation: OP,
        reason: "CalcSectorAngle: edge use without radial",
    })?;

    // sBinormalAvg will always point into the acute angle between sBinormal1 and
    // sBinormal2. If sBinormalAvg IsInsideSector( sBinormal1, sNormal1, sBinormal2 ),
    // then the sector angle is the angle returned by AngleBetween. Else, the sector
    // angle is 2pi - AngleBetween.
    let first = evaluate_binormal(k, b, eu, parameter, false, &BinormalOptions::default())?;
    let second = evaluate_binormal(k, b, eu2, parameter, false, &BinormalOptions::default())?;
    let (binormal1, normal1, binormal2) = (first.binormal, first.face_normal, second.binormal);

    let mut angle = binormal1.angle_between(binormal2)?;

    let average = (binormal1 + binormal2) / 2.0;
    // If Unitize fails, then dAngle = pi
    if let Ok(average) = average.unitize() {
        if !average.is_inside_sector(binormal1, normal1, binormal2) {
            angle = crate::math::TWO_PI - angle;
        }
    }
    Ok(angle)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::det;
    use crate::topology::Edgeuse;

    fn lone() -> (Brep, EdgeuseId) {
        let mut b = Brep::new();
        let eu = b.add_edgeuse_record(Edgeuse::default()).unwrap();
        (b, eu)
    }

    /// A `sphere_no_pole` of radius 23.567 centred at `center` (built at the origin and moved
    /// there), each B-spline edge's tolerance set to 1e-5, with one trimmed use of each.
    fn sphere_edges(center: Point3) -> (Kernel, Brep, Vec<(EdgeId, EdgeuseId, Curve)>) {
        let mut k = Kernel::default();
        let mut b = crate::primitive::api_primitives::create_sphere_no_pole(&mut k, center, 23.567)
            .unwrap();
        let mut out = Vec::new();
        let edges: Vec<EdgeId> = b.edges().iter().map(|(e, _)| e).collect();
        for e in edges {
            let rec = b.edge(e).unwrap();
            if !matches!(
                rec.curve.as_ref().map(Curve::kind),
                Some(CurveKind::BSpline(_))
            ) {
                continue;
            }
            let Some((eu, trim)) = rec.edgeuses.iter().find_map(|&eu| {
                let t = b.edgeuse(eu).ok()?.uv_trim_curve.as_ref()?.clone();
                Some((eu, t))
            }) else {
                continue;
            };
            edge_set_tolerance(&mut b, e, 1e-5).unwrap();
            out.push((e, eu, trim));
        }
        (k, b, out)
    }

    /// gen1157's centre, about 8e8 from the origin.
    const FAR: Point3 = Point3::new(-423123980.82400393, -605023292.1569545, 445743038.3134029);

    /// #18166: at the origin a sphere's edges, given upstream's distance as 1 (so every
    /// enclosed bound below it is a lowering), are lowered below it.
    #[test]
    fn a_sphere_s_edges_are_lowered_to_their_bound() {
        let (k, mut b, edges) = sphere_edges(Point3::new(0.0, 0.0, 0.0));
        assert!(!edges.is_empty());
        for (_, eu, trim) in &edges {
            let raise = trim_raise_distance(&k, &mut b, *eu, trim, 1.0).unwrap();
            assert!(raise > 0.0 && raise < 1.0, "lowered, got {raise:e}");
        }
    }

    /// "Certify geometry" off: the same edges are lowered as with the proof, to twice their
    /// sampled distance from the trim (the distance returned is the sampled one, which
    /// `SetUVTrimCurve` doubles), and the tolerance that leaves covers the trim's proved bound.
    #[test]
    fn with_certify_off_a_sphere_s_edges_are_lowered_to_their_sampled_gap() {
        let (mut k, mut b, edges) = sphere_edges(Point3::new(0.0, 0.0, 0.0));
        assert!(!edges.is_empty());
        for (e, eu, trim) in &edges {
            let fit = fit_tolerance(&k, &mut b, *e).unwrap();
            let proved =
                trim_deviation_bound_exact(&k, &b, *eu, trim, fit, [0.0, f64::INFINITY], None)
                    .unwrap()
                    .unwrap();
            k.certify_geometry = false;
            let seen = super::sampled_trim_gap(&k, &b, *eu, trim).unwrap().unwrap();
            let raise = trim_raise_distance(&k, &mut b, *eu, trim, 1.0).unwrap();
            k.certify_geometry = true;
            assert_eq!(raise, seen);
            let tol = b.edge(*e).unwrap().tolerance;
            assert!(
                tol.max(2.0 * raise) >= proved,
                "left {:e} under the proved {proved:e}",
                tol.max(2.0 * raise)
            );
        }
    }

    /// "Certify geometry" off: a trim moved `3 T` off its edge (`T = 1e-5`), given upstream's
    /// distance `0.6 T` (a raise to `1.2 T`), raises the edge to twice its sampled distance,
    /// which covers the trim's proved bound: the shifted trim's gap is smooth, its samples see
    /// it within a small part of itself, and twice them is past it.
    #[test]
    fn with_certify_off_a_trim_off_its_edge_raises_it_past_its_proved_bound() {
        let (mut k, mut b, edges) = sphere_edges(Point3::new(0.0, 0.0, 0.0));
        let (e, eu, trim) = edges.first().cloned().expect("a sphere edge");
        let tol = b.edge(e).unwrap().tolerance;
        let fit = fit_tolerance(&k, &mut b, e).unwrap();
        // (the smallest shift `2^i 1e-10` along u that leaves the trim `3 T` away)
        let shifted = std::iter::successors(Some(1e-10_f64), |du| Some(2.0 * du))
            .take(60)
            .map(|du| {
                let mut moved = trim.clone_for_evaluation().unwrap();
                let mut p = Axis2Placement::IDENTITY;
                p.translate(Vec3::new(du, 0.0, 0.0));
                moved.transform(&k, &p, None).unwrap();
                moved
            })
            .find(|moved| {
                super::sampled_trim_gap(&k, &b, eu, moved)
                    .unwrap()
                    .is_some_and(|seen| seen > 3.0 * tol)
            })
            .expect("a shift of 3 T");
        let proved =
            trim_deviation_bound_exact(&k, &b, eu, &shifted, fit, [0.0, f64::INFINITY], None)
                .unwrap()
                .unwrap();
        k.certify_geometry = false;
        let seen = super::sampled_trim_gap(&k, &b, eu, &shifted)
            .unwrap()
            .unwrap();
        let raise = trim_raise_distance(&k, &mut b, eu, &shifted, 0.6 * tol).unwrap();
        assert_eq!(raise, seen);
        assert!(
            2.0 * raise >= proved,
            "raised to {:e} under {proved:e}",
            2.0 * raise
        );
    }

    /// "Certify geometry" off: a raise the sample would take past the record's 1 mm limit
    /// (twice the sampled gap past its zone limit, on an edge within it) is left to the proof,
    /// which keeps upstream's raise where it does not enclose the trim. (NIST `ctc_01`'s face 0
    /// offset by 2 mm: trims already on the moved face, 2 mm from their edges' curves, which
    /// the offset moves later, raised the edges to 4 mm and the body could not be read back.)
    #[test]
    fn with_certify_off_a_raise_past_the_record_s_limit_is_left_to_the_proof() {
        let (mut k, mut b, edges) = sphere_edges(Point3::new(0.0, 0.0, 0.0));
        // a body tolerance of 1e-2 lets the B-rep check take raises up to 10, past the record's
        // zone limit of 0.5
        crate::topology::brep::p2::set_tolerance(&k, &mut b, 1e-2, true, true).unwrap();
        let (e, eu, trim) = edges.first().cloned().expect("a sphere edge");
        let tol = b.edge(e).unwrap().tolerance;
        let zone_limit = crate::curve::from_parameters::zone_tolerance(
            crate::curve::from_parameters::MAX_TOLERANCE,
        );
        assert!(tol <= zone_limit);
        // (the smallest shift `2^i 1e-10` along u that leaves the trim more than half the zone
        // limit away: twice that is past it, and within the check's limit)
        let shifted = std::iter::successors(Some(1e-10_f64), |du| Some(2.0 * du))
            .take(60)
            .map(|du| {
                let mut moved = trim.clone_for_evaluation().unwrap();
                let mut p = Axis2Placement::IDENTITY;
                p.translate(Vec3::new(du, 0.0, 0.0));
                moved.transform(&k, &p, None).unwrap();
                moved
            })
            .find(|moved| {
                super::sampled_trim_gap(&k, &b, eu, moved)
                    .unwrap()
                    .is_some_and(|seen| 2.0 * seen > zone_limit)
            })
            .expect("a shift past half the record's zone limit");
        let seen = super::sampled_trim_gap(&k, &b, eu, &shifted)
            .unwrap()
            .unwrap();
        assert!(within_edge_tolerance_limit(&b, 2.0 * seen));
        let proved = trim_raise_distance(&k, &mut b, eu, &shifted, 0.6 * tol).unwrap();
        k.certify_geometry = false;
        let raise = trim_raise_distance(&k, &mut b, eu, &shifted, 0.6 * tol).unwrap();
        assert_eq!(
            raise, proved,
            "raised by {raise:e} where the proof raises by {proved:e} (seen {seen:e})"
        );
    }

    /// "Certify geometry" off: a trim whose image runs along its edge's curve but stops short of
    /// the curve's end (its parameters stretched over the edge's interval) is seen on the curve
    /// all along and off it only at that end. It raises the edge as the proof does, not by twice
    /// the end gap: the sampled raise is left to the proof there. (NIST `ctc_01`'s face 0 offset by
    /// 2 mm raised edges by such slips, mid-offset, where the proof keeps upstream's raise.)
    #[test]
    fn with_certify_off_a_trim_short_of_its_edge_s_end_is_raised_as_the_proof_raises_it() {
        let (mut k, mut b, edges) = sphere_edges(Point3::new(0.0, 0.0, 0.0));
        let (e, eu, trim) = edges.first().cloned().expect("a sphere edge");
        let tol = b.edge(e).unwrap().tolerance;
        let ivl = b.edge(e).unwrap().interval;
        let CurveKind::BSpline(spline) = trim.kind() else {
            panic!("a B-spline trim");
        };
        // the trim's parameters stretched by 1 / (1 - f) from the interval's start: over the
        // edge's interval its image is its own first 1 - f, so it stops short of the end; the
        // largest `f = 2^-i` that leaves the end more than `3 T` short and the raise to twice
        // that within the B-rep check's limit (past it the proof decides anyway)
        let stretched = |f: f64| {
            let mut nurb = spline.nurb_ref().unwrap().clone();
            let natural = trim.natural_interval();
            let hi = natural.min() + (natural.max() - natural.min()) / (1.0 - f);
            nurb.reparam(natural.min(), hi).unwrap();
            Curve::from(BSplineCurve::from_nurb(nurb, 2, false))
        };
        let short = std::iter::successors(Some(0.25_f64), |f| Some(0.5 * f))
            .take(58)
            .map(stretched)
            .filter(|c| c.natural_interval().min() <= ivl.min())
            .find(|c| {
                sampled_trim_gap_parts(&k, &b, eu, c)
                    .unwrap()
                    .is_some_and(|(along, ends)| {
                        along <= 0.6 * tol
                            && ends > 3.0 * tol
                            && within_edge_tolerance_limit(&b, 2.0 * ends)
                    })
            })
            .expect("a trim 3 T short of its edge's end, on the curve all along");
        let proved = trim_raise_distance(&k, &mut b, eu, &short, 0.6 * tol).unwrap();
        k.certify_geometry = false;
        let (_, ends) = sampled_trim_gap_parts(&k, &b, eu, &short).unwrap().unwrap();
        let raise = trim_raise_distance(&k, &mut b, eu, &short, 0.6 * tol).unwrap();
        assert_eq!(
            raise, proved,
            "raised by {raise:e} where the proof raises by {proved:e} (end gap {ends:e})"
        );
    }

    /// tangency-labs/solidcraft#42935: a trim whose last point is drawn back along it leaves its
    /// edge at equal parameters. Up to twice the zone tolerance it stays as it is; past that it is
    /// fitted again and runs with its edge within the zone, and the edge, its vertices and its
    /// other trims are as they were.
    #[test]
    fn a_trim_that_slipped_past_twice_the_zone_is_fitted_again() {
        let (k, mut b, edges) = sphere_edges(Point3::new(0.0, 0.0, 0.0));
        let (e, eu, trim) = edges.first().cloned().expect("a sphere edge");
        let mut zone = b.edge(e).unwrap().tolerance.max(b.tolerance());
        for f in crate::topology::edge::faces(&b, e, None).unwrap() {
            zone = zone.max(crate::topology::face::p2::tolerance(&b, f).unwrap());
        }
        let ends = crate::topology::edge::start_end_vertices(&b, e).unwrap();
        // the gap of every trim of the edge, and the tolerances
        let state = |b: &Brep| {
            let rec = b.edge(e).unwrap();
            let gaps: Vec<(EdgeuseId, f64)> = crate::topology::edge::edgeuses(b, e, None, None)
                .unwrap()
                .into_iter()
                .filter_map(|x| {
                    let t = b.edgeuse(x).unwrap().uv_trim_curve.as_ref()?;
                    let (_, surface) = trim_pair_surface(b, x).unwrap().unwrap();
                    let curve = rec.curve.as_ref().unwrap();
                    let gap = written_trim_gap(&k, &surface, curve, t, &rec.interval).unwrap();
                    Some((x, gap))
                })
                .collect();
            let vertices: Vec<f64> = [ends.0, ends.1]
                .into_iter()
                .flatten()
                .map(|v| b.vertex(v).unwrap().tolerance)
                .collect();
            (gaps, rec.tolerance, vertices)
        };
        // whose each other use's trim says it is: put back or left, it stays that use's
        let owners = |b: &Brep| -> Vec<_> {
            crate::topology::edge::edgeuses(b, e, None, None)
                .unwrap()
                .into_iter()
                .filter(|&x| x != eu)
                .filter_map(|x| Some(b.edgeuse(x).unwrap().uv_trim_curve.as_ref()?.owner()))
                .collect()
        };
        let owned = owners(&b);
        let gap_of = |b: &Brep| state(b).0.into_iter().find(|g| g.0 == eu).unwrap().1;
        let sound = state(&b);
        assert!(
            gap_of(&b) <= 2.0 * zone,
            "the primitive's own trim: {:e}",
            gap_of(&b)
        );
        assert!(!refit_slipped_trim(&k, &mut b, eu).unwrap());
        assert_eq!(state(&b), sound);

        let base = b_spline_part(&trim).unwrap();
        let cpts = base.control_points().unwrap().to_vec();
        let rational = cpts.iter().any(|c| c.w != crate::nurbs::math::NOW);
        let drawn_back = |share: f64| {
            let mut points: Vec<TrimPoint> = cpts
                .iter()
                .map(|c| {
                    let w = if rational { c.w } else { 1.0 };
                    ([c.x / w, c.y / w], w)
                })
                .collect();
            let ([x, y], _) = points[0];
            let last = points.last_mut().unwrap();
            last.0 = [
                last.0[0] + share * (x - last.0[0]),
                last.0[1] + share * (y - last.0[1]),
            ];
            Curve::from(with_control_points(&base, &points, rational).unwrap())
        };
        let (mut kept, mut refitted) = (0, 0);
        for i in 0..14 {
            // from about 2e-9 of the trim to about 2e-5 of it, on an edge some 37 mm long
            let slipped = drawn_back(2e-9 * f64::from(1 << i));
            b.edgeuse_mut(eu).unwrap().uv_trim_curve = Some(slipped);
            let before = state(&b);
            let gap = gap_of(&b);
            let did = refit_slipped_trim(&k, &mut b, eu).unwrap();
            assert_eq!(
                did,
                gap > 2.0 * zone,
                "a gap of {gap:e} in a zone of {zone:e}"
            );
            if did {
                refitted += 1;
                assert!(gap_of(&b) <= zone, "left {:e} of {gap:e}", gap_of(&b));
            } else {
                kept += 1;
                assert_eq!(state(&b), before);
            }
            assert_eq!(owners(&b), owned, "a gap of {gap:e}");
            let (gaps, tolerance, vertices) = state(&b);
            assert_eq!((tolerance, &vertices), (sound.1, &sound.2));
            for (now, was) in gaps.iter().zip(&sound.0).filter(|(now, _)| now.0 != eu) {
                assert_eq!(now, was, "another use's trim changed");
            }
        }
        assert!(
            kept > 0 && refitted > 0,
            "{kept} kept, {refitted} fitted again"
        );
    }

    /// A file import's sampled trim raise makes the same edges keep upstream's distance, not be
    /// lowered to a proved bound: no trim is proved, and the proved raise is back afterwards.
    #[test]
    fn without_the_proof_a_sphere_s_edges_keep_upstream_s_raise() {
        let (mut k, mut b, edges) = sphere_edges(Point3::new(0.0, 0.0, 0.0));
        assert!(!edges.is_empty());
        k.with_sampled_trim_raise(|k| {
            for (_, eu, trim) in &edges {
                assert_eq!(trim_raise_distance(k, &mut b, *eu, trim, 1.0).unwrap(), 1.0);
            }
        });
        assert!(k.caches.prove_lazy_trim_raise);
    }

    /// One edge past 4,096 knots makes a part's edges very long, and so do the ones past 256 with
    /// more than 16,384 between them. Edges of 256 or fewer never do, however many.
    #[test]
    fn a_part_has_very_long_edges_by_one_or_by_all_together() {
        use super::are_very_long;
        assert!(!are_very_long(&[]));
        assert!(are_very_long(&[8, 4_097]));
        assert!(!are_very_long(&[4_096; 4]));
        assert!(are_very_long(&[4_096; 5]));
        assert!(!are_very_long(&[257; 63]));
        assert!(are_very_long(&[257; 64]));
        assert!(!are_very_long(&[256; 1_000]));
    }

    /// A box edge of 20 spans with a corner in its derivative at each knot, arched off the plane
    /// of one of its uses between them, the highest arch `height`: the kernel (remembering no
    /// bound), the box, the edge, that use and its straight trim.
    fn box_with_arched_edge(height: f64) -> (Kernel, Brep, EdgeId, EdgeuseId, Curve) {
        use crate::nurbs::math::CPoint;
        let (mut k, mut b, e, eu) = box_with_moved_trim(0.0);
        k.memoize_curve_caches = false;
        let f = crate::topology::edgeuse::p1::face(&b, eu).unwrap().unwrap();
        let normal = {
            let surface = b.face(f).unwrap().surface.as_ref().unwrap();
            let at = |u, v| surface.evaluate_point(&k, Point2::new(u, v)).unwrap();
            let o = at(0.0, 0.0);
            let n = (at(1.0, 0.0) - o).cross(at(0.0, 1.0) - o);
            n * (1.0 / n.length())
        };
        let rec = b.edge(e).unwrap();
        let (lo, hi) = (rec.interval.min(), rec.interval.max());
        let [p, q] = [lo, hi].map(|t| rec.curve.as_ref().unwrap().evaluate_point(&k, t).unwrap());
        let spans = 20_i32;
        let (mut points, mut knots) = (vec![CPoint::new(p.x, p.y, p.z, 1.0)], vec![lo; 4]);
        for i in 0..spans {
            // (a cubic with both inner points `4/3 h` up is `h` up in the middle)
            let h = height * (1.0 - 0.8 * f64::from((i - 8).abs()) / f64::from(spans));
            for (j, up) in [(1, 4.0 * h / 3.0), (2, 4.0 * h / 3.0), (3, 0.0)] {
                let s = f64::from(3 * i + j) / f64::from(3 * spans);
                let c = p + (q - p) * s + normal * up;
                points.push(CPoint::new(c.x, c.y, c.z, 1.0));
            }
            let end = lo + (hi - lo) * f64::from(i + 1) / f64::from(spans);
            knots.extend([end; 3]);
        }
        knots.push(hi);
        let (n, m) = (points.len() - 1, knots.len() - 1);
        let arched = BSplineCurve::from_data(3, n, m, 3, &points, &knots).unwrap();
        b.edge_mut(e).unwrap().curve = Some(Curve::from(arched));
        let trim = b.edgeuse(eu).unwrap().uv_trim_curve.clone().unwrap();
        (k, b, e, eu, trim)
    }

    /// #20170: past the B-rep check's edge tolerance limit a bound can only lower a raise. Where
    /// the trim is seen as far off as the drop reports, to within what the bisection resolves, no
    /// piece is cut; farther above the gap, and where the drop's raise or one to the gap is under
    /// the limit, the trim is bisected as before (last: the drop's raise is under it and leaves the
    /// gap uncovered, so the bound raises the edge further). The raise is the one the bisection
    /// decides, bit for bit.
    #[test]
    fn a_raise_past_the_check_s_limit_is_not_bisected_where_the_gap_is_seen() {
        let (k, mut b, e, _, _) = box_with_arched_edge(1e-3);
        let limit = crate::geom::tol::LARGE_SMALL_SIZE_RATIO * b.tolerance();
        let floor = TRIM_BOUND_FLOOR * fit_tolerance(&k, &mut b, e).unwrap();
        for (height, over, seen) in [
            (0.8 * limit, 0.5 * floor, true),
            (0.8 * limit, 2.0 * floor, false),
            (0.8 * limit, 0.05 * limit, false),
            (0.4 * limit, 0.5 * floor, false),
            (0.5 * limit - 0.25 * floor, 0.5 * floor, false),
            (0.9 * limit, -0.5 * limit, false),
        ] {
            let upstream = height + over;
            let (k, mut b, _, eu, trim) = box_with_arched_edge(height);
            let raise = trim_raise_distance(&k, &mut b, eu, &trim, upstream).unwrap();
            let pieces = k.work_counters.trim_bisection_pieces();
            assert_eq!(
                pieces == 0,
                seen,
                "{height:e}, {upstream:e}: {pieces} pieces"
            );
            let bound = bisected(&k, &mut b, eu, &trim, upstream);
            let expected = bisected_raise(&k, &mut b, eu, bound, upstream);
            assert_eq!(
                raise.to_bits(),
                expected.to_bits(),
                "{raise:e} {expected:e}"
            );
        }
    }

    /// The pieces the raise of an edge arched `height` off its trim cuts, and those the whole
    /// bisection cuts, where the drop reported `upstream`. The raise is the one the whole
    /// bisection decides, bit for bit.
    fn arched_trim_pieces(height: f64, upstream: f64) -> (u64, u64) {
        let (k, mut b, _, eu, trim) = box_with_arched_edge(height);
        let raise = trim_raise_distance(&k, &mut b, eu, &trim, upstream).unwrap();
        let pieces = k.work_counters.trim_bisection_pieces();
        let bound = bisected(&k, &mut b, eu, &trim, upstream);
        let whole = k.work_counters.trim_bisection_pieces() - pieces;
        let expected = bisected_raise(&k, &mut b, eu, bound, upstream);
        assert_eq!(
            raise.to_bits(),
            expected.to_bits(),
            "{raise:e} {expected:e}"
        );
        (pieces, whole)
    }

    /// The B-rep check's edge tolerance limit of the box, and the distance below which the
    /// bisection of its arched edge tells no two bounds apart.
    fn arched_trim_scales() -> (f64, f64) {
        let (k, mut b, e, _, _) = box_with_arched_edge(1e-3);
        let limit = crate::geom::tol::LARGE_SMALL_SIZE_RATIO * b.tolerance();
        (
            limit,
            TRIM_BOUND_FLOOR * fit_tolerance(&k, &mut b, e).unwrap(),
        )
    }

    /// #43919: where the trim is seen as far off as the drop reports, up to the rounding of the
    /// points, the trim is cut only until each piece is shown at most twice that far off: no
    /// bound below it changes the raise.
    #[test]
    fn a_trim_seen_as_far_off_as_the_drop_is_cut_only_as_far_as_its_raise_needs() {
        let (limit, _) = arched_trim_scales();
        for height in [0.4 * limit, 0.05 * limit] {
            for upstream in [height, height + 4.0 * f64::EPSILON] {
                let (pieces, whole) = arched_trim_pieces(height, upstream);
                assert!(pieces < whole, "{upstream:e}: {pieces} of {whole} pieces");
            }
        }
    }

    /// #43919: where the drop reports a distance the trim is not seen at, be it by a ten-millionth
    /// of it, a bound could lower the raise: the trim is cut as finely as the whole bisection
    /// cuts it.
    #[test]
    fn a_trim_seen_nearer_than_the_drop_is_cut_as_finely_as_before() {
        let (limit, floor) = arched_trim_scales();
        for over in [0.4e-7 * limit, 2.0 * floor, 0.05 * limit] {
            let (pieces, whole) = arched_trim_pieces(0.4 * limit, 0.4 * limit + over);
            assert_eq!(pieces, whole, "{over:e}");
        }
    }

    /// #43919: a distance within the rounding of the points is not seen: a trim on its edge would
    /// pass for one that far off. One of four times the rounding is seen, where the trim is as
    /// far off.
    #[test]
    fn a_trim_is_not_seen_as_far_off_as_the_rounding_of_its_points() {
        use crate::query::curve_surface_gap::GAP_ROUNDING;
        let (k, b, e, eu, on_it) = box_with_arched_edge(0.0);
        let rec = b.edge(e).unwrap();
        let mut size = 0.0_f64;
        for t in [rec.interval.min(), rec.interval.max()] {
            let p = rec.curve.as_ref().unwrap().evaluate_point(&k, t).unwrap();
            size = size.max(p.x.abs()).max(p.y.abs()).max(p.z.abs());
        }
        let rounding = GAP_ROUNDING * size;
        for times in [0.5, 1.0, 1.9, 4.0] {
            let seen = trim_seen_as_far(&k, &b, eu, &on_it, times * rounding).unwrap();
            assert!(!seen, "{times} times the rounding");
        }
        let (k, b, _, eu, off_it) = box_with_arched_edge(4.0 * rounding);
        assert!(trim_seen_as_far(&k, &b, eu, &off_it, 4.0 * rounding).unwrap());
    }

    /// #43919: where the trim is more than twice as far off as the drop reports, the bound raises
    /// the edge further. Only pieces shown within twice that distance are cut less: the farthest
    /// one, and with it the raise, is worked out as finely as before.
    #[test]
    fn a_trim_farther_off_than_twice_the_drop_is_raised_to_the_same_bound() {
        let (limit, _) = arched_trim_scales();
        let (pieces, whole) = arched_trim_pieces(0.4 * limit, 0.15 * limit);
        assert!(pieces < whole, "{pieces} of {whole} pieces");
    }

    /// While a file's import sews its faces, only long edges are raised by a sampled
    /// distance: a sphere's edges are raised as the proof raises them, and the mode ends with
    /// the call.
    #[test]
    fn sampling_long_trims_leaves_the_raise_of_other_edges_proved() {
        let (mut k, mut b, edges) = sphere_edges(Point3::new(0.0, 0.0, 0.0));
        assert!(!edges.is_empty());
        assert!(!has_very_long_edges(&b).unwrap());
        for (e, eu, trim) in &edges {
            assert!(edge_knots(&b, *e).unwrap() <= SEWN_EDGE_KNOTS);
            let proved = trim_raise_distance(&k, &mut b, *eu, trim, 1.0).unwrap();
            let sewn =
                k.with_long_trims_sampled(|k| trim_raise_distance(k, &mut b, *eu, trim, 1.0));
            assert_eq!(sewn.unwrap(), proved);
        }
        assert!(!k.caches.sample_long_trim_raise);
    }

    /// #18166: a lowering must cover the evaluation's rounding where the edge lies. gen1157's
    /// proved bound `B = 7.392e-6`, lowered to `2 B`, covers it at the origin; 8e8 away the
    /// edge curves' evaluation rounding (`sqrt 3` times their point error bound there, about
    /// 4e-5) is more than `2 B` leaves over `B`. There [`trim_raise_distance`] keeps
    /// upstream's raise for an edge whose bound leaves the rounding uncovered, and lowers
    /// only where it is covered. The check is of the edge where the raise is made: gen1157
    /// itself is lowered at the origin, where it passes, and then moved 8e8 away, which this
    /// guard does not see (the move keeps the distance covered, #19910:
    /// [`cover_moved_trims`]).
    #[test]
    fn a_lowering_covers_the_evaluation_rounding_where_the_edge_lies() {
        let (b_proved, lowered) = (7.392e-6, 1.4784e-5);
        let (_, near, edges) = sphere_edges(Point3::new(0.0, 0.0, 0.0));
        assert!(!edges.is_empty());
        for (e, _, _) in &edges {
            assert!(lowered_covers_rounding(&near, *e, b_proved, lowered).unwrap());
        }
        let (k, mut far, far_edges) = sphere_edges(FAR);
        assert_eq!(far_edges.len(), edges.len());
        let mut kept = 0;
        for (e, eu, trim) in &far_edges {
            assert!(!lowered_covers_rounding(&far, *e, b_proved, lowered).unwrap());
            let raise = trim_raise_distance(&k, &mut far, *eu, trim, 1.0).unwrap();
            if raise == 1.0 {
                kept += 1;
            } else {
                // (a lowering far away: its tolerance covers the bound and the rounding)
                let tol = far.edge(*e).unwrap().tolerance;
                assert!(lowered_covers_rounding(&far, *e, raise, tol.max(2.0 * raise)).unwrap());
            }
        }
        assert!(kept > 0, "the rounding check keeps no far raise");
    }

    /// The largest distance, over `n + 1` even parameters of edge `e`'s interval, between its
    /// curve and use `eu`'s UV trim's image on its face (sampled, a lower bound of the gap).
    fn sampled_trim_gap(k: &Kernel, b: &Brep, e: EdgeId, eu: EdgeuseId, n: u32) -> f64 {
        let rec = b.edge(e).unwrap();
        let (lo, hi) = (rec.interval.min(), rec.interval.max());
        let curve = rec.curve.as_ref().unwrap();
        let trim = b.edgeuse(eu).unwrap().uv_trim_curve.as_ref().unwrap();
        let (_, surface) = trim_pair_surface(b, eu).unwrap().unwrap();
        (0..=n)
            .map(|i| {
                let t = lo + (hi - lo) * f64::from(i) / f64::from(n);
                let uv = trim.evaluate_point(k, t).unwrap();
                let on = surface.evaluate_point(k, Point2::new(uv.x, uv.y)).unwrap();
                (curve.evaluate_point(k, t).unwrap() - on).length()
            })
            .fold(0.0, f64::max)
    }

    /// #22596 (`CodeRabbit` on solidcraft#26342): a temporary move's move back proves a changed
    /// edge twice, first against its trims from before the move away (the round trip), then
    /// against its trims from before the move back, which hold the uses the operation in
    /// between made. Where the first proof raised the edge, the second used to see a tolerance
    /// it had not proved and leave the edge, so a use the first did not know kept a gap past
    /// the raise. A sphere edge at `T = 1e-5` with two trimmed uses `A` and `B`: the round trip
    /// knows only `A`, whose trim the operation shifts to about `3 T` from the curve, so the
    /// first proof raises the edge to about that; `B` lies within `T` before the move back,
    /// and the move back (here the identity, the shift of `B`'s trim standing in for its
    /// rounding) leaves it about `9 T` away. The edge ends covering `B`'s gap.
    #[test]
    fn the_move_back_proves_an_edge_the_round_trip_raised() {
        let (k, mut b, edges) = sphere_edges(Point3::new(0.0, 0.0, 0.0));
        let trimmed = |b: &Brep, e: EdgeId| -> Vec<EdgeuseId> {
            b.edge(e)
                .unwrap()
                .edgeuses
                .iter()
                .copied()
                .filter(|&eu| {
                    b.edgeuse(eu).unwrap().uv_trim_curve.is_some()
                        && trim_pair_surface(b, eu).unwrap().is_some()
                })
                .collect()
        };
        let (e, ua, ub) = edges
            .iter()
            .find_map(|&(e, _, _)| {
                let uses = trimmed(&b, e);
                (uses.len() >= 2).then(|| (e, uses[0], uses[1]))
            })
            .expect("a sphere edge with two trimmed uses");
        let t = b.edge(e).unwrap().tolerance;
        assert_eq!(t, 1e-5);
        let c0 = edge_move_content(&b, e)
            .unwrap()
            .expect("the edge's content");
        let shifted = |b: &Brep, eu: EdgeuseId, du: f64| -> Curve {
            let mut trim = b
                .edgeuse(eu)
                .unwrap()
                .uv_trim_curve
                .as_ref()
                .unwrap()
                .clone_for_evaluation()
                .unwrap();
            let mut p = Axis2Placement::IDENTITY;
            p.translate(Vec3::new(du, 0.0, 0.0));
            trim.transform(&k, &p, None).unwrap();
            trim
        };
        let gap_with = |b: &mut Brep, eu: EdgeuseId, trim: Curve| -> f64 {
            let was = b.edgeuse_mut(eu).unwrap().uv_trim_curve.replace(trim);
            let gap = sampled_trim_gap(&k, b, e, eu, 64);
            b.edgeuse_mut(eu).unwrap().uv_trim_curve = was;
            gap
        };
        // (the smallest shift `2^i 1e-10` of `A`'s trim that leaves it `3 T` away)
        let du = std::iter::successors(Some(1e-10_f64), |d| Some(2.0 * d))
            .take(60)
            .find(|&du| {
                let trim = shifted(&b, ua, du);
                gap_with(&mut b, ua, trim) >= 3.0 * t
            })
            .expect("a shift of 3 T");
        // (before the move away: both uses within `T`; the round trip knows only `A`)
        let mut away = edge_before_move(&b, e).unwrap().unwrap();
        away.trims.retain(|tr| tr.eu == ua);
        assert_eq!(away.trims.len(), 1);
        assert!(sampled_trim_gap(&k, &b, e, ub, 64) <= t);
        // (the operation: `A` about `3 T` away)
        let trim_a = shifted(&b, ua, du);
        b.edgeuse_mut(ua).unwrap().uv_trim_curve = Some(trim_a);
        let gap_a = sampled_trim_gap(&k, &b, e, ua, 64);
        // (before the move back: `B` still within `T`, its trims the ones the move back proves)
        let mut back = edge_before_move(&b, e).unwrap().unwrap();
        back.trims.retain(|tr| tr.eu == ub);
        assert_eq!(back.trims.len(), 1);
        // (the move back: `B` three times as far as `A`, shifted to the side where its trim stays
        // within its surface's knot box, so that the distance after the move is proved, as a
        // move's rounding leaves it: a trim off the box is not enclosed, and no move raises
        // for it)
        let rec = b.edge(e).unwrap();
        let range = [rec.interval.min(), rec.interval.max()];
        let curve = rec.curve.as_ref().unwrap().clone_for_evaluation().unwrap();
        let (_, surface_b) = trim_pair_surface(&b, ub).unwrap().unwrap();
        let limit = crate::geom::tol::LARGE_SMALL_SIZE_RATIO * b.tolerance();
        let trim_b = [3.0 * du, -3.0 * du]
            .into_iter()
            .map(|d| shifted(&b, ub, d))
            .find(|trim| {
                crate::query::curve_surface_gap::trim_image_gap_bound_for_move(
                    &k,
                    &surface_b,
                    &curve,
                    trim,
                    range,
                    TRIM_BOUND_FLOOR * t,
                    [t, limit],
                    Some(MOVE_COVER_PIECES),
                )
                .unwrap()
                .is_some_and(|g| g.is_finite() && g > t)
            })
            .expect("a shift of B's trim whose distance is proved");
        b.edgeuse_mut(ub).unwrap().uv_trim_curve = Some(trim_b);
        let gap_b = sampled_trim_gap(&k, &b, e, ub, 64);
        assert!(gap_b > 2.0 * gap_a, "{gap_b:e} {gap_a:e}");
        assert!(within_edge_tolerance_limit(&b, 2.0 * gap_b));
        let before = BeforeTemporaryMove {
            trims: Some(TrimsBeforeMove { edges: vec![back] }),
            contents: None,
            back: Some((
                MovedAway {
                    before: Some(TrimsBeforeMove { edges: vec![away] }),
                    contents: [(e, [c0, c0])].into_iter().collect(),
                },
                std::collections::BTreeSet::new(),
            )),
        };
        prove_temporary_move(
            &k,
            &mut b,
            before,
            ROUND_TRIP,
            &mut TemporaryMove::default(),
        )
        .unwrap();
        let tol = b.edge(e).unwrap().tolerance;
        eprintln!("T {t:e}, gap A {gap_a:e}, gap B {gap_b:e}, tolerance after {tol:e}");
        assert!(
            tol >= gap_a,
            "the round trip raised the edge to {tol:e}, below {gap_a:e}"
        );
        assert!(
            tol >= gap_b,
            "use B {gap_b:e} from the curve, past the edge's {tol:e}"
        );
        assert!(
            tol <= 2.0 * gap_b,
            "edge raised to {tol:e}, past twice {gap_b:e}"
        );
    }

    /// #19910: a rigid move after a tolerance was proved keeps it covering the trim. One
    /// edge of a sphere at the origin is lowered to `2 B0`, `B0` its trims' proved distance
    /// (what [`trim_raise_distance`]'s lowering leaves, below the build tolerance), then the
    /// body is turned by 0.3 rad about z and moved 8e8 away (gen1157's centre). The move
    /// rounds the control points of the edge curve and the sphere's net by up to about
    /// `eps * 8e8`, enclosed from the data before and after as `room` ([`moved_pair_room`]),
    /// which is above `2 B0`: the distance after the move is only proved within `‖A‖ B0 +
    /// room`, and [`cover_moved_trims`] raises the edge to cover it (at least `room`);
    /// without it the tolerance stays at `2 B0`, below `room`. The sphere's other edges, at
    /// their build tolerance, are left as they are.
    ///
    /// [`moved_pair_room`]: crate::query::curve_surface_gap::moved_pair_room
    #[test]
    fn a_rigid_move_keeps_a_proved_tolerance_covering_its_trims() {
        use crate::query::curve_surface_gap::{affine_linear_norm_upper, moved_pair_room};
        let (mut k, mut b, edges) = sphere_edges(Point3::new(0.0, 0.0, 0.0));
        let &(e, _, _) = edges.first().unwrap();
        // (the edge at the largest proved distance of its trims, the tightest proof)
        let mut b0 = 0.0_f64;
        let mut pairs = Vec::new();
        for &eu in &b.edge(e).unwrap().edgeuses {
            let Some(trim) = b.edgeuse(eu).unwrap().uv_trim_curve.as_ref() else {
                continue;
            };
            let bound = trim_deviation_bound(
                &k,
                &b,
                eu,
                trim,
                1e-5,
                [f64::NEG_INFINITY, f64::INFINITY],
                None,
            )
            .unwrap()
            .unwrap();
            b0 = b0.max(bound);
            let (_, surface) = trim_pair_surface(&b, eu).unwrap().unwrap();
            pairs.push((eu, trim.clone_for_evaluation().unwrap(), surface));
        }
        assert!(!pairs.is_empty() && b0 > 0.0);
        let lowered = 2.0 * b0;
        crate::topology::edge::set_tolerance(&mut b, e, lowered, false, true).unwrap();
        assert_eq!(b.edge(e).unwrap().tolerance, lowered);
        // (the other edges keep their build tolerance, far above their trims' distance plus
        // the move's rounding: the move leaves them as they are)
        let others: Vec<(EdgeId, f64)> = b
            .edges()
            .iter()
            .filter(|&(o, _)| o != e)
            .map(|(o, rec)| (o, rec.tolerance))
            .collect();
        let curve0 = b
            .edge(e)
            .unwrap()
            .curve
            .as_ref()
            .unwrap()
            .clone_for_evaluation()
            .unwrap();
        let (s, c) = (det::sin(0.3_f64), det::cos(0.3_f64));
        let placement = Axis2Placement::new(FAR, Vec3::new(c, s, 0.0), Vec3::new(-s, c, 0.0));
        crate::topology::brep::p5::transform(&mut k, &mut b, &placement, None, false).unwrap();
        let m = placement.matrix();
        let norm = affine_linear_norm_upper(m).unwrap();
        let rec = b.edge(e).unwrap();
        let range = [rec.interval.min(), rec.interval.max()];
        let curve1 = rec.curve.as_ref().unwrap().clone_for_evaluation().unwrap();
        let tol = rec.tolerance;
        let mut room = 0.0_f64;
        for (eu, trim0, surface0) in &pairs {
            let trim1 = b.edgeuse(*eu).unwrap().uv_trim_curve.as_ref().unwrap();
            let (_, surface1) = trim_pair_surface(&b, *eu).unwrap().unwrap();
            let r = moved_pair_room(
                &k,
                (surface0, &curve0, trim0),
                (&surface1, &curve1, trim1),
                range,
                m,
            )
            .unwrap()
            .unwrap();
            room = room.max(r);
        }
        assert!(
            norm >= 1.0 && room > lowered,
            "the rounding {room:e} is within {lowered:e}"
        );
        assert!(tol >= room, "edge {e:?}: {tol:e} below {room:e}");
        // (the raise is `‖A‖ B0' + room` for a bound `B0' <= 2 B0` of the trims before the
        // move, rounded up: one rounding of the interval product, one of the sum, and `4 eps` in
        // `up`, under `8 eps` relative with this bound's own two roundings; `16 eps` covers it)
        let most = (norm * lowered + room) * (1.0 + 16.0 * f64::EPSILON);
        assert!(tol <= most, "edge {e:?} raised past {most:e}: {tol:e}");
        for (o, before) in others {
            let after = b.edge(o).unwrap().tolerance;
            assert_eq!(
                after.to_bits(),
                before.to_bits(),
                "edge {o:?} moved to {after:e}"
            );
        }
    }

    /// #22467: a round-trip pure translation leaves covered edge tolerances bit-for-bit
    /// invariant across `Caches::clear()` and `memoize_curve_caches = false`, and reuses
    /// exact-input memo entries on repeated identical moves without re-bisecting.
    #[test]
    fn a_round_trip_translation_reuses_cached_trim_bounds() {
        let mut to_origin = Axis2Placement::IDENTITY;
        to_origin.translate(Vec3::new(-2000.3, 0.1, -0.2));
        assert!(is_identity_linear(to_origin.matrix()));
        let mut back = Axis2Placement::IDENTITY;
        back.translate(Vec3::new(2000.3, -0.1, 0.2));
        assert!(is_identity_linear(back.matrix()));

        let run = |clear_between: bool, memoize: bool| -> Vec<(EdgeId, f64)> {
            let (mut k, mut b, edges) = sphere_edges(Point3::new(2000.0, 0.0, 0.0));
            assert!(!edges.is_empty());
            k.memoize_curve_caches = memoize;
            k.caches.clear();
            crate::topology::brep::p5::transform(&mut k, &mut b, &to_origin, None, false).unwrap();
            if clear_between {
                k.caches.clear();
            }
            crate::topology::brep::p5::transform(&mut k, &mut b, &back, None, false).unwrap();
            b.edges()
                .iter()
                .map(|(e, rec)| (e, rec.tolerance))
                .collect()
        };

        let (_, base, _) = sphere_edges(Point3::new(2000.0, 0.0, 0.0));
        let before_tols: Vec<(EdgeId, f64)> = base
            .edges()
            .iter()
            .map(|(e, rec)| (e, rec.tolerance))
            .collect();
        let warm = run(false, true);
        let cleared = run(true, true);
        let uncached = run(false, false);

        assert_eq!(warm.len(), before_tols.len());
        for (((e, was), (e_w, w)), ((e_c, c), (e_u, u))) in before_tols
            .iter()
            .zip(&warm)
            .zip(cleared.iter().zip(&uncached))
        {
            assert_eq!(e, e_w);
            assert_eq!(e, e_c);
            assert_eq!(e, e_u);
            assert_eq!(
                w.to_bits(),
                was.to_bits(),
                "edge {e:?} tolerance shifted from {was:e} to {w:e}"
            );
            assert_eq!(
                w.to_bits(),
                c.to_bits(),
                "edge {e:?} tolerance changed after Caches::clear(): {w:e} vs {c:e}"
            );
            assert_eq!(
                w.to_bits(),
                u.to_bits(),
                "edge {e:?} tolerance changed with memoize_curve_caches = false: {w:e} vs {u:e}"
            );
        }

        // Running the exact same move twice on identical geometry reuses `TrimBoundMemo` with
        // zero additional move bisection pieces on the second pass. (Since #24801 the composed
        // bound settles these trims, so neither pass bisects; a bisected pair read back from
        // the memo is checked by
        // `a_translated_copy_of_a_trim_reads_back_its_proof_without_bisecting`.)
        let (mut k, mut b1, _) = sphere_edges(Point3::new(2000.0, 0.0, 0.0));
        let (_, mut b2, _) = sphere_edges(Point3::new(2000.0, 0.0, 0.0));
        k.caches.clear();
        k.work_counters.reset();
        crate::topology::brep::p5::transform(&mut k, &mut b1, &to_origin, None, false).unwrap();
        let first_pieces = k.work_counters.move_trim_bisection_pieces();
        k.work_counters.reset();
        crate::topology::brep::p5::transform(&mut k, &mut b2, &to_origin, None, false).unwrap();
        let second_pieces = k.work_counters.move_trim_bisection_pieces();
        assert_eq!(
            second_pieces, 0,
            "second identical move evaluated {second_pieces} pieces (first: {first_pieces})"
        );
    }

    /// tangency-labs/solidcore#3513: copies of one body placed each by its own rigid move (an
    /// assembly's instances) prove the distance of their trims before the move once. The
    /// trims before the move are the same data bit for bit in every copy; only the move's
    /// rounding (`room`) and `‖A‖` differ. Both moves here round by far less than a
    /// [`TRIM_BOUND_FLOOR`] of `T`, so the proof before the move is asked at the same cutoff,
    /// and the second copy's move reads it back and bisects no piece (since #24801 neither
    /// move bisects: the composed bound settles each trim). The answer read back
    /// from the first move leaves the second copy the tolerances its own move gives on a
    /// kernel with no memo at all.
    #[test]
    fn rigid_moves_of_copies_prove_the_trims_before_the_move_once() {
        let centre = Point3::new(1.5, -2.25, 3.125);
        let place = |angle: f64, shift: f64| {
            let (s, c) = (det::sin(angle), det::cos(angle));
            // (a turn by `angle` about the oblique axis (0, -0.8, 0.6), then a shift)
            let x = Vec3::new(c, s * 0.6, s * 0.8);
            let y = Vec3::new(-s, c * 0.6, c * 0.8);
            Axis2Placement::new(Point3::new(shift, -0.4 * shift, 0.25 * shift), x, y)
        };
        let first_move = place(0.47, 100.0);
        let second_move = place(0.84, 200.0);
        let tolerances = |b: &Brep| -> Vec<(EdgeId, u64)> {
            b.edges()
                .iter()
                .map(|(e, rec)| (e, rec.tolerance.to_bits()))
                .collect()
        };

        let (mut k, mut first, _) = sphere_edges(centre);
        let (_, mut second, _) = sphere_edges(centre);
        k.caches.clear();
        k.work_counters.reset();
        crate::topology::brep::p5::transform(&mut k, &mut first, &first_move, None, false).unwrap();
        let first_pieces = k.work_counters.move_trim_bisection_pieces();
        // (#24801: the sphere's edge curves and trims are Bézier chains on different
        // breakpoints, which the composed bound now settles before the move at once, so no
        // move bisects; the second copy's tolerances must still be the memo-free move's. A
        // bisected pair read back from the memo is checked by
        // `a_translated_copy_of_a_trim_reads_back_its_proof_without_bisecting`, the cutoff
        // by `the_cutoff_before_a_move_is_a_step_of_the_tolerance_within_covered`)
        assert_eq!(
            first_pieces, 0,
            "the first move bisected {first_pieces} pieces"
        );
        k.work_counters.reset();
        crate::topology::brep::p5::transform(&mut k, &mut second, &second_move, None, false)
            .unwrap();
        let second_pieces = k.work_counters.move_trim_bisection_pieces();

        let (mut fresh_k, mut fresh, _) = sphere_edges(centre);
        fresh_k.memoize_curve_caches = false;
        crate::topology::brep::p5::transform(&mut fresh_k, &mut fresh, &second_move, None, false)
            .unwrap();
        assert_eq!(
            tolerances(&second),
            tolerances(&fresh),
            "the second copy's tolerances differ from the same move without a memo"
        );
        assert_eq!(
            second_pieces, 0,
            "the second copy's move bisected {second_pieces} pieces again (first: {first_pieces})"
        );
    }

    /// tangency-labs/solidcore#3513: the cutoff the bound before a move is asked at is never
    /// above the distance the move leaves covered, is the same for moves whose rounding leaves
    /// nearly the same distance, and leaves at most twice its margin below the tolerance (one
    /// [`TRIM_BOUND_FLOOR`] of it where that margin is smaller).
    #[test]
    fn the_cutoff_before_a_move_is_a_step_of_the_tolerance_within_covered() {
        let tol = 6.931683163198159e-3;
        let margin = |covered: f64| tol - covered;
        for covered in [
            tol,
            tol * (1.0 - 1.0e-6),
            tol * 0.999,
            tol * 0.99,
            tol * 0.7,
            tol * 0.5,
        ] {
            let step = pre_move_cutoff(tol, covered).unwrap();
            assert!(step <= covered, "step {step} above covered {covered}");
            assert!(
                margin(step) <= 2.0 * margin(covered).max(TRIM_BOUND_FLOOR * tol) * (1.0 + 1.0e-12),
                "step {step} leaves more than twice the margin of covered {covered}"
            );
        }
        assert_eq!(
            pre_move_cutoff(tol, tol * 0.97).map(f64::to_bits),
            pre_move_cutoff(tol, tol * 0.975).map(f64::to_bits),
            "two moves rounding alike ask different questions"
        );
        assert_eq!(pre_move_cutoff(tol, tol * 0.4), None);
    }

    #[test]
    fn no_edge_is_an_error() {
        let (mut b, eu) = lone();
        let k = Kernel::default();
        assert!(create_uv_trim_curve(&k, &mut b, eu, false, None).is_err());
        assert!(evaluate_binormal(&k, &mut b, eu, 0.0, true, &BinormalOptions::default()).is_err());
        assert!(normalized_evaluate(&k, &mut b, eu, 0.5, false, false, true).is_err());
    }

    #[test]
    fn missing_curve_is_not_built_when_not_allowed() {
        let (mut b, eu) = lone();
        let k = Kernel::default();
        let r = get_or_create_uv_trim_curve(&k, &mut b, eu, false, false, false);
        // the mate lookup of an unlinked edge use fails like upstream's null dereference
        // or finds no curve; it never builds one
        if let Ok(r) = r {
            assert!(r.status.is_ok());
            assert_eq!(r.dist_to_surf, -1.0);
        }
    }

    /// The projected arc crosses the cylinder's 360-degree cut. Interpolating
    /// wrapped angles invents a curve across the opposite side of the cylinder.
    #[test]
    fn point_drop_interpolation_follows_an_arc_across_a_periodic_seam() {
        use crate::nurbs::b_spline_curve::p1::NurbCircleParam;
        use crate::primitive::api_primitives::{create_cylinder, create_cylinder_surface};

        let mut k = Kernel::default();
        let mut b = create_cylinder(&mut k, Vec3::ZERO, 5.0, 3.0).unwrap();
        let (eu, e) = b
            .edgeuses()
            .iter()
            .find_map(|(eu, u)| u.edge.map(|e| (eu, e)))
            .unwrap();
        let surface = Surface::from(create_cylinder_surface(&k, Vec3::ZERO, 5.0, 3.0).unwrap());
        let curve = Curve::from(
            BSplineCurve::create_circle_segment(
                3,
                &Axis2Placement::default(),
                5.0,
                -10.0,
                10.0,
                NurbCircleParam::Quadratic,
            )
            .unwrap(),
        );
        let interval = curve.natural_interval();
        let domain = surface.natural_uv_domain_with_nurb(&k).unwrap();
        let mut fail = DropCurveFail::default();
        let made = brute_force(
            &k, &mut b, eu, e, &surface, &domain, &curve, &interval, false, true, &mut fail,
        )
        .unwrap();
        let tolerance = b.edge(e).unwrap().tolerance;
        for i in 0..=400 {
            let t = interval.evaluate(f64::from(i) / 400.0);
            let uv = made.curve.evaluate_point(&k, t).unwrap();
            // Evaluate the periodic extension in the surface's own parameters.
            // The native evaluator clamps outside its active knot interval.
            let u = domain.u_interval();
            let wrapped_u = u.min() + (uv.x - u.min()).rem_euclid(u.length());
            let lifted = surface
                .evaluate_point(&k, Point2::new(wrapped_u, uv.y))
                .unwrap();
            let expected = curve.evaluate_point(&k, t).unwrap();
            assert!(
                lifted.distance(expected) <= tolerance,
                "at {t}: gap {}, tolerance {tolerance}",
                lifted.distance(expected)
            );
        }
    }

    /// A closed NURBS wall of radius 5 round the z axis, its seam at angle 0: the rational
    /// circle in u (a quarter turn per knot span, u in [0, 4]), straight in v (v = z in [0, 3]).
    fn closed_nurbs_wall() -> Surface {
        use crate::nurbs::b_spline_surface::p1::{BSplineSurfaceForm, CanonicalSurfaceData};
        use crate::nurbs::b_spline_surface::BSplineSurface;

        let (r, w) = (5.0, std::f64::consts::FRAC_1_SQRT_2);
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
        let mut points = Vec::new();
        let mut weights = Vec::new();
        for (x, y, weight) in ring {
            for z in [0.0, 3.0] {
                points.push(Point3::new(x, y, z));
                weights.push(weight);
            }
        }
        Surface::from(
            BSplineSurface::create_canonical(&CanonicalSurfaceData {
                u_degree: 2,
                v_degree: 1,
                control_points: &points,
                form: BSplineSurfaceForm::Unspecified,
                u_multiplicities: &[3, 2, 2, 2, 3],
                v_multiplicities: &[2, 2],
                u_knots: &[0.0, 1.0, 2.0, 3.0, 4.0],
                v_knots: &[0.0, 3.0],
                knot_type: KnotType::Unspecified,
                weights: Some(&weights),
                uv_domain: None,
            })
            .unwrap(),
        )
    }

    /// A closed NURBS wall whose face box leaves out the stretch of the period an edge crosses
    /// (an import's face before its seams are completed): the point-drop trim still covers the
    /// whole edge, continuing across the seam, instead of the part inside the box.
    #[test]
    fn point_drop_over_a_face_box_narrower_than_the_edge_covers_the_whole_edge() {
        use crate::nurbs::b_spline_curve::p1::NurbCircleParam;
        use crate::primitive::api_primitives::create_cylinder;

        let mut k = Kernel::default();
        let mut b = create_cylinder(&mut k, Vec3::ZERO, 5.0, 3.0).unwrap();
        let (eu, e) = b
            .edgeuses()
            .iter()
            .find_map(|(eu, u)| u.edge.map(|e| (eu, e)))
            .unwrap();
        let surface = closed_nurbs_wall();
        // The rim at v = 0 from 10 degrees before the seam to 10 degrees past it.
        let curve = Curve::from(
            BSplineCurve::create_circle_segment(
                3,
                &Axis2Placement::default(),
                5.0,
                -10.0,
                10.0,
                NurbCircleParam::Quadratic,
            )
            .unwrap(),
        );
        let interval = curve.natural_interval();
        let natural = surface.natural_uv_domain_with_nurb(&k).unwrap();
        // the box leaves out the first and the last tenth of the period, where the rim runs
        let narrow = crate::geom::extent2d::Extent2d::from_bounds(
            natural.u_min() + 0.1 * natural.x_length(),
            natural.v_min(),
            natural.u_max() - 0.1 * natural.x_length(),
            natural.v_max(),
        );
        let mut fail = DropCurveFail::default();
        let made = brute_force(
            &k, &mut b, eu, e, &surface, &narrow, &curve, &interval, false, true, &mut fail,
        )
        .unwrap();
        let span = made.curve.natural_interval();
        assert!(
            (span.min() - interval.min()).abs() < 1e-9
                && (span.max() - interval.max()).abs() < 1e-9,
            "the trim runs over [{}, {}], the edge over [{}, {}]",
            span.min(),
            span.max(),
            interval.min(),
            interval.max()
        );
        // and it is one lift: its ends are a fifth of a period apart, not a period or none
        let first = made.curve.evaluate_point(&k, interval.min()).unwrap();
        let last = made.curve.evaluate_point(&k, interval.max()).unwrap();
        assert!(
            (last.x - first.x - 4.0 * 20.0 / 360.0).abs() < 0.05,
            "the lift runs from u = {} to {}",
            first.x,
            last.x
        );
    }

    /// An edge whose last samples all drop onto the same point of the face's border: a line
    /// down the side of a cylinder (radius 5) that ends 0.025 below the face's lower border
    /// `v = 0`, so its last three of the 101 samples solve to that border's point under it.
    /// The point-drop trim still ends where its edge ends (a trim shares its edge's
    /// interval, Edgeuse test 25), at that point, instead of at the first of those samples
    /// (0.98), and on its way there stays on the face without slowing to a stop.
    #[test]
    fn point_drop_whose_last_samples_meet_on_the_border_ends_where_its_edge_ends() {
        use crate::curve::line::Line;
        use crate::primitive::api_primitives::{create_cylinder, create_cylinder_surface};

        let mut k = Kernel::default();
        let mut b = create_cylinder(&mut k, Vec3::ZERO, 5.0, 3.0).unwrap();
        let (eu, e) = b
            .edgeuses()
            .iter()
            .find_map(|(eu, u)| u.edge.map(|e| (eu, e)))
            .unwrap();
        let surface = Surface::from(create_cylinder_surface(&k, Vec3::ZERO, 5.0, 3.0).unwrap());
        let natural = surface.natural_uv_domain_with_nurb(&k).unwrap();
        let face = crate::geom::extent2d::Extent2d::from_bounds(
            natural.u_min(),
            0.0,
            natural.u_max(),
            3.0,
        );
        let curve = Curve::from(
            Line::create_line_segment(
                3,
                Vec3::new(5.0, 0.0, 1.0),
                Vec3::new(5.0, 0.0, -0.025),
                None,
            )
            .unwrap(),
        );
        let interval = curve.natural_interval();
        let mut fail = DropCurveFail::default();
        let made = brute_force(
            &k, &mut b, eu, e, &surface, &face, &curve, &interval, false, true, &mut fail,
        )
        .unwrap();
        let span = made.curve.natural_interval();
        assert!(
            (span.min() - interval.min()).abs() < 1e-12
                && (span.max() - interval.max()).abs() < 1e-12,
            "the trim runs over [{}, {}], the edge over [{}, {}]",
            span.min(),
            span.max(),
            interval.min(),
            interval.max()
        );
        // and its end is the border's point under the edge's end
        let uv = made.curve.evaluate_point(&k, interval.max()).unwrap();
        let end = surface.evaluate_point(&k, Point2::new(uv.x, uv.y)).unwrap();
        assert!(
            end.distance(Vec3::new(5.0, 0.0, 0.0)) < 1e-9,
            "the trim ends at {end:?}"
        );
        // Between its samples it stays on the face (v >= 0) and keeps moving: the samples
        // at 0.98 and 0.99 alone would leave a gap after the bend at the border, past which
        // the cubic dips to v = -0.005 and nearly stops (SmBSplineCurve test 11).
        let n = 4000;
        let at = |i: u32| {
            let t = interval.min() + interval.length() * f64::from(i) / f64::from(n);
            (t, made.curve.evaluate_point(&k, t).unwrap())
        };
        let (_, mut previous) = at(0);
        let mut slowest = f64::INFINITY;
        for i in 1..=n {
            let (t, uv) = at(i);
            assert!(
                uv.y >= -1e-12,
                "the trim leaves the face at {t}: v = {}",
                uv.y
            );
            slowest = slowest.min(uv.distance(previous));
            previous = uv;
        }
        // as fast on average as the edge falls in v, 1.025 per unit of parameter
        let step = 1.025 * interval.length() / f64::from(n);
        assert!(
            slowest > step / 100.0,
            "the trim's slowest step is {slowest}, against {step} on average"
        );
        // and its distance from the surface is the edge's end, 0.025 under the border
        assert!(
            (made.max_dist_to_surf - 0.025).abs() < 1e-9,
            "the trim's distance from the surface is {}",
            made.max_dist_to_surf
        );
    }

    /// The samples a point-drop trim fills in before its edge's end are measured at the
    /// surface's own point, also where the edge has crossed the seam of a closed NURBS
    /// wall and its lift runs below `u = 0`: an edge that winds round the wall from 10
    /// degrees before the seam to 20 degrees past it, falling to `v = 0.1`, then drops
    /// straight down to 0.025 below the face's lower border, so its last samples meet on
    /// that border under it. Its distance from the surface is that 0.025, not the
    /// distance from the point the NURBS's first span gives past its domain (at the end,
    /// 17.5 degrees round instead of 20, 0.22 away).
    #[test]
    fn point_drop_filled_past_a_closed_walls_seam_measures_on_the_wall() {
        use crate::primitive::api_primitives::create_cylinder;

        let mut k = Kernel::default();
        let mut b = create_cylinder(&mut k, Vec3::ZERO, 5.0, 3.0).unwrap();
        let (eu, e) = b
            .edgeuses()
            .iter()
            .find_map(|(eu, u)| u.edge.map(|e| (eu, e)))
            .unwrap();
        let surface = closed_nurbs_wall();
        let natural = surface.natural_uv_domain_with_nurb(&k).unwrap();
        // round the wall a degree per unit of parameter, from 10 to -20 degrees and from
        // z = 1 to 0.1; then down to z = -0.025 over the last 6 units
        let mut points = Vec::new();
        let mut knots = Vec::new();
        for i in 0..=30_u32 {
            let degrees = 10.0 - f64::from(i);
            let (s, c) = det::sin_cos(degrees.to_radians());
            points.push(Point3::new(5.0 * c, 5.0 * s, 1.0 - 0.03 * f64::from(i)));
            knots.push(f64::from(i));
        }
        let (s, c) = det::sin_cos((-20.0_f64).to_radians());
        points.push(Point3::new(5.0 * c, 5.0 * s, -0.025));
        knots.push(36.0);
        let mut multiplicities = vec![1; knots.len()];
        multiplicities[0] = 2;
        multiplicities[knots.len() - 1] = 2;
        let curve = Curve::from(
            BSplineCurve::create_canonical(&CanonicalData {
                dim: 3,
                degree: 1,
                control_points: &points,
                form: BSplineCurveForm::Unspecified,
                knot_multiplicities: &multiplicities,
                knots: &knots,
                knot_type: KnotType::Unspecified,
                weights: None,
                trim: None,
            })
            .unwrap(),
        );
        let interval = curve.natural_interval();
        let mut fail = DropCurveFail::default();
        let made = brute_force(
            &k, &mut b, eu, e, &surface, &natural, &curve, &interval, false, true, &mut fail,
        )
        .unwrap();
        // the trim ends where its edge ends, past the seam, on the face's lower border
        let uv = made.curve.evaluate_point(&k, interval.max()).unwrap();
        assert!(
            uv.x < natural.u_min() && uv.y.abs() < 1e-9,
            "the trim ends at {uv:?}"
        );
        assert!(
            (made.max_dist_to_surf - 0.025).abs() < 1e-9,
            "the trim's distance from the surface is {}",
            made.max_dist_to_surf
        );
    }

    #[test]
    fn uv_trim_fix_survives_edge_zone_kernel() {
        use crate::nurbs::b_spline_curve::p1::NurbCircleParam;
        use crate::nurbs::b_spline_curve::BSplineCurve;

        {
            let k = Kernel::default();
            let uv = BSplineCurve::create_circle_segment(
                2,
                &Axis2Placement::default(),
                0.14,
                0.0,
                180.0,
                NurbCircleParam::Quadratic,
            )
            .unwrap();
            let domain = uv.natural_interval();
            let knot = uv.knots(None).unwrap().0[1];
            let original = Curve::from(uv);
            let mut b = Brep::new();
            let v0 = b.add_vertex(Vec3::ZERO).unwrap();
            let v1 = b.add_vertex(Vec3::X).unwrap();
            let edge = b.add_edge(v0, v1).unwrap();
            let this = b
                .add_edgeuse_record(Edgeuse {
                    edge: Some(edge),
                    ..Edgeuse::default()
                })
                .unwrap();
            let other = b
                .add_edgeuse_record(Edgeuse {
                    edge: Some(edge),
                    uv_trim_curve: Some(original.clone()),
                    ..Edgeuse::default()
                })
                .unwrap();
            b.edge_mut(edge).unwrap().edgeuses = vec![this, other];
            let mut ivl =
                Extent1d::from_min_max(knot - 3.5e-6 * domain.length(), domain.evaluate(0.9));
            trim_other_uv_curves(&k, &mut b, edge, this, &mut ivl).unwrap();
            let trimmed = b.edgeuse(other).unwrap().uv_trim_curve.as_ref().unwrap();
            let gap = (0..=64)
                .map(|i| {
                    let t = ivl.evaluate(f64::from(i) / 64.0);
                    let gap = (38.0
                        * (trimmed.evaluate_point(&k, t).unwrap()
                            - original.evaluate_point(&k, t).unwrap()))
                    .length();
                    assert!(gap.is_finite());
                    gap
                })
                .fold(0.0, f64::max);
            // the circle segment is rational: WR-575 keeps its short end span, and a UV
            // curve keeps it anyway (WR-441), so the trimmed curve is the original's sub-arc
            assert!(gap < 1e-12, "short UV end span was lost: gap {gap}");
        }
    }

    /// As [`uv_trim_fix_survives_edge_zone_kernel`] on a polynomial UV curve (weights
    /// 1), whose short end span upstream's cleanup removes: the edge-zone kernel the
    /// trim runs in keeps it (WR-441), so the curve does not move.
    #[test]
    fn uv_trim_fix_survives_edge_zone_kernel_on_a_polynomial_curve() {
        use crate::nurbs::b_spline_curve::BSplineCurve;
        use crate::nurbs::math::{CPoint, NOW};
        use crate::nurbs::nurbs_crv::allocate_nurb_curve;

        {
            let k = Kernel::default();
            let r = 0.14;
            let mut nurb = allocate_nurb_curve(4, 2, 7).unwrap();
            nurb.cpts_mut().copy_from_slice(&[
                CPoint::new(r, 0.0, 0.0, NOW),
                CPoint::new(r, r, 0.0, NOW),
                CPoint::new(0.0, r, 0.0, NOW),
                CPoint::new(-r, r, 0.0, NOW),
                CPoint::new(-r, 0.0, 0.0, NOW),
            ]);
            nurb.knots_mut()
                .copy_from_slice(&[0.0, 0.0, 0.0, 0.5, 0.5, 1.0, 1.0, 1.0]);
            let original = Curve::from(BSplineCurve::from_nurb(nurb, 2, false));
            let mut b = Brep::new();
            let v0 = b.add_vertex(Vec3::ZERO).unwrap();
            let v1 = b.add_vertex(Vec3::X).unwrap();
            let edge = b.add_edge(v0, v1).unwrap();
            let this = b
                .add_edgeuse_record(Edgeuse {
                    edge: Some(edge),
                    ..Edgeuse::default()
                })
                .unwrap();
            let other = b
                .add_edgeuse_record(Edgeuse {
                    edge: Some(edge),
                    uv_trim_curve: Some(original.clone()),
                    ..Edgeuse::default()
                })
                .unwrap();
            b.edge_mut(edge).unwrap().edgeuses = vec![this, other];
            let mut ivl = Extent1d::from_min_max(0.5 - 3.5e-6, 0.9);
            trim_other_uv_curves(&k, &mut b, edge, this, &mut ivl).unwrap();
            let trimmed = b.edgeuse(other).unwrap().uv_trim_curve.as_ref().unwrap();
            let gap = (0..=64)
                .map(|i| {
                    let t = ivl.evaluate(f64::from(i) / 64.0);
                    (trimmed.evaluate_point(&k, t).unwrap()
                        - original.evaluate_point(&k, t).unwrap())
                    .length()
                })
                .fold(0.0, f64::max);
            assert!(gap < 1e-12, "short UV end span was lost: gap {gap}");
        }
    }

    /// WR-543 (tangency-labs/solidcore#1383; the fork's tangency-labs/smlib@e36feb1):
    /// of three drop pieces, two that meet end to end (edge parameters [0, 0.4] and
    /// [0.4, 1], the same (u, v) where they meet) are joined on their own parameters and
    /// kept; a shorter piece apart from them is dropped.
    #[test]
    fn longest_drop_run_joins_the_pieces_that_meet() {
        use crate::math::Vec3;
        use crate::nurbs::crv_basic::Curve as NlCurve;
        use crate::nurbs::math::{CPoint, NOW};

        let piece = |t0: f64, t1: f64, a: [f64; 2], b: [f64; 2]| {
            let pts = vec![
                CPoint::new(a[0], a[1], 0.0, NOW),
                CPoint::new(b[0], b[1], 0.0, NOW),
            ];
            let nl = NlCurve::new(pts, 1, vec![t0, t0, t1, t1]).unwrap();
            Curve::from(BSplineCurve::from_nurb(nl, 2, false))
        };
        let k = Kernel::default();
        let plane = Surface::from(
            crate::primitive::api_primitives::create_plane_surface(
                Vec3::new(0.0, 0.0, 0.0),
                1.0,
                1.0,
            )
            .unwrap(),
        );
        let mut pieces = vec![
            piece(0.4, 1.0, [0.4, 0.0], [1.0, 0.0]),
            piece(-0.5, -0.3, [0.5, 0.5], [0.6, 0.5]),
            piece(0.0, 0.4, [0.0, 0.0], [0.4, 0.0]),
        ];
        longest_drop_run(&k, &plane, 1e-6, &mut pieces).unwrap();
        assert_eq!(pieces.len(), 1);
        let run = &pieces[0];
        let ivl = run.natural_interval();
        assert!(
            are_same(ivl.min(), 0.0) && are_same(ivl.max(), 1.0),
            "{ivl:?}"
        );
        let p = run.evaluate_point(&k, 0.4).unwrap();
        assert!((p.x - 0.4).abs() < 1e-12 && p.y.abs() < 1e-12, "{p:?}");
    }

    /// Two drop pieces on consecutive edge parameters whose ends are 0.54 apart in UV, the
    /// pair `remove_topo_edges_mouse_two_struts` drops at its edge's zone tolerance 3.63.
    /// The drop's UV tolerances (3.63 over one plus the plane's speeds, about 1.8) pass the
    /// gap; the join's own end test (`1000 sqrt(eps) (1 + 28.56) = 0.0296`) does not. They
    /// are no run: the longer piece is kept on its own, where joining them failed with
    /// `segments not end to end`.
    #[test]
    fn longest_drop_run_does_not_join_pieces_the_join_refuses() {
        use crate::math::Vec3;
        use crate::nurbs::crv_basic::Curve as NlCurve;
        use crate::nurbs::math::{CPoint, NOW};

        let piece = |t0: f64, t1: f64, a: [f64; 2], b: [f64; 2]| {
            let pts = vec![
                CPoint::new(a[0], a[1], 0.0, NOW),
                CPoint::new(b[0], b[1], 0.0, NOW),
            ];
            let nl = NlCurve::new(pts, 1, vec![t0, t0, t1, t1]).unwrap();
            Curve::from(BSplineCurve::from_nurb(nl, 2, false))
        };
        let k = Kernel::default();
        let plane = Surface::from(
            crate::primitive::api_primitives::create_plane_surface(
                Vec3::new(0.0, 0.0, 0.0),
                1.0,
                1.0,
            )
            .unwrap(),
        );
        let (a_end, b_start) = (
            [28.560_706_814_852_54, 2.175_278_413_029_963],
            [28.465_894_268_602_494, 1.641_316_435_609_047_7],
        );
        // the gap passes the drop's UV tolerances and fails the join's end test
        let gap = Vec3::new(a_end[0] - b_start[0], a_end[1] - b_start[1], 0.0).length();
        assert!(gap > 0.5 && gap < 3.63 / 2.0, "{gap}");
        assert!(!BSplineCurve::ends_meet_for_join(
            Vec3::new(a_end[0], a_end[1], 0.0),
            Vec3::new(b_start[0], b_start[1], 0.0)
        ));
        let mut pieces = vec![
            piece(
                0.0,
                0.847_722_980_184_200_7,
                [28.560_706_814_852_54, 0.0],
                a_end,
            ),
            piece(
                0.847_722_980_184_200_7,
                26.992_802_825_478_737,
                b_start,
                [0.651_850_362_241_519_7, 1.726_906_332_096_931],
            ),
        ];
        longest_drop_run(&k, &plane, 3.630_206_397_575_422_6, &mut pieces).unwrap();
        assert_eq!(pieces.len(), 1);
        let ivl = pieces[0].natural_interval();
        assert!(
            are_same(ivl.min(), 0.847_722_980_184_200_7)
                && are_same(ivl.max(), 26.992_802_825_478_737),
            "the longer piece is kept: {ivl:?}"
        );
    }

    /// A stitch's face bounds worked out ahead are the bounds the cover works out itself, bit for
    /// bit, taken only at the tolerance and fit they were worked out at.
    #[test]
    fn joined_bounds_ahead_are_the_bounds_the_cover_works_out() {
        let (k, mut b, e, _) = box_with_moved_trim(0.0);
        // (an edge the stitch joined: its uses carry no UV trim yet)
        for eu in b.edge(e).unwrap().edgeuses.clone() {
            b.edgeuse_mut(eu).unwrap().uv_trim_curve = None;
        }
        let faces = crate::topology::edge::faces(&b, e, None).unwrap();
        assert_eq!(faces.len(), 2);
        let mut ahead = JoinedBoundsAhead::new(&k, &mut b, &[(e, faces.clone())]);
        if ahead.bounds.is_empty() {
            // (one core, or another test's call holds the workers: nothing worked out ahead)
            return;
        }
        let tol = b.edge(e).unwrap().tolerance;
        let fit = fit_tolerance(&k, &mut b, e).unwrap();
        let here: Vec<Option<f64>> = faces
            .iter()
            .map(|&f| edge_face_gap_bound(&k, &b, e, f, fit, [tol, f64::INFINITY]).unwrap())
            .collect();
        let taken = ahead
            .take(&k, e, faces[0], tol, fit)
            .expect("worked out ahead");
        assert_eq!(taken.gap.map(f64::to_bits), here[0].map(f64::to_bits));
        // (at another tolerance the bound is dropped, and the cover works it out)
        assert!(ahead.take(&k, e, faces[1], 2.0 * tol, fit).is_none());
        assert!(ahead.take(&k, e, faces[1], tol, fit).is_none());
    }

    /// A 1 x 2 x 3 box, one of its line edges with a trim moved `d` off it in UV, square to
    /// the trim and toward the middle of its plane's parameter box (a trim off the box is
    /// not bounded): the box, the edge and the edge use whose trim moved.
    fn box_with_moved_trim(d: f64) -> (Kernel, Brep, EdgeId, EdgeuseId) {
        moved_trim_box([1.0, 2.0, 3.0], d, 0).unwrap()
    }

    /// [`box_with_moved_trim`] for a box of sides `dims`, the trim moved the `n`-th of the
    /// held trims of the edges with two or more (in edge order, then use order); `None` past
    /// the last.
    fn moved_trim_box(
        dims: [f64; 3],
        d: f64,
        n: usize,
    ) -> Option<(Kernel, Brep, EdgeId, EdgeuseId)> {
        use crate::nurbs::b_spline_curve::BSplineCurve;
        use crate::nurbs::crv_basic::Curve as NlCurve;
        use crate::nurbs::math::{CPoint, NOW, NOZ};
        let mut k = Kernel::default();
        let mut b = crate::primitive::api_primitives::create_box(
            &mut k,
            Point3::new(0.0, 0.0, 0.0),
            dims[0],
            dims[1],
            dims[2],
        )
        .unwrap();
        let (e, x) = b
            .edge_list()
            .iter()
            .flat_map(|&e| {
                let uses = &b.edge(e).unwrap().edgeuses;
                let trimmed: Vec<EdgeuseId> = uses
                    .iter()
                    .copied()
                    .filter(|&x| b.edgeuse(x).unwrap().uv_trim_curve.is_some())
                    .collect();
                let held = if trimmed.len() >= 2 {
                    trimmed
                } else {
                    Vec::new()
                };
                held.into_iter().map(move |x| (e, x))
            })
            .nth(n)?;
        let iv = b.edge(e).unwrap().interval;
        let [a, z] = [iv.min(), iv.max()].map(|t| {
            let trim = b.edgeuse(x).unwrap().uv_trim_curve.as_ref().unwrap();
            trim.evaluate_point(&k, t).unwrap()
        });
        let f = crate::topology::edgeuse::p1::face(&b, x).unwrap().unwrap();
        let bx = b
            .face(f)
            .unwrap()
            .surface
            .as_ref()
            .unwrap()
            .natural_uv_domain_if_built();
        let (mx, my) = (0.5 * (bx.min.x + bx.max.x), 0.5 * (bx.min.y + bx.max.y));
        let (nx, ny) = (a.y - z.y, z.x - a.x);
        let len = (nx * nx + ny * ny).sqrt();
        let toward = if (mx - a.x) * nx + (my - a.y) * ny >= 0.0 {
            1.0
        } else {
            -1.0
        };
        let (dx, dy) = (toward * d * nx / len, toward * d * ny / len);
        let pw = vec![
            CPoint::new(a.x + dx, a.y + dy, NOZ, NOW),
            CPoint::new(z.x + dx, z.y + dy, NOZ, NOW),
        ];
        let nl = NlCurve::new(pw, 1, vec![iv.min(), iv.min(), iv.max(), iv.max()]).unwrap();
        b.edgeuse_mut(x).unwrap().uv_trim_curve =
            Some(Curve::from(BSplineCurve::from_nurb(nl, 2, false)));
        Some((k, b, e, x))
    }

    /// WR-450 (#18923) with "Certify geometry" off: the carried-trim gate samples the gap at
    /// equal parameters instead of proving it, and still refuses a trim that slips. On a box
    /// edge a held trim is replaced by a quadratic B-spline on the same UV segment whose middle
    /// control point is moved `s` of the way along it: the same image (its distance from the edge
    /// as curves is 0), but at the middle of the edge's interval its point is `s / 2` of the
    /// edge's length from the edge's point. Both settings give a bound past the tolerance for it
    /// (the sample sees the slip, so Fast proves it as Certify does), and both pass the trim the
    /// box came with (Fast from its samples, at twice the gap seen).
    #[test]
    fn a_slipped_trim_is_refused_at_equal_parameters_with_certify_off() {
        use crate::nurbs::b_spline_curve::BSplineCurve;
        use crate::nurbs::crv_basic::Curve as NlCurve;
        use crate::nurbs::math::{CPoint, NOW, NOZ};
        for certify in [true, false] {
            let (mut k, b, e, x) = box_with_moved_trim(0.0);
            k.certify_geometry = certify;
            let tol = b.edge(e).unwrap().tolerance;
            let iv = b.edge(e).unwrap().interval;
            let kept = b.edgeuse(x).unwrap().uv_trim_curve.clone().unwrap();
            let bound = |trim: &Curve| {
                trim_same_parameter_deviation_bound(&k, &b, x, trim, tol, [tol, tol], Some(64))
                    .unwrap()
                    .unwrap()
            };
            let held = bound(&kept);
            assert!(
                held <= tol,
                "certify {certify}: the box's own trim {held:e} within {tol:e}"
            );
            let [a, z] = [iv.min(), iv.max()].map(|t| kept.evaluate_point(&k, t).unwrap());
            let s = 0.2;
            let m = |c: f64, d: f64| 0.5 * (c + d) + s * (d - c);
            let pw = vec![
                CPoint::new(a.x, a.y, NOZ, NOW),
                CPoint::new(m(a.x, z.x), m(a.y, z.y), NOZ, NOW),
                CPoint::new(z.x, z.y, NOZ, NOW),
            ];
            let knots = vec![iv.min(), iv.min(), iv.min(), iv.max(), iv.max(), iv.max()];
            let nl = NlCurve::new(pw, 2, knots).unwrap();
            let slipped = Curve::from(BSplineCurve::from_nurb(nl, 2, false));
            let gap = bound(&slipped);
            assert!(
                gap > tol,
                "certify {certify}: a slipped trim {gap:e} past {tol:e}"
            );
        }
    }

    /// #20373 review: a joined edge's trim cover ([`cover_joined_edge_trims`]) keeps a raise
    /// only where the raised tube and vertex balls are proved clear of topology they do not
    /// bound. On a 1 x 2 x 3 box an edge whose trim moved `1e-4` is raised to its bound (the
    /// tube is `1` and more from every face and edge it does not bound). On a box `5e-5` thick
    /// the same raise would reach the face across the thickness: an edge whose trim moved
    /// `1e-4` in a wide face, with a bound above its tolerance, keeps the tolerances it came
    /// with, and so do its vertices.
    #[test]
    fn a_joined_trim_raise_whose_tube_would_reach_is_withheld() {
        let (k, mut b, e, x) = box_with_moved_trim(1e-4);
        let before = b.edge(e).unwrap().tolerance;
        let trim = b.edgeuse(x).unwrap().uv_trim_curve.clone().unwrap();
        let bound = raised_trim_bound(&k, &b, x, &trim, before, true)
            .unwrap()
            .unwrap();
        assert!(bound > before, "{bound:e} over {before:e}");
        cover_joined_edge_trims(&k, &mut b, e).unwrap();
        assert!(b.edge(e).unwrap().tolerance >= bound, "a clear raise kept");
        let mut withheld = 0;
        for n in 0.. {
            let Some((k, mut b, e, x)) = moved_trim_box([1.0, 2.0, 5e-5], 1e-4, n) else {
                break;
            };
            let before = b.edge(e).unwrap().tolerance;
            let trim = b.edgeuse(x).unwrap().uv_trim_curve.clone().unwrap();
            let Some(bound) = raised_trim_bound(&k, &b, x, &trim, before, true).unwrap() else {
                continue;
            };
            if !(bound > before && within_edge_tolerance_limit(&b, bound)) {
                continue;
            }
            let (v0, v1) = crate::topology::edge::start_end_vertices(&b, e).unwrap();
            let ends: Vec<_> = [v0, v1].into_iter().flatten().collect();
            let held: Vec<f64> = ends
                .iter()
                .map(|&v| b.vertex(v).unwrap().tolerance)
                .collect();
            // (the same box raised to the bound: its tube reaches)
            let (_, mut probe, _, _) = moved_trim_box([1.0, 2.0, 5e-5], 1e-4, n).unwrap();
            crate::topology::edge::set_tolerance(&mut probe, e, bound, true, true).unwrap();
            if !crate::topology::brep::validation::edge_tube_reaches(&k, &mut probe, e).unwrap() {
                continue;
            }
            cover_joined_edge_trims(&k, &mut b, e).unwrap();
            assert_eq!(b.edge(e).unwrap().tolerance, before, "edge {}", e.index());
            for (&v, &t) in ends.iter().zip(&held) {
                assert_eq!(b.vertex(v).unwrap().tolerance, t);
            }
            withheld += 1;
        }
        assert!(withheld >= 1, "no raise that would reach");
    }

    /// While a file's import sews its faces ([`Kernel::with_long_trims_sampled`],
    /// tangency-labs/solidcraft#37409), the trims of a joined edge of more than
    /// [`SEWN_EDGE_KNOTS`] knots are not proved: the edge keeps its tolerance and no bound is
    /// worked out. The box edge whose trim moved `1e-4`, given 300 knots on the same line, is
    /// raised to its bound outside the import, and with its own few knots inside it too.
    #[test]
    fn a_long_joined_edge_is_not_proved_while_an_import_sews() {
        use crate::nurbs::b_spline_curve::BSplineCurve;
        use crate::nurbs::crv_basic::Curve as NlCurve;
        use crate::nurbs::math::{CPoint, NOW};
        let cover = |long: bool, import: bool| {
            let (mut k, mut b, e, _) = box_with_moved_trim(1e-4);
            if long {
                let iv = b.edge(e).unwrap().interval;
                let line = b.edge(e).unwrap().curve.clone().unwrap();
                let at: Vec<f64> = (0..300)
                    .map(|i| iv.min() + (iv.max() - iv.min()) * f64::from(i) / 299.0)
                    .collect();
                let points = at
                    .iter()
                    .map(|&t| {
                        let p = line.evaluate_point(&k, t).unwrap();
                        CPoint::new(p.x, p.y, p.z, NOW)
                    })
                    .collect();
                let mut knots = vec![iv.min()];
                knots.extend(&at);
                knots.push(iv.max());
                let net = NlCurve::new(points, 1, knots).unwrap();
                b.edge_mut(e).unwrap().curve =
                    Some(Curve::from(BSplineCurve::from_nurb(net, 3, false)));
            }
            assert_eq!(edge_knots(&b, e).unwrap() > SEWN_EDGE_KNOTS, long);
            let before = b.edge(e).unwrap().tolerance;
            let bounds = k.work_counters.trim_deviation_bounds();
            if import {
                k.with_long_trims_sampled(|k| cover_joined_trims(k, &mut b, &[e]))
            } else {
                cover_joined_trims(&k, &mut b, &[e])
            }
            .unwrap();
            let raised = b.edge(e).unwrap().tolerance;
            let proved = k.work_counters.trim_deviation_bounds() - bounds;
            (raised >= 1e-4 * (1.0 - 1e-9), raised == before, proved > 0)
        };
        for (long, import) in [(false, false), (false, true), (true, false)] {
            let got = cover(long, import);
            assert_eq!(got, (true, false, true), "long {long}, import {import}");
        }
        assert_eq!(cover(true, true), (false, true, false));
    }

    /// #20373 review r4: an error once a joined edge may be raised returns with the edge's
    /// and its vertices' old tolerances put back, so no raise stays without its reach proof.
    /// The box edge whose trim moved `1e-4` (a raise that is kept when nothing fails) is run
    /// cancelled at 24 polls spread over those the whole cover makes and at its last two:
    /// each cancelled run returns `Cancelled` with every tolerance as it came (without the
    /// restore, the run cancelled at poll 1401 of 4199 keeps a raise).
    #[test]
    fn a_joined_trim_raise_cut_short_by_an_error_is_put_back() {
        use crate::kernel::CancelToken;
        let state = |b: &Brep, e: EdgeId| {
            let (v0, v1) = crate::topology::edge::start_end_vertices(b, e).unwrap();
            let mut t = vec![b.edge(e).unwrap().tolerance];
            for v in [v0, v1].into_iter().flatten() {
                t.push(b.vertex(v).unwrap().tolerance);
            }
            t
        };
        // (the polls made, and for a run that failed: whether it was `Cancelled`, whether
        // every tolerance is back)
        let run = |n: u64| {
            let (mut k, mut b, e, _) = box_with_moved_trim(1e-4);
            let before = state(&b, e);
            let token = CancelToken::after_polls(n);
            k.set_cancel_token(token.clone());
            let r = cover_joined_edge_trims(&k, &mut b, e);
            k.clear_cancel_token();
            let made = token.polls().unwrap();
            match r {
                Ok(()) => (made, None, state(&b, e) != before),
                Err(err) => (
                    made,
                    Some((err.is_cancelled(), state(&b, e) == before)),
                    false,
                ),
            }
        };
        let (all, failed, raised) = run(u64::MAX);
        assert!(failed.is_none() && raised, "uncancelled, the raise is kept");
        assert!(all > 1, "the cover polls its kernel {all} times");
        // (24 polls spread over the run, and its last two: cancelled in the reach proofs,
        // after the raise)
        let step = usize::try_from(all.div_ceil(24)).unwrap().max(1);
        for n in (1..=all).step_by(step).chain([all - 1, all]) {
            let (_, r, _) = run(n);
            assert_eq!(r, Some((true, true)), "cancelled at poll {n} of {all}");
        }
    }

    /// #20373: a settle round ([`cover_raised_trims`] without `within`) takes a trim's bound
    /// only up to [`SETTLE_RISE`] above the edge's tolerance. A box edge with a trim moved
    /// `1e-4` off it, at a tolerance 1 % under the trim's bound, is left as it is by a settle
    /// round (and raised over the bound by a first round, which takes bounds uncapped); at
    /// a tolerance a thousandth under the bound it is raised to the bound.
    #[test]
    fn a_settle_round_refuses_a_bound_past_its_cap() {
        let (k, mut b, e, x) = box_with_moved_trim(1e-4);
        let trim = b.edgeuse(x).unwrap().uv_trim_curve.clone().unwrap();
        let bound = |b: &Brep, t: f64| {
            raised_trim_bound(&k, b, x, &trim, t, false)
                .unwrap()
                .unwrap()
        };
        let cap = |t: f64| t * (1.0 + SETTLE_RISE) * (1.0 + 4.0 * f64::EPSILON);
        let far = bound(&b, 1e-5) / 1.01;
        b.edge_mut(e).unwrap().tolerance = far;
        let over = bound(&b, far);
        assert!(over > cap(far), "{over:e} past the cap at {far:e}");
        cover_raised_trims(&k, &mut b, e, false).unwrap();
        assert_eq!(b.edge(e).unwrap().tolerance, far, "refused");
        cover_raised_trims(&k, &mut b, e, true).unwrap();
        assert!(
            b.edge(e).unwrap().tolerance >= over,
            "a first round takes it"
        );
        let near = over / (1.0 + 1e-3);
        b.edge_mut(e).unwrap().tolerance = near;
        let within = bound(&b, near);
        assert!(
            within > near && within <= cap(near),
            "{within:e} under the cap at {near:e}"
        );
        cover_raised_trims(&k, &mut b, e, false).unwrap();
        assert_eq!(b.edge(e).unwrap().tolerance, within, "taken");
    }

    /// #20158: mutating an edge's interval, curve, scale, or adjacent surface owner tolerance
    /// without clearing `Edgeuse::max_edge_face_gap` changes the content key and recomputes a
    /// fresh gap instead of returning a stale cached entry.
    #[test]
    fn fit_tolerance_memo_invalidates_on_interval_curve_scale_and_owner_edits() {
        use crate::topology::edgeuse::p1 as eu1;

        let (mut k, mut b, e, _) = box_with_moved_trim(1e-4);
        let k_off = Kernel {
            memoize_curve_caches: false,
            ..Default::default()
        };

        let eus = b.edge(e).unwrap().edgeuses.clone();
        let faces: Vec<FaceId> = eus
            .iter()
            .filter_map(|&eu| eu1::face(&b, eu).unwrap())
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect();
        assert_eq!(faces.len(), 2);

        let half_def = 0.5 * k.tolerances.zone_tol_3d;
        let raised_tol = zone_tol3d(&k, gap_gain(&k) * 3e-4 - half_def);
        b.edge_mut(e).unwrap().tolerance = raised_tol;
        for &eu in &eus {
            b.edgeuse_mut(eu).unwrap().max_edge_face_gap.reset();
        }
        k.caches.clear();
        k.work_counters.reset();

        // Warm the memo, then confirm a hit.
        let base_fit = fit_tolerance(&k, &mut b, e).unwrap();
        assert_eq!(k.work_counters.fit_gap_calcs(), 2);
        assert_eq!(
            fit_tolerance(&k, &mut b, e).unwrap().to_bits(),
            base_fit.to_bits()
        );
        assert_eq!(k.work_counters.fit_gap_calcs(), 2);

        // 1. Mutating edge interval directly (as `edge::set_interval` does).
        let ivl = b.edge(e).unwrap().interval;
        b.edge_mut(e).unwrap().interval =
            Extent1d::from_raw(ivl.min(), ivl.min() + 0.5 * (ivl.max() - ivl.min()));
        let fit_ivl = fit_tolerance(&k, &mut b, e).unwrap();
        assert_eq!(k.work_counters.fit_gap_calcs(), 4);
        assert_eq!(
            fit_ivl.to_bits(),
            fit_tolerance(&k_off, &mut b, e).unwrap().to_bits()
        );

        // 2. Mutating edge curve directly (as edge split / trim in `topology/brep/p9.rs` does).
        // Shift toward the box center `(0.5, 1.0, 1.5)` by `3e-4` on each axis so the curve
        // stays inside both adjacent faces' domains at an exact `3e-4` perpendicular gap.
        let mid_t = 0.5 * (b.edge(e).unwrap().interval.min() + b.edge(e).unwrap().interval.max());
        let mid_pt = b
            .edge(e)
            .unwrap()
            .curve
            .as_ref()
            .unwrap()
            .evaluate_point(&k, mid_t)
            .unwrap();
        let toward_center = |coord: f64, center: f64| if coord < center { 3e-4 } else { -3e-4 };
        let shift = Axis2Placement::new(
            Point3::new(
                toward_center(mid_pt.x, 0.5),
                toward_center(mid_pt.y, 1.0),
                toward_center(mid_pt.z, 1.5),
            ),
            Vec3::X,
            Vec3::Y,
        );
        b.edge_mut(e)
            .unwrap()
            .curve
            .as_mut()
            .unwrap()
            .transform(&k, &shift, None)
            .unwrap();
        let fit_shifted = fit_tolerance(&k, &mut b, e).unwrap();
        assert_eq!(k.work_counters.fit_gap_calcs(), 6);
        assert_eq!(
            fit_shifted.to_bits(),
            fit_tolerance(&k_off, &mut b, e).unwrap().to_bits()
        );
        assert!(
            fit_shifted < base_fit,
            "shifted curve must recompute the new gap ({fit_shifted:e} < {base_fit:e})"
        );

        // 3. Scaling edge and faces uniformly (as `topology/brep/p5.rs` does) doubles the gap.
        let identity = Axis2Placement::default();
        let scale = Some(Vec3::new(2.0, 2.0, 2.0));
        b.edge_mut(e)
            .unwrap()
            .curve
            .as_mut()
            .unwrap()
            .transform(&k, &identity, scale)
            .unwrap();
        for &f in &faces {
            b.face_mut(f)
                .unwrap()
                .surface
                .as_mut()
                .unwrap()
                .transform(&k, &identity, scale)
                .unwrap();
        }
        b.edge_mut(e).unwrap().tolerance = zone_tol3d(&k, gap_gain(&k) * 6e-4 - half_def);
        let fit_scaled = fit_tolerance(&k, &mut b, e).unwrap();
        assert_eq!(k.work_counters.fit_gap_calcs(), 8);
        assert_eq!(
            fit_scaled.to_bits(),
            fit_tolerance(&k_off, &mut b, e).unwrap().to_bits()
        );
        assert!(
            fit_scaled > fit_shifted,
            "scaled edge/face must recompute the doubled gap ({fit_scaled:e} > {fit_shifted:e})"
        );

        // 4. Clearing a single face surface's owner (as `create_uv_trim_curve` does) misses only
        // that face and hits the other face.
        b.face_mut(faces[0])
            .unwrap()
            .surface
            .as_mut()
            .unwrap()
            .set_owner(None);
        let fit_owner = fit_tolerance(&k, &mut b, e).unwrap();
        assert_eq!(k.work_counters.fit_gap_calcs(), 9);
        assert_eq!(
            fit_owner.to_bits(),
            fit_tolerance(&k_off, &mut b, e).unwrap().to_bits()
        );
    }

    /// #20158: `FitGapMemo` stays bounded at `FIT_GAP_MEMO_CAPACITY` with FIFO eviction.
    #[test]
    fn fit_gap_memo_evicts_oldest_entries_past_capacity() {
        let mut memo = FitGapMemo::default();
        let total = FIT_GAP_MEMO_CAPACITY + 3;
        for i in 0..total {
            memo.insert(i as ContentId, CachedFitGap::Measured(i as f64));
        }
        assert_eq!(memo.len(), FIT_GAP_MEMO_CAPACITY);
        for i in 0..3 {
            assert_eq!(memo.get(i as ContentId), None);
        }
        for i in 3..total {
            assert_eq!(
                memo.get(i as ContentId),
                Some(CachedFitGap::Measured(i as f64))
            );
        }
    }

    /// #20158: `ProceduralBlend` faces get an iterative `eval_content` digest, are memoized by
    /// `fit_tolerance`, invalidate when `blend_net_tolerance` changes (`NetScope`), and share
    /// cached entries across kernels sharing `Caches::fit_gap_memo` (as boolean cache kernels do).
    #[test]
    fn fit_tolerance_memoizes_procedural_blends_and_tracks_blend_net_tolerance() {
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::surface::procedural_blend::{BlendDefinitionInput, NetScope, ProceduralBlend};
        use crate::topology::edgeuse::p1 as eu1;

        let (mut k, mut b, e, _) = box_with_moved_trim(1e-4);
        let eus = b.edge(e).unwrap().edgeuses.clone();
        let face = eus
            .iter()
            .find_map(|&eu| eu1::face(&b, eu).unwrap())
            .unwrap();
        let orig = b.face(face).unwrap().surface.as_ref().unwrap();
        let owner = orig.owner();
        let owner_tol = orig.owner_zone_tol_3d();

        let square = |z: f64| {
            BSplineSurface::create_bilinear_surface(
                Point3::new(0.0, 0.0, z),
                Point3::new(10.0, 0.0, z),
                Point3::new(0.0, 10.0, z),
                Point3::new(10.0, 10.0, z),
            )
            .unwrap()
        };
        let line = || {
            BSplineCurve::create_line_segment(
                3,
                Point3::new(0.0, 0.0, 0.0),
                Point3::new(1.0, 0.0, 0.0),
            )
            .unwrap()
        };
        let s0 = Surface::from(square(0.0));
        let s1 = Surface::from(square(1.0));
        let (leader, seed0, seed1) = (line(), line(), line());
        let input = BlendDefinitionInput {
            supports: [&s0, &s1],
            sides: [1.0, -1.0],
            offsets: [2.0, 2.0],
            law: None,
            order: 1,
            thumbweight: 0.0,
            leader: &leader,
            seeds: [&seed0, &seed1],
            bound: 1e-6,
            chamfer: None,
        };
        let pb = ProceduralBlend::create(&k, &square(0.0), &input, |_, w| w < 1.0).unwrap();
        let mut pb_surface = Surface::from(pb);
        pb_surface.set_owner(owner);
        pb_surface.set_owner_zone_tol_3d(owner_tol);
        assert!(pb_surface.content(&mut Digest::new()).is_some());
        assert!(pb_surface.eval_content(&mut Digest::new()).is_some());
        b.face_mut(face).unwrap().surface = Some(pb_surface);

        b.edge_mut(e).unwrap().tolerance = 1e-3;
        for &eu in &eus {
            b.edgeuse_mut(eu).unwrap().max_edge_face_gap.reset();
        }
        k.caches.clear();
        k.work_counters.reset();

        let k_off = Kernel {
            memoize_curve_caches: false,
            ..Default::default()
        };
        let fit_exact = fit_tolerance(&k, &mut b, e).unwrap();
        assert_eq!(k.work_counters.fit_gap_calcs(), 2);
        assert_eq!(
            fit_tolerance(&k, &mut b, e).unwrap().to_bits(),
            fit_exact.to_bits()
        );
        assert_eq!(k.work_counters.fit_gap_calcs(), 2);
        assert_eq!(
            fit_exact.to_bits(),
            fit_tolerance(&k_off, &mut b, e).unwrap().to_bits()
        );

        // Changing `blend_net_tolerance` (`NetScope`) changes the digest and recomputes.
        let fit_net = NetScope::with_net(&k, || {
            let first = fit_tolerance(&k, &mut b, e).unwrap();
            assert_eq!(k.work_counters.fit_gap_calcs(), 4);
            let second = fit_tolerance(&k, &mut b, e).unwrap();
            assert_eq!(k.work_counters.fit_gap_calcs(), 4);
            assert_eq!(second.to_bits(), first.to_bits());
            first
        });
        let fit_net_off = NetScope::with_net(&k_off, || fit_tolerance(&k_off, &mut b, e).unwrap());
        assert_eq!(fit_net.to_bits(), fit_net_off.to_bits());

        // A child kernel sharing `fit_gap_memo` (as boolean cache kernels do) hits immediately.
        let mut k_child = Kernel::default();
        k_child.caches.fit_gap_memo = std::sync::Arc::clone(&k.caches.fit_gap_memo);
        let fit_child = fit_tolerance(&k_child, &mut b, e).unwrap();
        assert_eq!(k_child.work_counters.fit_gap_calcs(), 0);
        assert_eq!(fit_child.to_bits(), fit_exact.to_bits());

        // A kernel inside a Boolean (tangency-labs/solidcore#3521) finds the gaps its operand's
        // check measured: the gap sample never reads the Boolean flag.
        let mut k_boolean = Kernel::default();
        k_boolean.caches.fit_gap_memo = std::sync::Arc::clone(&k.caches.fit_gap_memo);
        k_boolean.context.set_doing_boolean(true);
        let fit_boolean = fit_tolerance(&k_boolean, &mut b, e).unwrap();
        assert_eq!(k_boolean.work_counters.fit_gap_calcs(), 0);
        assert_eq!(fit_boolean.to_bits(), fit_exact.to_bits());
    }

    /// T-5017, T-5010: a trim written with a run of micro-spans (a drop along a traced edge,
    /// here a box's straight trim as a cubic whose middle holds 20 spans of `1e-9`) has
    /// coincident control points the check refuses (test 15). It is refitted compact: fewer
    /// control points, no span under the floor, the check passes it, and its proved distance
    /// from the drop leaves the edge's tolerance unraised. A trim the check passes is kept.
    #[test]
    fn a_dropped_trim_the_check_refuses_for_micro_spans_is_refitted_compact() {
        use crate::geom::assert_array::ObjectKey;
        use crate::nurbs::b_spline_curve::p1::{BSplineCurveForm, CanonicalData, KnotType};
        let mut k = Kernel::default();
        let b = crate::primitive::api_primitives::create_box(
            &mut k,
            Point3::new(0.0, 0.0, 0.0),
            10.0,
            20.0,
            30.0,
        )
        .unwrap();
        let (eu, e, trim) = b
            .edgeuses()
            .iter()
            .find_map(|(eu, u)| Some((eu, u.edge?, u.uv_trim_curve.clone()?)))
            .unwrap();
        let domain = crate::topology::edge::interval(&b, e).unwrap();
        let (t0, t1) = (domain.min(), domain.max());
        let p0 = trim.evaluate_point(&k, t0).unwrap();
        let p1 = trim.evaluate_point(&k, t1).unwrap();
        // the straight trim as a cubic: knots t0 x4, the middle run, t1 x4; control points at
        // the knots' Greville abscissae (a cubic B-spline reproduces a line exactly there)
        let mid = 0.5 * (t0 + t1);
        let mut knots = vec![t0];
        knots.extend((0..20).map(|i| mid + 1e-9 * f64::from(i)));
        knots.push(t1);
        let mut mults = vec![4];
        mults.extend(std::iter::repeat_n(1, 20));
        mults.push(4);
        let flat: Vec<f64> = knots
            .iter()
            .zip(&mults)
            .flat_map(|(&t, &m)| std::iter::repeat_n(t, m))
            .collect();
        let points: Vec<Vec3> = (0..flat.len() - 4)
            .map(|i| {
                let g = (flat[i + 1] + flat[i + 2] + flat[i + 3]) / 3.0;
                let s = (g - t0) / (t1 - t0);
                Vec3::new(p0.x + s * (p1.x - p0.x), p0.y + s * (p1.y - p0.y), 0.0)
            })
            .collect();
        let mut dense = BSplineCurve::create_canonical(&CanonicalData {
            dim: 3,
            degree: 3,
            control_points: &points,
            form: BSplineCurveForm::Unspecified,
            knot_multiplicities: &mults,
            knots: &knots,
            knot_type: KnotType::Unspecified,
            weights: None,
            trim: None,
        })
        .unwrap();
        dense.convert_to_2d().unwrap();
        let fu = faceuse(&b, eu).unwrap().unwrap();
        let f = faceuse_face(&b, fu).unwrap().unwrap();
        let surface = b.face(f).unwrap().surface.clone().unwrap();
        let passes = |c: &BSplineCurve| {
            c.assert_valid_on(&k, None, true, ObjectKey(0), Some(&surface))
                .unwrap()
        };
        assert!(!passes(&dense), "the dense trim is refused");
        let made = compact_refused_trim(
            &k,
            &b,
            eu,
            CreatedUvTrimCurve {
                curve: Curve::from(dense),
                max_dist_to_surf: 0.0,
                max_deviation: None,
            },
        )
        .unwrap();
        let CurveKind::BSpline(compact) = made.curve.kind() else {
            panic!("a B-spline");
        };
        assert!(compact.nurb_ref().unwrap().cpts().len() < points.len());
        assert!(passes(compact), "the refit passes the check");
        let tol = b.edge(e).unwrap().tolerance;
        assert!(
            made.max_dist_to_surf <= 0.5 * tol,
            "{} raises {tol}",
            made.max_dist_to_surf
        );
        for i in 0..=100 {
            let t = t0 + (t1 - t0) * f64::from(i) / 100.0;
            let a = made.curve.evaluate_point(&k, t).unwrap();
            let s = (t - t0) / (t1 - t0);
            let gap = det::hypot(
                a.x - (p0.x + s * (p1.x - p0.x)),
                a.y - (p0.y + s * (p1.y - p0.y)),
            );
            assert!(gap <= made.max_dist_to_surf + 1e-12, "at {t}: {gap:e}");
        }
        // the box's own trim passes the check and is kept to the bit
        let kept = compact_refused_trim(
            &k,
            &b,
            eu,
            CreatedUvTrimCurve {
                curve: trim.clone(),
                max_dist_to_surf: 0.0,
                max_deviation: None,
            },
        )
        .unwrap();
        assert_eq!(format!("{:?}", kept.curve), format!("{trim:?}"));
    }

    #[test]
    fn finish_respects_hold_trim_raise_and_validate_only() {
        let call_finish = |k: &Kernel, b: &mut Brep, e: EdgeId| {
            let mut max_dist = 1.0e-2;
            let mut max_dev = None;
            finish(k, b, e, 2, false, &mut max_dist, &mut max_dev, 0.0).unwrap();
            b.edge(e).unwrap().tolerance
        };

        let (k, mut held_brep, edges) = sphere_edges(Point3::ZERO);
        let (e, _, _) = edges[0];
        let orig_tol = held_brep.edge(e).unwrap().tolerance;
        assert_eq!(orig_tol, 1e-5);
        let held_tol = k.with_held_trim_raise_ref(|k| call_finish(k, &mut held_brep, e));
        assert_eq!(held_tol, orig_tol);

        let (k, mut val_brep, edges) = sphere_edges(Point3::ZERO);
        let (e, _, _) = edges[0];
        val_brep.set_validate_only(true);
        let val_tol = call_finish(&k, &mut val_brep, e);
        assert_eq!(val_tol, orig_tol);

        let (k, mut normal_brep, edges) = sphere_edges(Point3::ZERO);
        let (e, _, _) = edges[0];
        let normal_tol = call_finish(&k, &mut normal_brep, e);
        assert!(
            normal_tol > orig_tol,
            "expected ordinary finish(ii=2) to raise tolerance from {orig_tol}, got {normal_tol}"
        );
    }

    #[test]
    fn evaluate_binormal_reads_inside_edge_interval_at_c0_knot() {
        use crate::nurbs::knots::Side;
        use crate::primitive::api_primitives::create_box;

        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Point3::ZERO, 2.0, 2.0, 2.0).unwrap();

        // Find a planar face on z = 0 and one of its loop edgeuses.
        let (eu, e) = b
            .edgeuses()
            .ids()
            .find_map(|eu| {
                let e = b.edgeuse(eu).ok()?.edge?;
                let f = super::super::p1::face(&b, eu).ok()??;
                let s = b.face(f).ok()?.surface.as_ref()?;
                let p = s.evaluate_point(&k, Point2::new(0.0, 0.0)).ok()?;
                let n = s
                    .evaluate_normal(&k, Point2::new(0.0, 0.0), Side::Left, Side::Left)
                    .ok()?;
                (p.z.abs() < 1e-9 && n.z.abs() > 0.99).then_some((eu, e))
            })
            .unwrap();

        // Build one composite curve with a 90-degree C0 kink at `t = 1.0`:
        // `[0, 1]` runs along `+X` (`(0,0,0) -> (1,0,0)`),
        // `[1, 2]` runs along `+Y` (`(1,0,0) -> (1,1,0)`).
        let seg1 =
            BSplineCurve::create_line_segment(3, Point3::ZERO, Point3::new(1.0, 0.0, 0.0)).unwrap();
        let seg2 = BSplineCurve::create_line_segment(
            3,
            Point3::new(1.0, 0.0, 0.0),
            Point3::new(1.0, 1.0, 0.0),
        )
        .unwrap();
        let mut pieces = vec![seg1, seg2];
        let joined = BSplineCurve::create_by_joining(&mut pieces, None).unwrap();
        let nat = joined.natural_interval();
        let kink = 0.5 * (nat.min() + nat.max());
        b.edge_mut(e).unwrap().curve = Some(Curve::from(joined));
        b.edgeuse_mut(eu).unwrap().uv_trim_curve = None;

        // Sub-edge ending at `kink` (`[min, kink]`): must read the `+X` span
        // (`from_left = false` -> `knots::Side::Right`, span `(u-, kink]`), so its
        // binormal on the z = 0 plane lies along `+-Y`.
        b.edge_mut(e).unwrap().interval = Extent1d::from_min_max(nat.min(), kink);
        let upper =
            evaluate_binormal(&k, &mut b, eu, kink, true, &BinormalOptions::default()).unwrap();
        assert!(
            upper.binormal.y.abs() > 0.99 && upper.binormal.x.abs() < 1e-6,
            "upper endpoint at C0 knot must use left span (+X -> binormal +-Y), got {:?}",
            upper.binormal
        );

        // Sub-edge starting at `kink` (`[kink, max]`): must read the `+Y` span
        // (`from_left = true` -> `knots::Side::Left`, span `[kink, u+)`), so its
        // binormal on the z = 0 plane lies along `+-X`.
        b.edge_mut(e).unwrap().interval = Extent1d::from_min_max(kink, nat.max());
        let lower =
            evaluate_binormal(&k, &mut b, eu, kink, true, &BinormalOptions::default()).unwrap();
        assert!(
            lower.binormal.x.abs() > 0.99 && lower.binormal.y.abs() < 1e-6,
            "lower endpoint at C0 knot must use right span (+Y -> binormal +-X), got {:?}",
            lower.binormal
        );
    }

    /// A pole-straightened 2D trim holds no z in any control point, whether its points came in
    /// with z = 0 (as a drop onto a face leaves them) or with no z, rational or not.
    #[test]
    fn a_straightened_two_d_trim_holds_no_z_in_any_control_point() {
        use crate::nurbs::crv_basic::Curve as Nurb;
        use crate::nurbs::math::{CPoint, NOW, NOZ};
        for (z, rational) in [(0.0, false), (NOZ, false), (0.0, true), (NOZ, true)] {
            let w = |i: usize| if rational { 1.0 + 0.25 * i as f64 } else { NOW };
            let pw: Vec<CPoint> = (0..4)
                .map(|i| {
                    let (x, y) = (0.25 * i as f64, if i == 0 { 0.0 } else { 1.0 });
                    let s = if rational { w(i) } else { 1.0 };
                    CPoint::new(x * s, y * s, z, w(i))
                })
                .collect();
            let knots = vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
            let trim = BSplineCurve::from_nurb(Nurb::new(pw, 3, knots).unwrap(), 2, false);
            // the first two points on the line into the pole, the others kept
            let moved: Vec<([f64; 2], f64)> = (0..4)
                .map(|i| {
                    let p = if i < 2 {
                        [0.25, 0.5 * i as f64]
                    } else {
                        [0.25 * i as f64, 1.0]
                    };
                    (p, if rational { w(i) } else { 1.0 })
                })
                .collect();
            let out = with_control_points(&trim, &moved, rational).unwrap();
            assert_eq!(out.dim(), 2, "z {z}, rational {rational}");
            let zs: Vec<f64> = out.control_points().unwrap().iter().map(|c| c.z).collect();
            assert!(
                zs.iter().all(|&z| z == NOZ),
                "z {z}, rational {rational}: {zs:?}"
            );
            let at = out.evaluate_point(0.0).unwrap();
            assert!((at.x - 0.25).abs() < 1e-12 && at.y.abs() < 1e-12, "{at:?}");
        }
    }

    /// A trim into a pole whose end span strays off its meridian takes the parameter the trim has
    /// at that span's end (solidcraft#32235). The patch is the flat triangle
    /// `S(u, v) = v (1 - u, u, 0)`, its side `v = 0` the pole at the origin; the edge is the
    /// meridian `u = 0`, from the pole to (1, 0, 0), so the exact trim is `(0, t)`. The trim is
    /// two cubic spans of it meeting at `t = 1/8`, the pole's end thrown to `u = -0.5` and the
    /// control point after it to `u = 40`: they go back to `u = 0`, at either end of the trim,
    /// and nothing else moves. So do those of a trim thrown only inside the domain, at both
    /// points or at the second alone. The exact trim comes back as it was, and so does one whose
    /// control points past the end span are not on one meridian (`u = 0.3`, then 0): it has no
    /// meridian to take, and the straight course into the pole, which an exact pole's end gets
    /// then, is not proved. The same holds where the pole's two stored points are 3e-11 apart, a
    /// rounding at 2e5: a side collapsed within the surface's tolerance and not exactly. A second
    /// point 5e-7 off strays by 6e-8 at the span's end, below the 1e-7 the proof resolves, and
    /// stays; one 1e-4 off goes back. A trim whose first two points coincide at the pole, at
    /// `u = 1`, has them spread evenly along `u = 0`, on either patch.
    #[test]
    fn a_trim_thrown_off_the_surface_at_a_pole_takes_its_own_parameter() {
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::nurbs::crv_basic::Curve as Nurb;
        use crate::nurbs::math::{CPoint, NOW, NOZ};
        use crate::nurbs::srf_basic::Surface as Net;
        let p = |x: f64, y: f64| CPoint::new(x, y, 0.0, NOW);
        let k = Kernel::default();
        let patch = |apart: f64| -> Surface {
            let rows = vec![
                vec![p(0.0, 0.0), p(1.0, 0.0)],
                vec![p(0.0, apart), p(0.0, 1.0)],
            ];
            let ends = vec![0.0, 0.0, 1.0, 1.0];
            let net = Net::new(rows, 1, 1, ends.clone(), ends).unwrap();
            Surface::from(BSplineSurface::from_gw_nurb(&net))
        };
        let (exact, rounded) = (patch(0.0), patch(3e-11));
        let sides = |s: &Surface| {
            let found = s.get_singularities(&k, false, false).unwrap();
            (found.singular != 0, found.approx_singular != 0)
        };
        assert_eq!((sides(&exact).0, sides(&rounded)), (true, (false, true)));
        let edge = Extent1d::from_min_max(0.0, 1.0);
        let vs = [
            0.0,
            1.0 / 24.0,
            1.0 / 12.0,
            0.125,
            5.0 / 12.0,
            17.0 / 24.0,
            1.0,
        ];
        let run = |surface: &Surface, us: [f64; 7], second: f64, reversed: bool| {
            let mut given = vs;
            given[1] = second;
            let mut uv: Vec<[f64; 2]> = us.iter().zip(given).map(|(&u, v)| [u, v]).collect();
            let (mut knot, mut line) = (0.125, [Point3::ZERO, Point3::new(1.0, 0.0, 0.0)]);
            if reversed {
                uv.reverse();
                knot = 0.875;
                line.reverse();
            }
            let knots = [vec![0.0; 4], vec![knot; 3], vec![1.0; 4]].concat();
            let points = uv.iter().map(|c| CPoint::new(c[0], c[1], NOZ, NOW));
            let trim = Nurb::new(points.collect(), 3, knots).unwrap();
            let trim = Curve::from(BSplineCurve::from_nurb(trim, 2, false));
            let curve = BSplineCurve::create_line_segment(3, line[0], line[1]).unwrap();
            let out =
                straighten_pole_ends(&k, surface, &Curve::from(curve), &edge, trim, 1e-5).unwrap();
            let points = out.b_spline_base().unwrap().control_points().unwrap();
            let mut got: Vec<[f64; 2]> = points.iter().map(|c| [c.x, c.y]).collect();
            if reversed {
                got.reverse();
            }
            for (g, v) in got.iter().zip(vs) {
                assert!((g[1] - v).abs() <= 1e-15, "{g:?}: v {v}");
            }
            got.iter().map(|g| g[0]).collect::<Vec<f64>>()
        };
        for (surface, reversed) in [
            (&exact, false),
            (&exact, true),
            (&rounded, false),
            (&rounded, true),
        ] {
            let us = |us: [f64; 7]| run(surface, us, vs[1], reversed);
            let stacked = [1.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0];
            assert_eq!(run(surface, stacked, 0.0, reversed), [0.0; 7], "{reversed}");
            let thrown = [-0.5, 40.0, 0.0, 0.0, 0.0, 0.0, 0.0];
            assert_eq!(us(thrown), [0.0; 7], "{reversed}");
            assert_eq!(us([0.0; 7]), [0.0; 7], "{reversed}");
            let inside = [0.5, 0.9, 0.0, 0.0, 0.0, 0.0, 0.0];
            assert_eq!(us(inside), [0.0; 7], "{reversed}");
            let bulged = [0.0, 0.02, 0.0, 0.0, 0.0, 0.0, 0.0];
            assert_eq!(us(bulged), [0.0; 7], "{reversed}");
            let off = [-0.5, 40.0, 0.3, 0.3, 0.0, 0.0, 0.0];
            assert_eq!(us(off), off, "{reversed}");
            if !sides(surface).0 {
                let slight = [0.0, 5e-7, 0.0, 0.0, 0.0, 0.0, 0.0];
                assert_eq!(us(slight), slight, "{reversed}");
                let within = [0.0, 1e-4, 0.0, 0.0, 0.0, 0.0, 0.0];
                assert_eq!(us(within), [0.0; 7], "{reversed}");
            }
        }
    }

    /// A straight edge stored as a fitted cubic, its control points `wobble` off the line in turn, is covered on a flat face with
    /// no search as one stored as a line is, and one off its trim by more than its tolerance is searched and raised as before
    /// (#24180 W225). Counted in bisection pieces.
    #[test]
    fn a_fitted_straight_edge_on_a_flat_face_is_covered_without_a_search_w225() {
        use crate::nurbs::crv_basic::Curve as NlCurve;
        use crate::nurbs::math::{CPoint, NOW};
        use crate::primitive::api_primitives::create_box;

        let fitted = |k: &Kernel, line: &Curve, [a, b]: [f64; 2], wobble: f64| {
            let long = b - a;
            let knots: Vec<f64> = [0.0, 0.0, 0.0, 0.0, 0.3, 0.7, 1.0, 1.0, 1.0, 1.0]
                .iter()
                .map(|t| a + long * t)
                .collect();
            let points = (0..6)
                .map(|i| {
                    let p = line
                        .evaluate_point(k, knots[i + 1..=i + 3].iter().sum::<f64>() / 3.0)
                        .unwrap();
                    let by = if i % 2 == 0 { wobble } else { -wobble };
                    CPoint::new(p.x + by, p.y + by, p.z + by, NOW)
                })
                .collect();
            Curve::from(BSplineCurve::from_nurb(
                NlCurve::new(points, 3, knots).unwrap(),
                3,
                false,
            ))
        };
        for (wobble, raised) in [(1e-7, false), (4e-5, true)] {
            let mut edges = 0;
            for n in 0.. {
                let mut k = Kernel::default();
                let mut b = create_box(&mut k, Point3::ZERO, 2.0, 3.0, 4.0).unwrap();
                let Some(eu) = b.edgeuses().ids().nth(n) else {
                    break;
                };
                let Some(e) = edge(&b, eu).unwrap() else {
                    continue;
                };
                let _ = get_or_create_uv_trim_curve(&k, &mut b, eu, false, false, true).unwrap();
                let Some(trim) = b.edgeuse(eu).unwrap().uv_trim_curve.clone() else {
                    continue;
                };
                if !matches!(trim.kind(), CurveKind::Line(_)) {
                    continue;
                }
                let rec = b.edge(e).unwrap();
                let (tol, range) = (rec.tolerance, [rec.interval.min(), rec.interval.max()]);
                let line = rec.curve.clone().unwrap();
                assert!(tol > 1e-6 && tol < 4e-5, "{tol:e}");
                b.edge_mut(e).unwrap().curve = Some(fitted(&k, &line, range, wobble));
                k.work_counters.reset();
                let bound = raised_trim_bound(&k, &b, eu, &trim, tol, true)
                    .unwrap()
                    .unwrap();
                let pieces = k.work_counters.trim_bisection_pieces();
                assert_eq!(bound > tol, raised, "{bound:e} at {tol:e}");
                assert_eq!(pieces > 0, raised, "{wobble:e}: {pieces} pieces");
                cover_joined_edge_trims(&k, &mut b, e).unwrap();
                let after = b.edge(e).unwrap().tolerance;
                if raised {
                    assert!(after >= bound, "{after:e} under {bound:e}");
                } else {
                    // (its other face's trim may be a spline, which is searched still)
                    assert_eq!(after, tol);
                }
                edges += 1;
            }
            assert!(edges >= 12, "{edges} edges with a straight trim");
        }
    }

    #[test]
    fn plane_affine_fast_path_matches_raised_and_line_trim_bounds_on_box() {
        use crate::primitive::api_primitives::create_box;

        // 1. Exact box planar edges: fast path certifies both UV Line and BSpline trims <= tol.
        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Point3::ZERO, 2.0, 3.0, 4.0).unwrap();
        let mut checked = 0usize;
        let eus: Vec<EdgeuseId> = b.edgeuses().ids().collect();
        for eu in eus {
            let Some(e) = edge(&b, eu).unwrap() else {
                continue;
            };
            let _ = get_or_create_uv_trim_curve(&k, &mut b, eu, false, false, true).unwrap();
            let Some(trim) = b.edgeuse(eu).unwrap().uv_trim_curve.clone() else {
                continue;
            };
            let tol = b.edge(e).unwrap().tolerance;
            let b_within = raised_trim_bound(&k, &b, eu, &trim, tol, true)
                .unwrap()
                .unwrap();
            let b_settle = raised_trim_bound(&k, &b, eu, &trim, tol, false)
                .unwrap()
                .unwrap();
            assert!(
                b_within <= tol,
                "exact box edge within bound {b_within:e} > {tol:e}"
            );
            assert!(
                b_settle <= tol,
                "exact box edge settle bound {b_settle:e} > {tol:e}"
            );
            if let CurveKind::Line(l) = trim.kind() {
                let b_line = line_trim_bound(&k, &b, eu, l, tol, [tol, f64::INFINITY])
                    .unwrap()
                    .unwrap();
                assert!(b_line <= tol, "line_trim_bound {b_line:e} > {tol:e}");
            } else {
                assert!(trim_deviation_within(&k, &b, eu, &trim, tol, tol).unwrap());
                let b_same = trim_same_parameter_deviation_bound(
                    &k,
                    &b,
                    eu,
                    &trim,
                    tol,
                    [tol, f64::INFINITY],
                    None,
                )
                .unwrap()
                .unwrap();
                assert!(b_same <= tol, "same-param bound {b_same:e} > {tol:e}");
            }
            checked += 1;
        }
        assert!(checked > 0, "expected box edges with UV trims");

        // 2. Moved trim (1e-4 off edge): fast path rejects (> tol) and falls back cleanly.
        let (k, b, e, x) = box_with_moved_trim(1e-4);
        let tol = b.edge(e).unwrap().tolerance;
        let trim = b.edgeuse(x).unwrap().uv_trim_curve.clone().unwrap();
        let moved_bound = raised_trim_bound(&k, &b, x, &trim, tol, true)
            .unwrap()
            .unwrap();
        assert!(
            (0.9e-4..=1.2e-4).contains(&moved_bound),
            "moved trim bound must reflect 1e-4 offset, got {moved_bound:e}"
        );
    }

    /// A copy of the plane of `f`, its frame moved `lift` along its normal and turned by `turn`
    /// about its y axis, its parameters scaled by `scale`, over a range past the whole body.
    fn plane_off(b: &Brep, f: FaceId, lift: f64, turn: f64, scale: Vec2) -> Surface {
        use crate::geom::extent2d::Extent2d;
        use crate::surface::surface::SurfaceKind;
        let SurfaceKind::Plane(plane) = b.face(f).unwrap().surface.as_ref().unwrap().kind() else {
            panic!("a flat face");
        };
        let (at, x, y) = (
            plane.position().origin(),
            plane.position().x_axis(),
            plane.position().y_axis(),
        );
        let normal = x.cross(y);
        Surface::from(crate::surface::plane::Plane::new(
            at + normal * lift,
            x * det::cos(turn) + normal * det::sin(turn),
            y,
            scale,
            &Extent2d::from_bounds(-100.0, -100.0, 100.0, 100.0),
        ))
    }

    /// The UV line a drop makes of the straight edge of `eu` on its plane, and the larger of
    /// its ends' distances; `None` for an edge normal to the plane.
    fn dropped_line(k: &Kernel, b: &Brep, eu: EdgeuseId) -> Option<(Curve, f64)> {
        use crate::curve::line::{BoundedLineOptions, Line};
        use crate::surface::surface::SurfaceKind;
        let rec = b.edge(edge(b, eu).unwrap().unwrap()).unwrap();
        let f = crate::topology::edgeuse::p1::face(b, eu).unwrap().unwrap();
        let SurfaceKind::Plane(plane) = b.face(f).unwrap().surface.as_ref().unwrap().kind() else {
            panic!("a flat face");
        };
        let curve = rec.curve.as_ref().unwrap();
        let ends = [rec.interval.min(), rec.interval.max()].map(|t| {
            let p = curve.evaluate_point(k, t).unwrap();
            let uv = plane.project_point_to_uv_domain(p);
            (uv, plane.evaluate_point(uv).distance(p))
        });
        let [(p, dp), (q, dq)] = ends;
        let along = Vec3::new(q.x - p.x, q.y - p.y, 0.0);
        if along.length() < 1e-6 {
            return None;
        }
        let mut line = Line::bounded(
            Point3::new(p.x, p.y, 0.0),
            along,
            &Extent1d::from_min_max(0.0, 1.0),
            &BoundedLineOptions {
                scale: along.length(),
                dim: 2,
                ..BoundedLineOptions::default()
            },
        );
        line.edit_parameterization(&rec.interval).unwrap();
        Some((Curve::from(line), dp.max(dq)))
    }

    /// The bisection's bound of `trim`, asked for as [`trim_raise_distance`] asks for it.
    fn bisected(
        k: &Kernel,
        b: &mut Brep,
        eu: EdgeuseId,
        trim: &Curve,
        upstream: f64,
    ) -> Option<f64> {
        let e = edge(b, eu).unwrap().unwrap();
        let tol = b.edge(e).unwrap().tolerance;
        assert!(tol < 2.0 * upstream, "raises nothing");
        let fit = fit_tolerance(k, b, e).unwrap();
        let limit = crate::geom::tol::LARGE_SMALL_SIZE_RATIO * b.tolerance();
        let within = [0.5 * tol, limit.max(2.0 * upstream)];
        match trim.kind() {
            CurveKind::Line(l) => line_trim_bound(k, b, eu, l, fit, within),
            _ => trim_deviation_bound(k, b, eu, trim, fit, within, None),
        }
        .unwrap()
        .filter(|bound| bound.is_finite())
    }

    /// The raise that `bound`, [`bisected`]'s, decides, below the record limit.
    fn bisected_raise(
        k: &Kernel,
        b: &mut Brep,
        eu: EdgeuseId,
        bound: Option<f64>,
        upstream: f64,
    ) -> f64 {
        let e = edge(b, eu).unwrap().unwrap();
        let tol = b.edge(e).unwrap().tolerance;
        let fit = fit_tolerance(k, b, e).unwrap();
        let covers = |bound: f64, zone: f64| {
            lowered_covers_rounding(b, e, bound, zone).unwrap()
                && other_trims_bound(k, b, eu, fit, zone)
                    .unwrap()
                    .is_some_and(|gap| gap <= zone)
        };
        match bound {
            Some(x) if x > 2.0 * upstream && within_edge_tolerance_limit(b, x) => 0.5 * x,
            Some(x) if x < upstream && covers(x, tol.max(2.0 * x)) => x,
            _ => upstream,
        }
    }

    /// Checks one trim whose drop reported `upstream`: its raise is the one the bisection's
    /// bound decides, to the last digit, and one that keeps `upstream` cuts no piece (`k`
    /// remembers no bound, so the bisection made here is not what spares them). Whether the
    /// bisection proved a bound.
    fn raises_as_bisected(
        k: &Kernel,
        b: &mut Brep,
        eu: EdgeuseId,
        trim: &Curve,
        upstream: f64,
    ) -> bool {
        assert!(!k.memoize_curve_caches);
        let gap = closed_trim_gap(k, b, eu, trim).unwrap().expect("a gap");
        let bound = bisected(k, b, eu, trim, upstream);
        assert!(bound.is_none_or(|x| gap.least <= x), "{gap:?} {bound:?}");
        let before = bisected_raise(k, b, eu, bound, upstream);
        let cut = k.work_counters.trim_bisection_pieces();
        let raise = trim_raise_distance(k, b, eu, trim, upstream).unwrap();
        let cut = k.work_counters.trim_bisection_pieces() - cut;
        assert_eq!(raise, before, "{gap:?} {bound:?} {upstream:e}");
        assert!(cut == 0 || gap.most > 2.0 * upstream, "{cut} pieces");
        bound.is_some()
    }

    /// #39019: straight edges off their plane, by the same or by different amounts at their
    /// ends, some nearly normal to it, on planes of plain and scaled parameters, with bounded
    /// lines and the unbounded ones of an imported file, both ways round, at the body's
    /// tolerance, at one raised before and at twice the gap but for the last digit: each raises
    /// its edge as the bisection decides, and no piece is cut for it. An upstream distance that
    /// says too little is still replaced by the bisection's bound.
    #[test]
    fn a_straight_edge_off_its_plane_is_raised_as_bisected() {
        use crate::curve::line::Line;
        let (mut raised, mut unbounded, mut replaced, mut proved) = (0, 0, 0, 0);
        for (lift, turn) in [(5e-4, 0.0), (0.0, 1e-4), (-2e-5, 3e-6), (1e-3, 1.5)] {
            for (infinite, scale) in [(false, Vec2::new(1.0, 1.0)), (true, Vec2::new(2.0, 0.25))] {
                let (mut k, mut b, _, _) = box_with_moved_trim(0.0);
                k.memoize_curve_caches = false;
                if infinite {
                    for (i, e) in b.edge_list().to_vec().into_iter().enumerate() {
                        let rec = b.edge_mut(e).unwrap();
                        let (lo, hi) = (rec.interval.min(), rec.interval.max());
                        let [p, q] = [lo, hi]
                            .map(|t| rec.curve.as_ref().unwrap().evaluate_point(&k, t).unwrap());
                        let v = (q - p) / (hi - lo);
                        // (every other line runs against its parameter)
                        let line = if i % 2 == 0 {
                            Line::infinite(p - v * lo, v, 3, false)
                        } else {
                            Line::infinite(p - v * lo, v * -1.0, 3, true)
                        };
                        assert!(!line.is_bounded());
                        rec.curve = Some(Curve::from(line));
                    }
                }
                for f in b.face_list().to_vec() {
                    let moved = plane_off(&b, f, lift, turn, scale);
                    b.face_mut(f).unwrap().surface = Some(moved);
                }
                let uses: Vec<EdgeuseId> = b.edgeuses().ids().collect();
                for eu in uses {
                    if crate::topology::edgeuse::p1::face(&b, eu)
                        .unwrap()
                        .is_none()
                    {
                        continue;
                    }
                    let Some((trim, upstream)) = dropped_line(&k, &b, eu) else {
                        continue;
                    };
                    let e = edge(&b, eu).unwrap().unwrap();
                    let own = b.edge(e).unwrap().tolerance;
                    // (an edge that near its plane raises nothing)
                    if own >= 2.0 * upstream {
                        continue;
                    }
                    // (each edge at one of the three tolerances in turn)
                    let twice = 2.0 * upstream * (1.0 - f64::EPSILON);
                    let tol = [own, 1.5 * upstream, twice][raised % 3];
                    b.edge_mut(e).unwrap().tolerance = tol.max(own);
                    let bound = raises_as_bisected(&k, &mut b, eu, &trim, upstream);
                    proved += usize::from(bound);
                    raised += 1;
                    unbounded += usize::from(infinite);
                    b.edge_mut(e).unwrap().tolerance = own;
                    let small = 0.3 * upstream;
                    if raised % 3 == 0 && own < 2.0 * small {
                        raises_as_bisected(&k, &mut b, eu, &trim, small);
                        replaced += 1;
                    }
                }
            }
        }
        println!("raised {raised}, proved {proved}, unbounded {unbounded}, replaced {replaced}");
        assert!(proved > 100 && unbounded > 50 && replaced > 30);
    }

    /// #39019: a cylinder's rims, each shared with the curved wall, their caps' planes moved
    /// along the axis: a circle parallel to its plane is as far from it all along, so its raise
    /// needs no piece cut either.
    #[test]
    fn a_circle_parallel_to_its_plane_is_raised_as_bisected() {
        use crate::surface::surface::SurfaceKind;
        let mut raised = 0;
        for lift in [5e-4, -2e-5] {
            let mut k = Kernel::default();
            let mut b = crate::primitive::api_primitives::create_cylinder(
                &mut k,
                Point3::new(1.0, -2.0, 0.5),
                3.0,
                4.0,
            )
            .unwrap();
            k.memoize_curve_caches = false;
            let uses: Vec<EdgeuseId> = b.edgeuses().ids().collect();
            for eu in uses {
                let Some(f) = crate::topology::edgeuse::p1::face(&b, eu).unwrap() else {
                    continue;
                };
                let whole = b.face(f).unwrap().surface.clone().unwrap();
                let SurfaceKind::Plane(plane) = whole.kind() else {
                    continue;
                };
                let Some(trim) = b.edgeuse(eu).unwrap().uv_trim_curve.clone() else {
                    continue;
                };
                b.face_mut(f).unwrap().surface =
                    Some(plane_off(&b, f, lift, 0.0, plane.uv_scale()));
                assert!(raises_as_bisected(&k, &mut b, eu, &trim, lift.abs()));
                b.face_mut(f).unwrap().surface = Some(whole);
                raised += 1;
            }
        }
        assert!(raised >= 4, "{raised}");
    }

    /// Moves every face of a box 5e-4 along its normal and checks each straight trim with
    /// `factor` times its gap for upstream's distance: each raise is the one the bisection's
    /// bound decides. How many it lowers.
    fn lowered_lines(factor: f64) -> usize {
        let (mut k, mut b, _, _) = box_with_moved_trim(0.0);
        k.memoize_curve_caches = false;
        for f in b.face_list().to_vec() {
            let moved = plane_off(&b, f, 5e-4, 0.0, Vec2::new(1.0, 1.0));
            b.face_mut(f).unwrap().surface = Some(moved);
        }
        let uses: Vec<EdgeuseId> = b.edgeuses().ids().collect();
        let mut lowered = 0;
        for eu in uses {
            if crate::topology::edgeuse::p1::face(&b, eu)
                .unwrap()
                .is_none()
            {
                continue;
            }
            let Some((trim, gap)) = dropped_line(&k, &b, eu) else {
                continue;
            };
            let upstream = factor * gap;
            let bound = bisected(&k, &mut b, eu, &trim, upstream);
            let before = bisected_raise(&k, &mut b, eu, bound, upstream);
            let now = trim_raise_distance(&k, &mut b, eu, &trim, upstream).unwrap();
            assert_eq!(now, before, "factor {factor}, upstream {upstream:e}");
            lowered += usize::from(before < upstream);
        }
        lowered
    }

    /// #39019: a distance a hair above the gap, by a ten-millionth to a thousandth of it, is no
    /// rounding: the raise is lowered to the bisection's bound where that is smaller.
    #[test]
    fn a_raise_a_hair_above_the_gap_is_lowered_as_bisected() {
        let lowered = [1.0 + 1e-7, 1.0 + 1e-5, 1.0002, 1.0005, 1.0009].map(lowered_lines);
        println!("lowered {lowered:?}");
        assert!(lowered.iter().sum::<usize>() > 0, "none was lowered");
    }

    /// #39019: a distance well above the gap is lowered too.
    #[test]
    fn a_raise_well_above_the_gap_is_lowered_as_bisected() {
        for factor in [1.01, 1.5, 3.0] {
            assert!(lowered_lines(factor) > 0, "{factor}");
        }
    }

    /// #39019: a cylinder's caps tilted by a hair, over eight directions. The drop reports the
    /// largest distance of the circle's control points, up to 0.06 % above the circle's own:
    /// the raise is the bisection's lower one, not the drop's.
    #[test]
    fn a_slightly_tilted_cap_is_raised_as_bisected() {
        use crate::geom::extent2d::Extent2d;
        use crate::surface::surface::SurfaceKind;
        let (mut compared, mut lowered) = (0, 0);
        for eighth in 0..8 {
            let along = f64::from(eighth) * std::f64::consts::FRAC_PI_4;
            // (the tilt lifts the rim by up to 1.2e-3 of the 5e-4 gap)
            let tilt = 1.2e-3 * 5e-4 / 3.0;
            let mut k = Kernel::default();
            let mut b = crate::primitive::api_primitives::create_cylinder(
                &mut k,
                Point3::new(1.0, -2.0, 0.5),
                3.0,
                4.0,
            )
            .unwrap();
            k.memoize_curve_caches = false;
            let uses: Vec<EdgeuseId> = b.edgeuses().ids().collect();
            for eu in uses {
                let Some(f) = crate::topology::edgeuse::p1::face(&b, eu).unwrap() else {
                    continue;
                };
                let whole = b.face(f).unwrap().surface.clone().unwrap();
                let SurfaceKind::Plane(plane) = whole.kind() else {
                    continue;
                };
                let at = plane.position().origin();
                let (x, y) = (plane.position().x_axis(), plane.position().y_axis());
                let n = x.cross(y);
                let m = n + (x * det::cos(along) + y * det::sin(along)) * tilt;
                let m = m / m.length();
                let u = x - m * x.dot(m);
                let u = u / u.length();
                b.face_mut(f).unwrap().surface =
                    Some(Surface::from(crate::surface::plane::Plane::new(
                        at + n * 5e-4,
                        u,
                        m.cross(u),
                        plane.uv_scale(),
                        &Extent2d::from_bounds(-100.0, -100.0, 100.0, 100.0),
                    )));
                // (the kernel's own drop, with the distance it reports)
                let made = create_uv_trim_curve(&k, &mut b, eu, false, None).unwrap();
                let reported = made.max_dist_to_surf;
                let bound = bisected(&k, &mut b, eu, &made.curve, reported);
                let before = bisected_raise(&k, &mut b, eu, bound, reported);
                let now = trim_raise_distance(&k, &mut b, eu, &made.curve, reported).unwrap();
                assert_eq!(now, before, "{eighth}: {reported:e}");
                compared += 1;
                lowered += usize::from(before < reported);
                b.face_mut(f).unwrap().surface = Some(whole);
            }
        }
        println!("compared {compared}, lowered {lowered}");
        assert!(compared >= 16 && lowered > 0, "{compared} {lowered}");
    }

    /// #39019: no raise is kept on a gap or a distance that is no finite number.
    #[test]
    fn a_raise_is_not_kept_on_numbers_not_finite() {
        use crate::query::curve_surface_gap::GapEnclosure;
        let keeps = |least, most, distance| GapEnclosure { least, most }.keeps_raise(distance);
        assert!(keeps(1.0, 1.0, 1.0));
        assert!(!keeps(1.0, 1.0, 1.0 + f64::EPSILON));
        for bad in [f64::NAN, f64::INFINITY] {
            assert!(!keeps(1.0, 1.0, bad));
            assert!(!keeps(bad, 1.0, 1.0));
            assert!(!keeps(1.0, bad, 1.0));
        }
    }
}
