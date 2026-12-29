//! The offset of a one-face sheet by a distance that changes along it (solidcraft#40206): the
//! face on the surface of [`Law`]'s distances
//! ([`crate::offset::construction::sheets::certified_offset_along`]), over the same trims.
//!
//! Upstream: none (not in SMLib).
//!
//! The new surface has the face's own parametrisation, so the face's UV trims stay as they are and
//! the face constructor lifts them to the new edges, as the offset by one distance does
//! (`build_contained_offset_faces`). Neighbours are not looked at: a caller offsets each face on
//! its own and sews the results, and two faces that meet smoothly have one normal and one distance
//! all along their edge, so their new edges lie on each other.
//!
//! A face whose offset folds is refused with the place, the distance and the radius *there*
//! ([`OffsetFailure::Folds`]), one not certified with its reason ([`OffsetFailure::NotCertified`]).
//! Regular everywhere, an offset can still pass through itself far from any fold (the two sides of
//! a groove's mouth); that is asked of the result
//! ([`crate::query::self_intersection::find_face_self_crossing`]).
//!
//! Deviations: no upstream counterpart.

use super::p2::TrimmedFace;
use crate::error::offset::OffsetFailure;
use crate::error::{EntityRef, Failure, Result, SolidError};
use crate::geom::extent2d::Extent2d;
use crate::geom::tol::USE_DEFAULT;
use crate::kernel::Kernel;
use crate::math::Vec3;
use crate::nurbs::b_spline_surface::BSplineSurface;
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::nurbs::geom::Rectangle;
use crate::nurbs::knots::Side;
use crate::nurbs::srf_basic::Surface as Nurb;
use crate::nurbs::srf_tool::p1::extract_patch;
use crate::offset::construction::sheets::{
    certified_offset_along, certify_regular_along, check_reach, exact_offset_along, FaceRegion,
    Law, Regularity,
};
use crate::surface::implicit::Implicit;
use crate::surface::recognise::analytic_of;
use crate::surface::surface::Surface;
use crate::topology::brep::p2::ArenaNotifyState;
use crate::topology::brep::p3::{new_brep, with_nurb};
use crate::topology::brep::p7::{make_face_with_curves, FaceCurvesInput};
use crate::topology::face::p2 as face2;
use crate::topology::{loopuse, Brep, FaceId};

const OP: &str = "offset::offset_executive::varying::offset_face_along";

/// The face `face` of `original` moved along its surface's normal by the distance `law` gives at
/// each of its points, as a new one-face sheet. A plane by a distance that changes evenly stays a
/// plane, a cylinder or cone whose distance changes evenly along its axis stays one of the two,
/// each exactly; any other surface is a B-spline certified to lie within the body's tolerance of
/// the offset at every parameter.
///
/// `original` is only read, but for the UV trims it lacks, which are made on it.
///
/// # Errors
///
/// [`OffsetFailure::Folds`] with the point, the distance and the radius of curvature there;
/// [`OffsetFailure::NotCertified`] where the search decides neither way; a distance that is not
/// finite; a face without a surface or one with no NURBS form; those of the fit and of
/// the face constructor.
pub fn offset_face_along(
    kernel: &mut Kernel,
    original: &mut Brep,
    face: FaceId,
    law: &Law,
) -> Result<Brep> {
    kernel.check_cancelled(OP)?;
    let tol = original.tolerance();
    let domain = face2::uv_domain(original, face)?;
    let uv_box = [domain.min.x, domain.max.x, domain.min.y, domain.max.y];
    let surface = original
        .face(face)?
        .surface
        .as_ref()
        .ok_or_else(|| refused(OffsetFailure::FaceHasNoSurface { face }))?;
    let base = base_over(kernel, surface, uv_box)?;
    check_reach(law.reach(&base)?, tol)?;
    certify(kernel, original, face, &base, law, uv_box)?;

    let on = analytic_of(kernel, surface, tol)?.filter(|a| a.exact);
    let exact = match on {
        Some(on) => match outward_side(kernel, surface, &domain, &on.implicit)? {
            Some(side) => exact_offset_along(&base, &on.implicit, side, law)?,
            None => None,
        },
        None => None,
    };
    let moved = match exact {
        // the analytic kind where the net has it at the same parameters
        Some(net) => {
            BSplineSurface::from_gw_nurb(&net).copy_and_add_analytics_within(kernel, tol)?
        }
        None => {
            let net = certified_offset_along(kernel, &base, law, tol)?;
            Surface::from(BSplineSurface::from_gw_nurb(&net.surface))
        }
    };
    on_surface(kernel, original, face, moved, &domain)
}

