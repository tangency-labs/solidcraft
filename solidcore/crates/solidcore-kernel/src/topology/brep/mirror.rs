//! `SmBrep::Mirror`: mirrors a B-rep about the XY plane of an axis placement.
//!
//! Upstream: `source/SMLib/src/SmBrep.cpp` (`SmBrep::Mirror`, `sm_ReverseReflectionEdgeuses`,
//! `sm_SwapReflectionShells`), `source/SMLib/inc/SmBrep.h`.
//!
//! | Rust                                            | Upstream                                   |
//! |-------------------------------------------------|--------------------------------------------|
//! | [`mirror`], [`mirror_with_notifications`]       | `SmBrep::Mirror`                           |
//! | [`transform_matrix`], [`transform_matrix_with_notifications`] | `SmBrep::Transform(const double[4][4], SmBoolean)` |
//! | `fold_status` (private)                         | `eStat = std::max(..., eStat)`             |
//! | `Axis2Placement::mirror_point`                  | `SmAxis2Placement::MirrorPoint`            |
//! | `Axis2Placement::mirror_vector`                 | `SmAxis2Placement::MirrorVector`           |
//! | `Curve::create_mirror_curve`                    | `SmCurve::CreateMirrorCurve` (virtual)     |
//! | `Surface::create_mirror_surface`                | `SmSurface::CreateMirrorSurface` (virtual) |
//! | `BSplineSurface::create_mirror_surface`         | `SmBSplineSurface::CreateMirrorSurface`    |
//! | `OffsetSurface::create_mirror_surface`          | `SmOffsetSurface::CreateMirrorSurface`     |
//! | `CrvOnSurf::create_mirror_curve`                | `SmCrvOnSurf::CreateMirrorCurve`           |
//! | `CrvInVolume::create_mirror_curve`              | `SmCrvInVolume::CreateMirrorCurve`         |
//!
//! (`BSplineCurve::create_mirror_curve`, `SrfInVolume::create_mirror_surface`,
//! `topology::brep::p1::reverse_reflection_edgeuses` and `swap_reflection_shells` were
//! ported before this unit.)
//!
//! Deviations: the steps run in upstream's order with its statuses: the editing
//! notifications of the vertices, edges and faces (`Notify` statuses ignored), then
//! `SER` on every curve and surface creation, `CopyAndAddAnalytics`, `ReplaceSurface`,
//! `RemoveUVTrimCurves` and `CreateUVTrimCurves`. An edge's old curve and a face's
//! temporary mirror surface are dropped where upstream deletes them. A curve or surface
//! wrapping a volume (`SmCrvInVolume`, `SmSrfInVolume`) mirrors its own copy of the
//! volume (parts are held by value), where upstream also edits a volume the object does
//! not own. Composite edges do not exist in the arena model (`sEdges` is the edge
//! alone). The NURBs of analytic surfaces without one are made before the infinite region
//! search (`make_missing_nurbs`), where upstream's bounding box makes them lazily. Each
//! face keeps its UV domain across
//! `ReplaceSurface` (upstream's `SetSurface` gives it the new surface's whole natural
//! domain), as `Transform` keeps it when it moves a surface in place: the mirrored surface
//! keeps the face's parameters. The debug drawing code is omitted. No recursion is
//! introduced here.
//!
//! A torus stays a torus (not upstream, #26246). `CopyAndAddAnalytics` has no torus, so
//! upstream's reflected torus face comes back as a surface of revolution or a bare B-spline,
//! where a reflected plane, cylinder, cone or sphere keeps its kind. For a face whose surface
//! is a torus the mirrored torus is built from the source's numbers (the mirror images of the
//! origin and of the x and y axes, the same radii) on the reflected NURB
//! ([`AnalyticSupport::build_unless_found_stands`], which proves the two agree, turning the
//! frame's x axis onto the NURB's first meridian where it must); where it does not prove, the
//! face takes upstream's copy. Recognition is not changed: no other surface becomes a torus.
//!
//! A ball patch stays a ball patch (not upstream, #39662). It is a rational net with the sphere
//! it lies on, the corner where three equal rounds meet, and recognition finds no sphere in such
//! a net: the reflected corner came back as a bare B-spline, whose offset is fitted and never
//! collapses, where a ball's is exact and ends at the ball's centre. The reflected net lies on
//! the reflected sphere, so it takes that as its definition (`mirrored_ball_patch`).
//!
//! [`transform_matrix`] runs upstream's steps and branches in order: the low-work
//! test (where its `AngleBetween` fails, `degenerate_low_work_transform` applies
//! upstream's reading of the matrix only when the result passes the Level 2 check),
//! `SVDecompose` (status ignored upstream; a failure here is `SM_ERR` without
//! touching the B-rep, where upstream reads the arrays the failed call left), then
//! the `Transform` / `Mirror` sequence, every status folded with `std::max` (the error
//! with the largest code is returned; one without an exact status counts as `SM_ERR`).
//! After the decomposition, a failed `SetCanonical` or `AngleBetween` is returned, as
//! the fork does (WR-658), where upstream reads the angle as `0`.

use crate::error::topology::TopologyFailure;
use crate::error::{ignore_status, Failure, Result, SolidError};
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::matrix::Matrix;
use crate::kernel::Kernel;
use crate::math::{Vec3, EFF_ZERO, EFF_ZERO_RAD, HALF_PI};
use crate::query::brep::BrepQuery;
use crate::surface::ball_patch::BallPatch;
use crate::surface::implicit::AnalyticSupport;
use crate::surface::surface::p2::{Surface, SurfaceKind};
use crate::topology::brep::p1::{
    curve_owners, reverse_reflection_edgeuses, surface_owners, swap_reflection_shells,
    SetRegionVoidType,
};
use crate::topology::brep::p5::{
    brep_faces, brep_regions, brep_vertices, find_and_set_infinite_region, notify_edge_pre_edit,
    notify_face_pre_edit, notify_pre_edit, notify_vertex_pre_edit, plain_edit, replace_surface,
    set_edge_curve_owner, set_joined_edge_curve, set_vertex_point, transform_ahead_of_mirror,
    transform_owner_key, transform_with_notifications, with_notifications, EditNotifyEnv,
};
use crate::topology::brep::validation::{check_brep_with_keys, CheckLevel};
use crate::topology::Brep;
use crate::EntityRef;

const OP: &str = "topology::brep::mirror::mirror";

/// `SmBrep::Mirror(crMirrorPlane)`: mirrors every vertex point, edge curve and face
/// surface about the XY plane of `mirror_plane`, reverses the radial order of the edge
/// uses and swaps the shells of the face uses (a reflection turns the B-rep inside out),
/// rebuilds the UV trim curves and, with more than one region, finds the infinite
/// region again.
///
/// # Errors
///
/// `SM_ERR` for an edge curve or face surface of a kind without `CreateMirrorCurve` /
/// `CreateMirrorSurface` (see [`crate::curve::curve::Curve::create_mirror_curve`],
/// [`crate::surface::surface::Surface::create_mirror_surface`]); `InvalidInput` where
/// upstream dereferences null (an edge without curve, a face without surface or
/// face uses); those of the callees.
pub fn mirror(k: &mut Kernel, b: &mut Brep, mirror_plane: &Axis2Placement) -> Result<()> {
    mirror_with_notifications(k, b, mirror_plane, None)
}

/// [`mirror`] notifying through the caller's environment `notifications` (a plain edit
/// under the kernel's identities when `None`).
///
/// # Errors
///
/// Those of [`mirror`].
pub fn mirror_with_notifications(
    k: &mut Kernel,
    b: &mut Brep,
    mirror_plane: &Axis2Placement,
    notifications: Option<&mut EditNotifyEnv<'_>>,
) -> Result<()> {
    if let Some(env) = notifications {
        mirror_in(k, b, mirror_plane, env)
    } else {
        plain_edit(k, b, |k, b, env| mirror_in(k, b, mirror_plane, env))
    }
}