/// `surface`'s NURBS form over the box `[u0, u1, v0, v1]`, or the whole of it where the box is
/// not inside its domain.
fn base_over(kernel: &Kernel, surface: &Surface, uv_box: [f64; 4]) -> Result<Nurb> {
    let form = with_nurb(kernel, surface)?;
    let base = form
        .as_ref()
        .and_then(|f| f.gw_nurb())
        .ok_or_else(|| SolidError::Unsupported {
            operation: OP,
            reason: "a surface with no NURBS form",
        })?;
    let [u0, u1, v0, v1] = uv_box;
    let (us, vs) = (base.u_knots(), base.v_knots());
    let whole = match (us.first(), us.last(), vs.first(), vs.last()) {
        (Some(a), Some(b), Some(c), Some(d)) => [*a, *b, *c, *d],
        _ => {
            return Err(SolidError::Unsupported {
                operation: OP,
                reason: "a surface without knots",
            })
        }
    };
    let inside = u0 >= whole[0] && u1 <= whole[1] && v0 >= whole[2] && v1 <= whole[3];
    if inside && u0 < u1 && v0 < v1 && whole != uv_box {
        return extract_patch(base, Rectangle::new(u0, u1, v0, v1));
    }
    Ok(base.clone())
}

/// Refuses the offset of `face` by `law` where it folds, or is not certified not to, on the
/// face's own part of its parameter box.
fn certify(
    kernel: &Kernel,
    original: &Brep,
    face: FaceId,
    base: &Nurb,
    law: &Law,
    uv_box: [f64; 4],
) -> Result<()> {
    let trimmed = TrimmedFace::of(kernel, original, face, uv_box)?;
    let region = trimmed.as_ref().map(|t| t as &dyn FaceRegion);
    let farthest = || law.reach(base);
    match certify_regular_along(kernel, base, law, Some(uv_box), region)? {
        Regularity::Regular => Ok(()),
        Regularity::Folds { largest, at } => {
            let distance = match at {
                Some([x, y, z]) => law.at(Vec3::new(x, y, z)),
                None => farthest()?,
            };
            Err(refused(OffsetFailure::Folds {
                face,
                distance,
                largest,
                at,
            }))
        }
        Regularity::NotCertified => Err(refused(OffsetFailure::NotCertified {
            face,
            distance: farthest()?,
        })),
    }
}

/// The side of `on` that `surface`'s normal points to, as [`exact_offset_along`] takes it: 1 along
/// a plane's normal or along the spoke from the axis (the spoke over the signed radius, so that
/// both nappes of a cone read alike), -1 against it. `None` where the middle of `domain` does not
/// tell, or for another kind of surface.
fn outward_side(
    kernel: &Kernel,
    surface: &Surface,
    domain: &Extent2d,
    on: &Implicit,
) -> Result<Option<f64>> {
    let middle = domain.evaluate(0.5, 0.5);
    let n = surface.evaluate_normal(kernel, middle, Side::Left, Side::Left)?;
    let along = match *on {
        Implicit::Plane { normal, .. } => normal,
        Implicit::Cone {
            origin,
            axis,
            radius,
            tan_angle,
        } => {
            let x = surface.evaluate_point(kernel, middle)? - origin;
            let z = x.dot(axis);
            (x - axis * z) * tan_angle.mul_add(z, radius)
        }
        Implicit::Sphere { .. } | Implicit::Torus { .. } => return Ok(None),
    };
    let side = n.dot(along);
    Ok((side.is_finite() && side != 0.0).then(|| side.signum()))
}

/// A new sheet of one face: `face`'s trims, in its parameters, on `surface`.
fn on_surface(
    kernel: &mut Kernel,
    original: &mut Brep,
    face: FaceId,
    surface: Surface,
    domain: &Extent2d,
) -> Result<Brep> {
    let curves =
        face2::create_curves_from_face(kernel, original, face, OrientType::Same, false, true)?;
    let loops = curves
        .curve_loops
        .iter()
        .map(|&count| {
            usize::try_from(count)
                .map_err(|_| SolidError::invalid_input(OP, "loop count exceeds usize"))
        })
        .collect::<Result<Vec<_>>>()?;
    let input = FaceCurvesInput {
        loops,
        curves_3d: None,
        uv_curves: curves.uv_curves,
        orientations: curves.curve_orients,
        loop_points: curves.loop_points,
    };
    let mut out = new_brep(kernel, USE_DEFAULT, USE_DEFAULT)?;
    out.set_editing_enabled(true);
    out.set_tolerance(original.tolerance());
    let region = out.infinite_region();
    let mut state = ArenaNotifyState::new(&out);
    let made = make_face_with_curves(
        kernel,
        &mut out,
        region,
        input,
        surface,
        domain,
        OrientType::Same,
        None,
        &|f| loopuse::notify_ref(EntityRef::Face(f)),
        &mut state.env(None),
    )?;
    if made.face.is_none() {
        return Err(SolidError::Unsupported {
            operation: OP,
            reason: "a face the constructor makes no face of",
        });
    }
    Ok(out)
}

/// The refusal `failure`.
fn refused(failure: OffsetFailure) -> SolidError {
    Failure::new(OP, failure).into_error()
}