fn mirror_in(
    k: &mut Kernel,
    b: &mut Brep,
    mirror_plane: &Axis2Placement,
    env: &mut EditNotifyEnv<'_>,
) -> Result<()> {
    let owner_keys = env.key_of;
    let mut notifications = Some(env);

    // notify Brep of editing operation
    ignore_status(notify_pre_edit(k, b, notifications.as_deref_mut()))?;

    // mirror every vertex->Point
    for vertex in brep_vertices(b)? {
        let point = b.vertex(vertex)?.point;
        ignore_status(notify_vertex_pre_edit(
            k,
            b,
            vertex,
            notifications.as_deref_mut(),
        ))?;
        set_vertex_point(
            k,
            b,
            vertex,
            mirror_plane.mirror_point(point),
            notifications.as_deref_mut(),
        )?;
    }

    // mirror every edge - reverse radial orderings: for every Brep->Curve
    for edge in curve_owners(b, None, &|e| {
        transform_owner_key(b, EntityRef::Edge(e), owner_keys(EntityRef::Edge(e)))
    })? {
        ignore_status(notify_edge_pre_edit(
            k,
            b,
            edge,
            notifications.as_deref_mut(),
        ))?;
        let new_curve = b
            .edge(edge)?
            .curve
            .as_ref()
            .ok_or_else(|| SolidError::topology(OP, TopologyFailure::EdgeWithoutCurve))?
            .create_mirror_curve(k, mirror_plane)?;
        // SetCurve(pNewCurve, FALSE, FALSE) (status ignored), then SetOwner(pEdge); the
        // old curve is dropped here (upstream deletes it after the edge use reversal)
        set_joined_edge_curve(
            k,
            b,
            edge,
            Some(new_curve),
            false,
            notifications.as_deref_mut(),
        )?;
        set_edge_curve_owner(b, edge, notifications.as_deref_mut())?;
        reverse_reflection_edgeuses(b, edge)?;
    }

    // mirror every face: for every Brep->Surface
    for face in surface_owners(b, None, &|f| {
        transform_owner_key(b, EntityRef::Face(f), owner_keys(EntityRef::Face(f)))
    })? {
        ignore_status(notify_face_pre_edit(
            k,
            b,
            face,
            notifications.as_deref_mut(),
        ))?;
        // Not upstream: the face's UV domain, which `SetSurface` resets to its new surface's
        // natural domain. The mirrored surface is the NURB with its control points reflected,
        // in the same parameters, and its analytic copy keeps them too (it proves the same
        // points at the same parameters, or stays an exact copy, WR-450). So the face keeps
        // the rectangle it had, as `Transform` keeps it when it moves a surface in place.
        let domain = b.face(face)?.uv_domain;
        let source = b
            .face(face)?
            .surface
            .as_ref()
            .ok_or_else(|| SolidError::topology(OP, TopologyFailure::FaceWithoutSurface))?;
        let tmp_surface = source.create_mirror_surface(k, mirror_plane)?;

        // Copy pTmpSurface for new face, when possible as an analytic surface
        // (not upstream, #39662: a ball patch from the source's own sphere; #26246: a torus from
        // the source's own numbers)
        // A proof that cannot be run keeps upstream's copy; only a stop ends the mirror.
        let new_surface = match mirrored_ball_patch(source, &tmp_surface, mirror_plane)? {
            Some(ball) => ball,
            None => match mirrored_torus(k, source, &tmp_surface, mirror_plane) {
                Ok(Some(torus)) => torus,
                Err(e) if e.is_cancelled() => return Err(e),
                Ok(None) | Err(_) => tmp_surface.copy_and_add_analytics(k)?,
            },
        };
        drop(tmp_surface);
        let mut modified = Vec::new();
        replace_surface(
            k,
            b,
            face,
            new_surface,
            false,
            Some(&mut modified),
            true,
            notifications.as_deref_mut(),
        )?;
        // (the face's own domain back, before its UV trims are made again)
        b.face_mut(face)?.uv_domain = domain;

        // for every Face using pSurface - remove UVTrimCurves, swap Faceuse shells
        for f in modified {
            with_notifications(b, notifications.as_deref_mut(), None, |b, env, _| {
                crate::topology::face::p1::remove_uv_trim_curves_with_notifications(b, f, env)
            })?;
            swap_reflection_shells(b, f)?;
        }
    }

    // Brep->Faces - rebuild UVTrimCurves
    for f in brep_faces(b)? {
        with_notifications(b, notifications.as_deref_mut(), None, |b, env, _| {
            crate::topology::face::p3::create_uv_trim_curves_notified(
                k,
                b,
                f,
                true,
                None,
                Some(env),
            )
            .map(|_| ())
        })?;
    }

    // Brep->Regions - FindAndSetInfiniteRegion
    if brep_regions(b)?.len() > 1 {
        make_missing_nurbs(k, b)?;
        // SmTemporaryChangeValue<SmBoolean> sChange(m_bEditingEnabled, FALSE)
        let previous = b.editing_enabled();
        b.set_editing_enabled(false);
        let query = BrepQuery::of_brep(b);
        let result = find_and_set_infinite_region(
            k,
            b,
            &query,
            None,
            SetRegionVoidType::InfiniteRegionSwap,
            None,
        );
        b.set_editing_enabled(previous);
        result?;
    }
    Ok(())
}

/// Not upstream (#39662): the mirror image of the ball patch `source` on `mirrored`, its net
/// reflected: the patch of that net on the sphere about the mirrored centre, of the same radius.
/// The net keeps its weights and parameters, so there is nothing to recognise or prove: every
/// point of it is the image of a point of the source's sphere. `None` where `source` is no ball
/// patch.
///
/// # Errors
///
/// Those of [`BallPatch::create`].
fn mirrored_ball_patch(
    source: &Surface,
    mirrored: &Surface,
    mirror_plane: &Axis2Placement,
) -> Result<Option<Surface>> {
    let (SurfaceKind::BallPatch(ball), SurfaceKind::BSpline(net)) =
        (source.kind(), mirrored.kind())
    else {
        return Ok(None);
    };
    let centre = mirror_plane.mirror_point(ball.centre());
    let image = BallPatch::create(net, centre, ball.radius())?;
    Ok(Some(Surface::from(image)))
}

/// Not upstream (#26246): the mirror image of the torus `source` on `mirrored`, its NURB
/// reflected: the torus at the mirrored origin, in the frame of the mirrored x and y axes (its
/// axis is then against the image of the old one, so the sweep still runs positively about
/// it), with the source's radii. `None` where `source` is no torus, or the torus does not prove on the
/// reflected NURB ([`AnalyticSupport::build_unless_found_stands`]).
///
/// # Errors
///
/// An unported or cancelled error of [`AnalyticSupport::build_unless_found_stands`].
fn mirrored_torus(
    k: &Kernel,
    source: &Surface,
    mirrored: &Surface,
    mirror_plane: &Axis2Placement,
) -> Result<Option<Surface>> {
    let (
        Some(AnalyticSupport::Torus {
            placement,
            major_radius,
            minor_radius,
        }),
        SurfaceKind::BSpline(form),
    ) = (AnalyticSupport::of(source), mirrored.kind())
    else {
        return Ok(None);
    };
    // the z axis is x cross y of the images: the reflection turns the sweep round, and the
    // frame's axis with it
    let support = AnalyticSupport::Torus {
        placement: Axis2Placement::new(
            mirror_plane.mirror_point(placement.origin()),
            mirror_plane.mirror_vector(placement.x_axis()),
            mirror_plane.mirror_vector(placement.y_axis()),
        ),
        major_radius,
        minor_radius,
    };
    // (with no surface found beforehand: `None` unless the torus proves)
    support.build_unless_found_stands(k, form, None)
}

/// Replace mapped vertices, edge curves, and face surfaces on `b`, rebuild UV trim curves
/// for `rebuild_faces`, and refresh infinite regions when present.
///
/// # Errors
///
/// Those of the underlying B-rep editing notifications, curve/surface replacements, trim
/// curve rebuild, and region classification.
pub fn apply_deformed_geometry(
    k: &mut Kernel,
    b: &mut Brep,
    mapped_vertices: &std::collections::BTreeMap<crate::topology::VertexId, crate::math::Point3>,
    mapped_curves: std::collections::BTreeMap<
        crate::topology::EdgeId,
        crate::curve::curve::p2::Curve,
    >,
    mapped_surfaces: std::collections::BTreeMap<crate::topology::FaceId, Surface>,
    rebuild_faces: &std::collections::BTreeSet<crate::topology::FaceId>,
) -> Result<()> {
    plain_edit(k, b, |k, b, env| {
        let mut notifications = Some(env);
        ignore_status(notify_pre_edit(k, b, notifications.as_deref_mut()))?;

        for (&v, &pt) in mapped_vertices {
            ignore_status(notify_vertex_pre_edit(
                k,
                b,
                v,
                notifications.as_deref_mut(),
            ))?;
            set_vertex_point(k, b, v, pt, notifications.as_deref_mut())?;
        }

        for (e, new_curve) in mapped_curves {
            ignore_status(notify_edge_pre_edit(k, b, e, notifications.as_deref_mut()))?;
            set_joined_edge_curve(
                k,
                b,
                e,
                Some(new_curve),
                false,
                notifications.as_deref_mut(),
            )?;
            set_edge_curve_owner(b, e, notifications.as_deref_mut())?;
        }

        for (f, new_surface) in mapped_surfaces {
            ignore_status(notify_face_pre_edit(k, b, f, notifications.as_deref_mut()))?;
            let mut modified = Vec::new();
            replace_surface(
                k,
                b,
                f,
                new_surface,
                false,
                Some(&mut modified),
                true,
                notifications.as_deref_mut(),
            )?;
            for mf in modified {
                with_notifications(b, notifications.as_deref_mut(), None, |b, env, _| {
                    crate::topology::face::p1::remove_uv_trim_curves_with_notifications(b, mf, env)
                })?;
            }
        }

        for &f in rebuild_faces {
            with_notifications(b, notifications.as_deref_mut(), None, |b, env, _| {
                crate::topology::face::p3::create_uv_trim_curves_notified(
                    k,
                    b,
                    f,
                    false,
                    None,
                    Some(env),
                )
                .map(|_| ())
            })?;
        }

        if brep_regions(b)?.len() > 1 {
            make_missing_nurbs(k, b)?;
            let previous = b.editing_enabled();
            b.set_editing_enabled(false);
            let query = BrepQuery::of_brep(b);
            let result = find_and_set_infinite_region(
                k,
                b,
                &query,
                None,
                SetRegionVoidType::InfiniteRegionSwap,
                None,
            );
            b.set_editing_enabled(previous);
            result?;
        }

        Ok(())
    })
}

/// Makes the NURB of every analytic face surface that has none. Upstream's first
/// `SmBSplineSurface::CalculateBoundingBox` makes it through the virtual
/// `GetOrCreateGwNurbPointer` (`FindAndSetInfiniteRegion` calls it); the port's bounding
/// box is a `const` method that returns `SM_ERR` instead (finding
/// `query.brep--boolean-results-need-their-analytic-nurbs`), so the NURBs are made here,
/// where upstream makes them, just before that call.
fn make_missing_nurbs(k: &Kernel, b: &mut Brep) -> Result<()> {
    for f in brep_faces(b)? {
        let Some(surface) = b.face_mut(f)?.surface.as_mut() else {
            continue;
        };
        match surface.kind_mut() {
            SurfaceKind::Plane(s) if s.base().gw_nurb().is_none() => s.make_nurb()?,
            SurfaceKind::Cone(s) if s.rev().base().gw_nurb().is_none() => s.make_nurb(k)?,
            SurfaceKind::Sphere(s) if s.base().base().gw_nurb().is_none() => s.make_nurb(k)?,
            SurfaceKind::Torus(s) if s.base().base().gw_nurb().is_none() => s.make_nurb(k)?,
            SurfaceKind::SurfOfRevolution(s) if s.base().gw_nurb().is_none() => s.make_nurb(k)?,
            SurfaceKind::SurfOfExtrusion(s) if s.base().gw_nurb().is_none() => s.make_nurb(k)?,
            _ => {}
        }
    }
    Ok(())
}

/// Keeps the status of a step whose `SmStatus` upstream folds in with `std::max`:
/// `worst` holds the error with the largest status code so far (the first one on a
/// tie). Unported dependencies and preparation requests still propagate.
fn fold_status(worst: &mut Option<SolidError>, r: Result<()>) -> Result<()> {
    let Err(e) = r else { return Ok(()) };
    if e.is_unported_or_cancelled() || matches!(e, SolidError::PreparationRequired { .. }) {
        return Err(e);
    }
    let code = |e: &SolidError| e.sm_status().unwrap_or(crate::error::SM_ERR);
    if worst.as_ref().is_none_or(|w| code(&e) > code(w)) {
        *worst = Some(e);
    }
    Ok(())
}

/// Not upstream (WR-658, #16956): the low-work branch of [`transform_matrix`] when
/// `AngleBetween` of row 0 × row 1 and row 2 fails, that is when either is within the
/// zero length (`SM_IS_ZERO_SQUARED`): the matrix is singular, or scales some
/// direction by about `1e-6` or less. Upstream reads the failed angle as `0` and
/// transforms by the unit rows scaled by their lengths. That is the matrix itself when
/// the unit rows 0 and 1 are perpendicular within `SM_EFF_ZERO` (the branch's own test
/// is absolute, so short rows pass it at any angle) and row 2 is zero to working
/// precision or lies along their cross product within `SM_EFF_ZERO_RAD`. Only then is
/// the transform made, first on a [standing copy](Brep::clone_standing_for_self) in a
/// trial kernel with the same tolerances and fixes and no callbacks (so nobody is
/// notified of it), and it is applied to `b` only when the copy passes the Level 2
/// check (its geometry owners named by the body's naming scheme, as
/// [`standing`](crate::topology::brep::validation::standing) names them): a planar
/// sheet under a rank-2 map can stay a valid sheet, while a solid
/// collapses or shrinks below its tolerances. Otherwise, and for rows of zero or
/// non-finite length, a non-finite translation, sheared unit rows or a row 2 off their
/// cross product (matrices upstream's branch would not reproduce), `angle_error` is
/// returned and `b` is untouched. The fork passes `angle_error` on in every case.
///
/// # Errors
///
/// `angle_error` as above; those of [`Brep::clone_standing_for_self`], of the copy's
/// [`transform`](crate::topology::brep::p5::transform) and of the final transform;
/// an unported or cancelled error of the check.
#[allow(clippy::too_many_arguments)]
fn degenerate_low_work_transform(
    k: &mut Kernel,
    b: &mut Brep,
    disp: Vec3,
    [row0, row1, row2]: [Vec3; 3],
    scale_tolerances: bool,
    notifications: Option<&mut EditNotifyEnv<'_>>,
    angle_error: SolidError,
) -> Result<()> {
    let row0_len = row0.length();
    let row1_len = row1.length();
    let row2_len = row2.length();
    let positive = |l: f64| l.is_finite() && l > 0.0;
    let finite = disp.x.is_finite() && disp.y.is_finite() && disp.z.is_finite();
    if !(positive(row0_len) && positive(row1_len) && row2_len.is_finite() && finite) {
        return Err(angle_error);
    }
    let x = row0 / row0_len;
    let y = row1 / row1_len;
    let along = x.dot(y).abs() <= EFF_ZERO
        && (crate::geom::tol::is_zero_squared(row2.length_squared())
            || x.cross(y)
                .angle_between(row2 / row2_len)
                .is_ok_and(|angle| angle <= EFF_ZERO_RAD));
    if !along {
        return Err(angle_error);
    }
    let input_scale = Vec3::new(row0_len, row1_len, row2_len);
    let input_transform = Axis2Placement::new(disp, x, y);
    let valid = matrix_trial_valid(k, b, |trial, copy| {
        transform_with_notifications(
            trial,
            copy,
            &input_transform,
            Some(input_scale),
            scale_tolerances,
            None,
        )
    })?;
    if !valid {
        return Err(angle_error);
    }
    transform_with_notifications(
        k,
        b,
        &input_transform,
        Some(input_scale),
        scale_tolerances,
        notifications,
    )
}

/// Trial a potentially collapsing transform without notifying the caller or
/// modifying the source body. Use the same Level 2 check for both matrix paths.
fn matrix_trial_valid(
    k: &Kernel,
    b: &Brep,
    edit: impl FnOnce(&mut Kernel, &mut Brep) -> Result<()>,
) -> Result<bool> {
    let mut trial = Kernel {
        tolerances: k.tolerances,
        fixes: k.fixes,
        memoize_curve_caches: k.memoize_curve_caches,
        cancel: k.cancel.clone(),
        ..Kernel::default()
    };
    let mut copy = b.clone_standing_for_self()?;
    edit(&mut trial, &mut copy)?;
    // the geometry owners are the identities the body's naming scheme names its
    // entities by (as `check_brep` and `standing` read them): a read body's recorded
    // keys, not the arena references, or every edge fails its owner test
    let naming = copy.naming();
    let recorded = copy.geometry_owner_keys().clone();
    let keys =
        |e: EntityRef| crate::topology::owner_identity_of(naming, recorded.get(&e).copied(), e);
    match check_brep_with_keys(&mut trial, &mut copy, CheckLevel::Level2, &keys) {
        Ok(check) => Ok(check.is_valid()),
        Err(e) if e.is_unported_or_cancelled() => Err(e),
        Err(_) => Ok(false),
    }
}

/// `SmBrep::Transform(const double[4][4], bScaleTol)`: applies the affine map
/// `p' = p·A + t` to a B-rep, where `A` is the upper-left 3x3 block of `matrix`
/// (rows `matrix[0..3]`, columns `0..3`) and `t` its fourth row (row-vector
/// convention). The fourth column is ignored.
///
/// Without shear or reflection (rows 0 and 1 perpendicular within `SM_EFF_ZERO` and
/// row 0 × row 1 along row 2 within `SM_EFF_ZERO_RAD`) this is one
/// [`transform`](crate::topology::brep::p5::transform) by the unit rows scaled by
/// their lengths. Otherwise `A = V D Uᵀ` by [`Matrix::sv_decompose`] and the B-rep is
/// transformed by `V` (scaled by its row lengths), mirrored when `V` is left-handed,
/// then transformed by `Uᵀ` scaled by `D`, mirrored and translated when `Uᵀ` is
/// left-handed. A non-uniform scale turns every geometry into NURBS. `scale_tolerances`
/// is passed to every scaling transform.
///
/// # Errors
///
/// A poorly conditioned matrix in the SVD path is first tried on a standing
/// copy. An invalid image is refused without changing the source body.
/// Otherwise, as upstream, every step runs even when an earlier one fails, and the error with
/// the largest upstream status is returned; those of
/// [`transform`](crate::topology::brep::p5::transform), [`mirror`] and
/// [`Matrix::sv_decompose`] (whose status upstream ignores).
pub fn transform_matrix(
    k: &mut Kernel,
    b: &mut Brep,
    matrix: &[[f64; 4]; 4],
    scale_tolerances: bool,
) -> Result<()> {
    transform_matrix_with_notifications(k, b, matrix, scale_tolerances, None)
}

/// [`transform_matrix`] notifying every step through the caller's environment
/// `notifications` (each step is its own plain edit under the kernel's identities when
/// `None`, as upstream's separate `Transform` and `Mirror` calls).
///
/// # Errors
///
/// Those of [`transform_matrix`].
pub fn transform_matrix_with_notifications(
    k: &mut Kernel,
    b: &mut Brep,
    matrix: &[[f64; 4]; 4],
    scale_tolerances: bool,
    notifications: Option<&mut EditNotifyEnv<'_>>,
) -> Result<()> {
    let [m0, m1, m2, m3] = matrix;
    // Setup 3x3 for SVD decomposition
    let row0 = Vec3::new(m0[0], m0[1], m0[2]);
    let row1 = Vec3::new(m1[0], m1[1], m1[2]);
    let row2 = Vec3::new(m2[0], m2[1], m2[2]);

    // Set up displacement
    let disp = Vec3::new(m3[0], m3[1], m3[2]);

    // Low work case: No sheer or reflection?
    if row0.dot(row1).abs() < EFF_ZERO {
        // a failed AngleBetween reports 0 upstream; the fork (60a8a51) passes the status
        // on. Here the degenerate matrix is applied only where the result is valid.
        let angle_check = match row0.cross(row1).angle_between(row2) {
            Ok(angle) => angle,
            Err(e) => {
                return degenerate_low_work_transform(
                    k,
                    b,
                    disp,
                    [row0, row1, row2],
                    scale_tolerances,
                    notifications,
                    e,
                );
            }
        };

        if angle_check <= EFF_ZERO_RAD {
            let row0_len = row0.length();
            let row1_len = row1.length();
            let row2_len = row2.length();

            let input_scale = Vec3::new(row0_len, row1_len, row2_len);
            let input_transform = Axis2Placement::new(disp, row0 / row0_len, row1 / row1_len);

            // Use SmBrep::Transform with no shear/reflection
            return transform_with_notifications(
                k,
                b,
                &input_transform,
                Some(input_scale),
                scale_tolerances,
                notifications,
            );
        }
    }

    // Use the same relative regularity threshold as the public body-transform
    // operation. An unproved map can still have a valid image (e.g. a sheet),
    // so trial the full decomposition rather than reject it on conditioning alone.
    // The fourth column is deliberately ignored by this API.
    let map = crate::math::Transform {
        m: [
            [row0.x, row0.y, row0.z, 0.0],
            [row1.x, row1.y, row1.z, 0.0],
            [row2.x, row2.y, row2.z, 0.0],
            [disp.x, disp.y, disp.z, 1.0],
        ],
    };
    let rows = [row0, row1, row2];
    if !map.is_regular(1e-9).is_yes()
        && !matrix_trial_valid(k, b, |trial, copy| {
            transform_matrix_svd(trial, copy, rows, disp, scale_tolerances, None)
        })?
    {
        return Err(SolidError::topology(
            "topology::brep::mirror::transform_matrix",
            TopologyFailure::NearSingularTrialInvalid,
        ));
    }
    transform_matrix_svd(k, b, rows, disp, scale_tolerances, notifications)
}

fn transform_matrix_svd(
    k: &mut Kernel,
    b: &mut Brep,
    [row0, row1, row2]: [Vec3; 3],
    disp: Vec3,
    scale_tolerances: bool,
    mut notifications: Option<&mut EditNotifyEnv<'_>>,
) -> Result<()> {
    const OP: &str = "topology::brep::mirror::transform_matrix";
    let mut sv = Matrix::from_row_major(
        3,
        3,
        vec![
            row0.x, row0.y, row0.z, row1.x, row1.y, row1.z, row2.x, row2.y, row2.z,
        ],
    )?;

    // Decompose matrix (upstream ignores the status; `sU` and `sDDiag` then hold
    // whatever the failed call left)
    let (d_diag, mut ut) = match sv.sv_decompose() {
        Ok(r) => r,
        Err(e) if e.is_unported_or_cancelled() => return Err(e),
        Err(e) => {
            return Err(
                Failure::new(OP, TopologyFailure::MatrixNotDecomposed { class: e.kind() })
                    .caused_by(e)
                    .into_error(),
            )
        }
    };
    ut.transpose()?;
    let row = |m: &Matrix, r: usize| -> Result<Vec3> {
        let v = m
            .row(r)
            .ok_or_else(|| SolidError::port_invariant(OP, "3x3 matrix row"))?;
        match v {
            [x, y, z] => Ok(Vec3::new(*x, *y, *z)),
            _ => Err(SolidError::port_invariant(OP, "3x3 matrix row")),
        }
    };
    let d = |i: usize| -> Result<f64> {
        d_diag
            .get(i)
            .copied()
            .ok_or_else(|| SolidError::port_invariant(OP, "3 singular values"))
    };

    // Build Axis2Placement and scaling vectors for transforms
    let vx = row(&sv, 0)?;
    let vy = row(&sv, 1)?;
    let vz = row(&sv, 2)?;

    let vx_len = vx.length();
    let vy_len = vy.length();
    let vz_len = vz.length();

    let mut transform_v = Axis2Placement::IDENTITY;
    let scale_v = Vec3::new(vx_len, vy_len, vz_len);
    let origin = Vec3::new(0.0, 0.0, 0.0);
    // upstream ignores SetCanonical's status
    transform_v.set_canonical(origin, vx / vx_len, vy / vy_len)?;

    let utx = row(&ut, 0)?;
    let uty = row(&ut, 1)?;
    let utz = row(&ut, 2)?;

    let utx_len = utx.length();
    let uty_len = uty.length();
    let utz_len = utz.length();

    let mut transform_ut = Axis2Placement::IDENTITY;
    let scale_ut = Vec3::new(utx_len * d(0)?, uty_len * d(1)?, utz_len * d(2)?);

    // Transforms below are rigid, need to check if we require a mirror to fix the
    // handedness of the orthonormal decomposition.
    // (fork 60a8a51 passes both statuses on: `SER`)
    let angle_v = vx.cross(vy).angle_between(vz)?;
    let mirror_v = angle_v > HALF_PI;

    let angle_ut = utx.cross(uty).angle_between(utz)?;
    let mirror_ut = angle_ut > HALF_PI;

    let mut worst = None;

    // Transform the brep, applying the mirrors as necessary. Note that the translation
    // comes at the very end.
    // (#34228: a step a mirror follows does not prove its trims, which the mirror makes again:
    // [`transform_ahead_of_mirror`])
    let first = if mirror_v || mirror_ut {
        transform_ahead_of_mirror(
            k,
            b,
            &transform_v,
            Some(scale_v),
            scale_tolerances,
            notifications.as_deref_mut(),
        )
    } else {
        transform_with_notifications(
            k,
            b,
            &transform_v,
            Some(scale_v),
            scale_tolerances,
            notifications.as_deref_mut(),
        )
    };
    fold_status(&mut worst, first)?;
    if mirror_v {
        fold_status(
            &mut worst,
            mirror_with_notifications(k, b, &transform_v, notifications.as_deref_mut()),
        )?;
    }

    if mirror_ut {
        transform_ut.set_canonical(origin, utx / utx_len, uty / uty_len)?;
        fold_status(
            &mut worst,
            transform_ahead_of_mirror(
                k,
                b,
                &transform_ut,
                Some(scale_ut),
                scale_tolerances,
                notifications.as_deref_mut(),
            ),
        )?;
        fold_status(
            &mut worst,
            mirror_with_notifications(k, b, &transform_ut, notifications.as_deref_mut()),
        )?;

        let v_x = Vec3::new(1.0, 0.0, 0.0);
        let v_y = Vec3::new(0.0, 1.0, 0.0);

        transform_ut.set_canonical(disp, v_x, v_y)?;
        // the defaults: no scale, bScaleTol = TRUE
        fold_status(
            &mut worst,
            transform_with_notifications(k, b, &transform_ut, None, true, notifications),
        )?;
    } else {
        // transform without mirror
        transform_ut.set_canonical(disp, utx / utx_len, uty / uty_len)?;
        fold_status(
            &mut worst,
            transform_with_notifications(
                k,
                b,
                &transform_ut,
                Some(scale_ut),
                scale_tolerances,
                notifications,
            ),
        )?;
    }

    // all done
    worst.map_or(Ok(()), Err)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::det;
    use crate::primitive::api_primitives::create_box;
    use crate::topology::brep::p1;

    #[test]
    fn mirrors_a_box_in_a_plane_through_its_side() {
        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Vec3::new(1.0, 2.0, 3.0), 2.0, 3.0, 4.0).unwrap();
        let vertices = p1::vertices(&b, None).unwrap();
        let before: Vec<Vec3> = vertices
            .iter()
            .map(|&v| b.vertex(v).unwrap().point)
            .collect();
        // the plane x = 2 (normal +X)
        let plane = Axis2Placement::new(Vec3::new(2.0, 0.0, 0.0), Vec3::Y, Vec3::Z);
        mirror(&mut k, &mut b, &plane).unwrap();
        for (&v, p) in vertices.iter().zip(&before) {
            let q = b.vertex(v).unwrap().point;
            assert!((q.x - (4.0 - p.x)).abs() < 1e-12 && q.y == p.y && q.z == p.z);
        }
        // every edge curve follows its vertices
        for e in p1::edges(&b, None).unwrap() {
            let edge = b.edge(e).unwrap();
            let curve = edge.curve.as_ref().unwrap();
            let start = curve.evaluate_point(&k, edge.interval.min()).unwrap();
            let end = curve.evaluate_point(&k, edge.interval.max()).unwrap();
            let on_vertex = |p: Vec3| {
                p1::vertices(&b, None)
                    .unwrap()
                    .iter()
                    .any(|&v| (b.vertex(v).unwrap().point - p).length() < 1e-9)
            };
            assert!(on_vertex(start) && on_vertex(end));
        }
        // a second mirror restores the box
        mirror(&mut k, &mut b, &plane).unwrap();
        for (&v, p) in vertices.iter().zip(&before) {
            assert!((b.vertex(v).unwrap().point - *p).length() < 1e-12);
        }
    }

    /// A reflection proves its trims once, on the move after its last mirror
    /// (tangency-labs/solidcraft#34228). `SmBrep::Transform` takes the reflection in y = 5
    /// (diag(1, −1, 1), translated by 10 along y) apart into a rigid turn, a mirror and a
    /// rigid move. Each rigid move proves every trim it moves covered again
    /// (`cover_moved_trims`), but the mirror removes and makes again every face's UV trims,
    /// so the turn's proof was of trims about to be dropped: every trim was proved twice, and
    /// on an imported part of many curved faces that took most of the seconds the mirror took.
    /// Now only the last move proves them: at most once per trim the box has, and at least
    /// one (the move after the mirror still proves the trims the mirror made).
    #[test]
    fn a_reflection_proves_each_trim_once_after_its_mirror() {
        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Vec3::new(1.0, 2.0, 3.0), 2.0, 3.0, 4.0).unwrap();
        // a mirror in x = 2 (the box's own middle) gives every edge use a UV trim
        let middle = Axis2Placement::new(Vec3::new(2.0, 0.0, 0.0), Vec3::Y, Vec3::Z);
        mirror(&mut k, &mut b, &middle).unwrap();
        let trims = |b: &Brep| -> u64 {
            let mut n = 0;
            for e in p1::edges(b, None).unwrap() {
                for &eu in &b.edge(e).unwrap().edgeuses {
                    n += u64::from(b.edgeuse(eu).unwrap().uv_trim_curve.is_some());
                }
            }
            n
        };
        assert_eq!(trims(&b), 24, "a box's 12 edges, two uses each");
        let vertices = p1::vertices(&b, None).unwrap();
        let before: Vec<Vec3> = vertices
            .iter()
            .map(|&v| b.vertex(v).unwrap().point)
            .collect();
        let matrix = [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, -1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 10.0, 0.0, 1.0],
        ];
        let proved = k.work_counters.moved_trims_proved();
        transform_matrix(&mut k, &mut b, &matrix, true).unwrap();
        let proved = k.work_counters.moved_trims_proved() - proved;
        assert!(proved > 0 && proved <= trims(&b), "{proved} trim proofs");
        // and the box is its mirror image, valid
        for (&v, p) in vertices.iter().zip(&before) {
            let q = b.vertex(v).unwrap().point;
            assert!(
                (q - Vec3::new(p.x, 10.0 - p.y, p.z)).length() < 1e-12,
                "{q:?} {p:?}"
            );
        }
        assert!(level2_valid(&mut k, &mut b));
    }

    /// A reflection keeps each face's UV domain, as a rotation does. A box (x 6 to 8, y ±0.25,
    /// z 2 to 4.5) less a whole torus (radii 7 and 1 about z, its centre circle at z = 4)
    /// leaves the torus a face over a sliver of its surface; mirrored in y = 0
    /// (`SmBrep::Transform` of diag(1, −1, 1)), its surface is a torus on the torus's NURB
    /// with its control points reflected, in the same parameters, so the face's rectangle is
    /// the same one. `SetSurface` gave it the new surface's whole natural domain.
    #[test]
    fn a_reflection_keeps_each_faces_uv_domain() {
        use crate::boolean::api_brep::boolean_difference;
        use crate::mass::integrator::properties::brep_volume_default;
        use crate::primitive::api_primitives::create_torus;
        use crate::topology::face::p1::calculate_uv_domain_from_uv_trim_curves;

        let mut k = Kernel {
            fixes: crate::kernel::UpstreamFixes::all(),
            ..Kernel::default()
        };
        let block = create_box(&mut k, Vec3::new(6.0, -0.25, 2.0), 2.0, 0.5, 2.5).unwrap();
        let torus = create_torus(&mut k, Vec3::new(0.0, 0.0, 4.0), 7.0, 1.0).unwrap();
        let mut b = boolean_difference(&mut k, block, torus).unwrap();
        let faces = p1::faces(&b, None).unwrap();
        let before: Vec<_> = faces
            .iter()
            .map(|&f| b.face(f).unwrap().uv_domain)
            .collect();
        // the groove's face covers a sliver of its surface
        let narrow = faces.iter().zip(&before).any(|(&f, d)| {
            let s = b.face(f).unwrap().surface.as_ref().unwrap();
            let n = s.natural_uv_domain_with_nurb(&k).unwrap();
            d.size().x < 0.1 * n.size().x
        });
        assert!(narrow, "no face narrower than its surface: {before:?}");
        let volume = brep_volume_default(&k, &mut b, 1e-8).unwrap();

        let matrix = [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, -1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ];
        transform_matrix(&mut k, &mut b, &matrix, true).unwrap();
        assert!(level2_valid(&mut k, &mut b));
        let mirrored = brep_volume_default(&k, &mut b, 1e-8).unwrap();
        assert!(
            (mirrored - volume).abs() <= 1e-9 * volume,
            "{mirrored} {volume}"
        );
        for (&f, d) in faces.iter().zip(&before) {
            assert_eq!(b.face(f).unwrap().uv_domain, *d, "face {f:?}");
            // and the rectangle holds the face's UV trims, made again on the new surface
            let trims = calculate_uv_domain_from_uv_trim_curves(&k, &mut b, f, true, false, false)
                .unwrap()
                .domain;
            let tol = 1e-9 * d.size().length();
            assert!(
                d.contains_point(trims.min(), tol) && d.contains_point(trims.max(), tol),
                "face {f:?}: trims {trims:?} outside {d:?}"
            );
        }
    }

    /// A whole torus (radii 40 and 12 about z, centred at (10, 0, 4)) mirrored in x = 0
    /// (`SmBrep::Transform` of diag(−1, 1, 1)) is the mirror image torus: its face is held as a
    /// torus, as a mirrored cylinder or sphere keeps its kind, of radii 40 and 12 centred at
    /// (−10, 0, 4), on the same UV domain. The body stays valid, and its volume is the torus's,
    /// 2π² · 40 · 12².
    #[test]
    fn a_reflected_torus_stays_a_torus() {
        use crate::mass::integrator::properties::brep_volume_default;
        use crate::primitive::api_primitives::create_torus;

        let mut k = Kernel::default();
        let mut b = create_torus(&mut k, Vec3::new(10.0, 0.0, 4.0), 40.0, 12.0).unwrap();
        let faces = p1::faces(&b, None).unwrap();
        let before: Vec<_> = faces
            .iter()
            .map(|&f| b.face(f).unwrap().uv_domain)
            .collect();
        let matrix = [
            [-1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ];
        transform_matrix(&mut k, &mut b, &matrix, true).unwrap();
        for (&f, d) in faces.iter().zip(&before) {
            let face = b.face(f).unwrap();
            let surface = face.surface.as_ref().unwrap();
            let SurfaceKind::Torus(torus) = surface.kind() else {
                panic!("face {f:?} is held as {}", surface.type_string());
            };
            assert!(
                (torus.major_radius() - 40.0).abs() < 1e-9
                    && (torus.minor_radius() - 12.0).abs() < 1e-9,
                "radii {} and {}",
                torus.major_radius(),
                torus.minor_radius()
            );
            let centre = torus.base().position().origin();
            assert!(
                (centre - Vec3::new(-10.0, 0.0, 4.0)).length() < 1e-9,
                "centre {centre:?}"
            );
            assert_eq!(face.uv_domain, *d, "face {f:?}");
        }
        assert!(level2_valid(&mut k, &mut b));
        let volume = brep_volume_default(&k, &mut b, 1e-8).unwrap();
        let want = 2.0 * crate::math::PI * crate::math::PI * 40.0 * 12.0 * 12.0;
        assert!((volume - want).abs() <= 1e-9 * want, "{volume} {want}");
    }

    /// A sheet of one face: the torus of radii `major` and `minor` about the +x axis through
    /// (10, 2, 4), over the major and tube angles of `domain` (degrees).
    fn torus_patch(
        k: &mut Kernel,
        major: f64,
        minor: f64,
        domain: crate::geom::extent2d::Extent2d,
        inside_out: bool,
    ) -> Brep {
        use crate::geom::attribute::AttributeStore;
        use crate::surface::torus::{Torus, TorusOptions};
        use crate::topology::brep::p8::{create_face_from_surface, FaceBuildEnv};
        use crate::topology::edge::NotifyEnv;
        use crate::topology::loopuse;
        use crate::topology::topology::NotifyRecords;
        use crate::topology::topology_traverser::Marks;

        let frame = Axis2Placement::new(Vec3::new(10.0, 2.0, 4.0), Vec3::Y, Vec3::Z);
        let options = TorusOptions {
            swap_uv: false,
            inside_out,
            circle_nurb: None,
        };
        let torus =
            Torus::create_canonical(k, &frame, major, minor, options, Some(&domain)).unwrap();
        assert_eq!(torus.inside_out(), inside_out);
        let surface = Surface::from(torus);
        let uv = surface.natural_uv_domain_with_nurb(k).unwrap();
        let tol = crate::geom::tol::USE_DEFAULT;
        let mut b = crate::topology::brep::p3::new_brep(k, tol, tol).unwrap();
        let mut records = NotifyRecords::new();
        let mut attributes = AttributeStore::default();
        let mut env = NotifyEnv {
            records: &mut records,
            attributes: &mut attributes,
            context: None,
            key_of: &loopuse::notify_ref,
        };
        let mut marks = Marks::default();
        let key = |f| loopuse::notify_ref(EntityRef::Face(f));
        let mut fenv = FaceBuildEnv {
            env: &mut env,
            marks: &mut marks,
            this_face: &key,
        };
        create_face_from_surface(k, &mut b, Some(surface), &uv, &mut fenv).unwrap();
        b
    }

    /// Mirrors [`torus_patch`] in x = 0: the face keeps its UV domain and at each of its
    /// parameters is at the mirror image of the source's point, and the body is valid.
    fn mirrored_in_x_is_the_mirror_image(k: &mut Kernel, b: &mut Brep) {
        let face = p1::faces(b, None).unwrap()[0];
        let domain = b.face(face).unwrap().uv_domain;
        let samples: Vec<_> = [0.0, 0.3, 0.5, 0.8, 1.0]
            .iter()
            .flat_map(|&u| [0.0, 0.2, 0.55, 1.0].map(|v| domain.evaluate(u, v)))
            .collect();
        let at = |k: &Kernel, b: &Brep| -> Vec<Vec3> {
            let surface = b.face(face).unwrap().surface.as_ref().unwrap();
            samples
                .iter()
                .map(|&uv| surface.evaluate_point(k, uv).unwrap())
                .collect()
        };
        let before = at(k, b);
        let matrix = [
            [-1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ];
        transform_matrix(k, b, &matrix, true).unwrap();
        assert_eq!(b.face(face).unwrap().uv_domain, domain);
        for (got, p) in at(k, b).iter().zip(&before) {
            let want = Vec3::new(-p.x, p.y, p.z);
            assert!((*got - want).length() < 1e-9, "{got:?}, expected {want:?}");
        }
        assert!(level2_valid(k, b));
    }

    /// A patch of a ring torus whose tube runs against its frame (inside out), neither angle
    /// a full turn and the sweep not starting on the frame's x axis: the mirrored face is held
    /// as the torus of the same radii at the mirrored centre.
    #[test]
    fn a_reflected_inside_out_torus_patch_stays_a_torus() {
        use crate::geom::extent2d::Extent2d;
        let mut k = Kernel::default();
        let domain = Extent2d::from_bounds(20.0, 30.0, 110.0, 140.0);
        let mut b = torus_patch(&mut k, 40.0, 12.0, domain, true);
        assert!(level2_valid(&mut k, &mut b));
        mirrored_in_x_is_the_mirror_image(&mut k, &mut b);
        let face = p1::faces(&b, None).unwrap()[0];
        let surface = b.face(face).unwrap().surface.as_ref().unwrap();
        let SurfaceKind::Torus(torus) = surface.kind() else {
            panic!("the face is held as {}", surface.type_string());
        };
        assert!(
            (torus.major_radius() - 40.0).abs() < 1e-12
                && (torus.minor_radius() - 12.0).abs() < 1e-12
        );
        let position = torus.base().position();
        assert!((position.origin() - Vec3::new(-10.0, 2.0, 4.0)).length() < 1e-12);
        // the axis is against the image of the source's (+x, whose image is -x)
        assert!((position.z_axis() - Vec3::X).length() < 1e-12);
    }

    /// A spindle torus (major radius 1, minor radius 2) over the part of its tube that lies
    /// past the axis from its centre (150 to 210 degrees): the mirrored body is valid and its
    /// face is the mirror image. (The source patch as made here does not itself pass the
    /// Level 2 check, its polar converter's end angles; no claim is made of the mirrored
    /// face's surface kind.)
    #[test]
    fn a_reflected_spindle_torus_patch_is_a_valid_mirror_image() {
        use crate::geom::extent2d::Extent2d;
        let mut k = Kernel::default();
        let domain = Extent2d::from_bounds(0.0, 150.0, 90.0, 210.0);
        let mut b = torus_patch(&mut k, 1.0, 2.0, domain, false);
        mirrored_in_x_is_the_mirror_image(&mut k, &mut b);
    }

    /// A cylinder of radius 10 and height 100 at x = 50, mirrored in the plane x = 0: its two
    /// end circles stay circles of radius 10 (not the rational B-splines of their NURBs,
    /// WR-21139), and each edge parameter gives the mirror of the point it gave before, so
    /// the edge intervals stay valid. A second mirror gives the source points back.
    #[test]
    fn mirrors_a_cylinder_s_circles_as_circles() {
        use crate::curve::curve::p2::CurveKind;
        use crate::primitive::api_primitives::create_cylinder;
        let mut k = Kernel::default();
        let mut b = create_cylinder(&mut k, Vec3::new(50.0, 0.0, 0.0), 10.0, 100.0).unwrap();
        let samples = |k: &Kernel, b: &Brep| -> Vec<Vec<Vec3>> {
            p1::edges(b, None)
                .unwrap()
                .iter()
                .map(|&e| {
                    let edge = b.edge(e).unwrap();
                    let (lo, hi) = (edge.interval.min(), edge.interval.max());
                    let curve = edge.curve.as_ref().unwrap();
                    [0.0, 0.2, 0.5, 0.7, 1.0]
                        .iter()
                        .map(|f| curve.evaluate_point(k, lo + f * (hi - lo)).unwrap())
                        .collect()
                })
                .collect()
        };
        let circles = |b: &Brep| -> usize {
            p1::edges(b, None)
                .unwrap()
                .iter()
                .filter(
                    |&&e| match b.edge(e).unwrap().curve.as_ref().unwrap().kind() {
                        CurveKind::Line(_) => false,
                        CurveKind::Ellipse(c) => {
                            assert!(c.is_circle_class() && (c.radius() - 10.0).abs() < 1e-12);
                            true
                        }
                        other => panic!("a curved edge is not a circle: {other:?}"),
                    },
                )
                .count()
        };
        assert_eq!(circles(&b), 2);
        let before = samples(&k, &b);
        // the plane x = 0 (normal +X)
        let plane = Axis2Placement::new(Vec3::ZERO, Vec3::Y, Vec3::Z);
        mirror(&mut k, &mut b, &plane).unwrap();
        assert_eq!(circles(&b), 2);
        for (got, want) in samples(&k, &b).iter().zip(&before) {
            for (q, p) in got.iter().zip(want) {
                let expected = Vec3::new(-p.x, p.y, p.z);
                assert!(
                    (*q - expected).length() < 1e-9,
                    "{q:?}, expected {expected:?}"
                );
            }
        }
        mirror(&mut k, &mut b, &plane).unwrap();
        assert_eq!(circles(&b), 2);
        for (got, want) in samples(&k, &b).iter().zip(&before) {
            for (q, p) in got.iter().zip(want) {
                assert!((*q - *p).length() < 1e-9, "{q:?}, expected {p:?}");
            }
        }
    }

    fn points(b: &Brep) -> Vec<Vec3> {
        p1::vertices(b, None)
            .unwrap()
            .iter()
            .map(|&v| b.vertex(v).unwrap().point)
            .collect()
    }

    fn counts(b: &Brep) -> [usize; 3] {
        [
            p1::faces(b, None).unwrap().len(),
            p1::edges(b, None).unwrap().len(),
            p1::vertices(b, None).unwrap().len(),
        ]
    }

    fn level2_valid(k: &mut Kernel, b: &mut Brep) -> bool {
        crate::topology::brep::validation::standing(k, b)
            .unwrap()
            .check
            .is_valid()
    }

    /// The rotation rows of the goldens' singular matrices (`mat0046`): rows 0 and 1
    /// perpendicular unit vectors, row 2 zero, so `AngleBetween` fails.
    fn rank_two(t: [f64; 3]) -> [[f64; 4]; 4] {
        let (a, c) = (0.3_f64, 0.8_f64);
        let (ca, sa, cc, sc) = (det::cos(a), det::sin(a), det::cos(c), det::sin(c));
        [
            [ca, sa, 0.0, 0.0],
            [-sa * cc, ca * cc, sc, 0.0],
            [0.0, 0.0, 0.0, 0.0],
            [t[0], t[1], t[2], 1.0],
        ]
    }

    #[test]
    fn a_singular_matrix_refuses_a_solid_and_leaves_it_untouched() {
        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Vec3::new(1.0, 2.0, 3.0), 2.0, 3.0, 4.0).unwrap();
        let before = points(&b);
        let r = transform_matrix(&mut k, &mut b, &rank_two([1.0, -2.0, 0.5]), true);
        assert!(zero_length(&r), "{r:?}");
        assert_eq!(points(&b), before);
        assert_eq!(counts(&b), [6, 12, 8]);
        assert!(level2_valid(&mut k, &mut b));
    }

    #[test]
    fn a_near_singular_sheared_revolution_is_refused_without_mutation() {
        use crate::geom::attribute::AttributeStore;
        use crate::topology::brep::p10::TopologyEnv;
        use crate::topology::brep::p7::read_from_file;
        use crate::topology::database_io::FileType;
        use crate::topology::topology::NotifyRecords;

        let mut k = Kernel::default();
        let mut b = Brep::new_with_infinite_region().unwrap();
        let mut records = NotifyRecords::new();
        let mut attributes = AttributeStore::default();
        let mut env = TopologyEnv {
            all_attributes: &[],
            attributes: &mut attributes,
            key_of: &crate::topology::loopuse::notify_ref,
            records: &mut records,
            next_key: 1 << 40,
        };
        read_from_file(
            &mut k,
            &mut b,
            include_bytes!("../../../tests/data/reader-regressions/revolution.smb").to_vec(),
            FileType::Ascii,
            false,
            &mut env,
        )
        .unwrap();
        b.use_arena_naming().unwrap();
        b.set_editing_enabled(true);
        assert!(level2_valid(
            &mut k,
            &mut b.clone_standing_for_self().unwrap()
        ));
        let before = points(&b);
        let topology = counts(&b);
        // The reported mat0076 matrix enters the full SVD branch.
        let matrix = [
            [0.8058680190465212, -0.29026436029085756, 0.0, 0.0],
            [
                -0.10430573503780678,
                0.141964763216248,
                0.9843608686062126,
                0.0,
            ],
            [
                5.828353536945563e-11,
                -7.932649432106016e-11,
                1.7616378843798325e-11,
                0.0,
            ],
            [
                43.871017221482376,
                4.321056959395637,
                5.973499327348293,
                1.0,
            ],
        ];
        let result = transform_matrix(&mut k, &mut b, &matrix, true);
        let error = result.unwrap_err();
        assert_eq!(error.kind(), crate::error::ErrorKind::InvalidInput);
        assert_eq!(
            error.topology_failure(),
            Some(&TopologyFailure::NearSingularTrialInvalid)
        );
        assert_eq!(points(&b), before);
        assert_eq!(counts(&b), topology);
        assert!(level2_valid(&mut k, &mut b));
    }

    #[test]
    fn a_tiny_uniform_scale_refuses_a_solid_it_would_shrink_below_its_tolerances() {
        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Vec3::ZERO, 2.0, 3.0, 4.0).unwrap();
        let before = points(&b);
        let s = 5e-7;
        let m = [
            [s, 0.0, 0.0, 0.0],
            [0.0, s, 0.0, 0.0],
            [0.0, 0.0, s, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ];
        let r = transform_matrix(&mut k, &mut b, &m, true);
        assert!(zero_length(&r), "{r:?}");
        assert_eq!(points(&b), before);
        assert_eq!(counts(&b), [6, 12, 8]);
    }

    /// A matrix the decomposition cannot take (a NaN entry) fails as
    /// `MatrixNotDecomposed`, keeps the decomposition's error as its cause and takes its
    /// class from it, with status `SM_ERR`; the box is left as it was (review of #21132).
    #[test]
    fn a_matrix_the_decomposition_refuses_keeps_its_error_as_the_cause() {
        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Vec3::ZERO, 2.0, 3.0, 4.0).unwrap();
        let before = points(&b);
        let m = [
            [f64::NAN, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ];
        let e = transform_matrix(&mut k, &mut b, &m, true).unwrap_err();
        let cause = e.cause().expect("the decomposition's error is the cause");
        assert_eq!(cause.operation(), "geom::matrix::Matrix::sv_decompose");
        assert_eq!(cause.kind(), crate::error::ErrorKind::InvalidInput);
        assert_eq!(
            e.topology_failure(),
            Some(&TopologyFailure::MatrixNotDecomposed {
                class: crate::error::ErrorKind::InvalidInput
            })
        );
        assert_eq!(e.kind(), crate::error::ErrorKind::InvalidInput);
        assert_eq!(e.upstream_status(), Some(crate::error::SM_ERR));
        assert_eq!(points(&b), before);
        assert_eq!(counts(&b), [6, 12, 8]);
    }

    fn zero_length(r: &Result<()>) -> bool {
        matches!(r, Err(SolidError::InvalidInput { reason, .. }) if *reason == "zero-length vector")
    }

    #[test]
    fn a_degenerate_matrix_upstreams_branch_would_not_reproduce_is_refused() {
        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Vec3::ZERO, 2.0, 3.0, 4.0).unwrap();
        let before = points(&b);
        // short rows 0 and 1 at 45 degrees: their dot (8.1e-13) passes the branch's
        // absolute test, their cross product fails AngleBetween, and the unit rows'
        // frame would apply a different (valid) map
        let a = 0.9e-6;
        let sheared = [
            [a, 0.0, 0.0, 0.0],
            [a, a, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ];
        // row 2 off the cross product of perpendicular short rows 0 and 1
        let off_axis = [
            [1e-7, 0.0, 0.0, 0.0],
            [0.0, 1e-7, 0.0, 0.0],
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ];
        // a non-finite translation
        let mut nan_t = rank_two([0.0; 3]);
        nan_t[3][0] = f64::NAN;
        for m in [sheared, off_axis, nan_t] {
            let r = transform_matrix(&mut k, &mut b, &m, true);
            assert!(zero_length(&r), "{m:?}: {r:?}");
            assert_eq!(points(&b), before);
            assert_eq!(counts(&b), [6, 12, 8]);
        }
    }

    #[test]
    fn a_singular_matrix_maps_a_planar_sheet_to_its_exact_image() {
        let mut k = Kernel::default();
        let mut b = crate::primitive::api_primitives::create_plane(
            &mut k,
            Vec3::new(0.5, -1.0, 0.0),
            3.0,
            2.0,
        )
        .unwrap();
        let before = points(&b);
        let t = [1.0, -2.0, 0.5];
        let m = rank_two(t);
        transform_matrix(&mut k, &mut b, &m, true).unwrap();
        assert_eq!(counts(&b), [1, 4, 4]);
        let image = |p: Vec3| {
            Vec3::new(
                p.x * m[0][0] + p.y * m[1][0] + p.z * m[2][0] + t[0],
                p.x * m[0][1] + p.y * m[1][1] + p.z * m[2][1] + t[1],
                p.x * m[0][2] + p.y * m[1][2] + p.z * m[2][2] + t[2],
            )
        };
        for (q, p) in points(&b).into_iter().zip(before) {
            assert!((q - image(p)).length() < 1e-12, "{q:?} {:?}", image(p));
        }
        assert!(level2_valid(&mut k, &mut b));
    }

    #[test]
    fn a_degenerate_matrix_with_a_zero_row_is_refused_before_any_copy() {
        let mut k = Kernel::default();
        let mut b =
            crate::primitive::api_primitives::create_plane(&mut k, Vec3::ZERO, 3.0, 2.0).unwrap();
        let before = points(&b);
        let mut m = rank_two([0.0; 3]);
        m[1] = [0.0, 0.0, 0.0, 0.0];
        let r = transform_matrix(&mut k, &mut b, &m, true);
        assert!(zero_length(&r), "{r:?}");
        assert_eq!(points(&b), before);
        assert_eq!(counts(&b), [1, 4, 4]);
    }
}
