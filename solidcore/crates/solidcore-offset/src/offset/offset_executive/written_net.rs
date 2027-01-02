//! The B-spline a body's flat arrays hold for a face whose surface has no B-spline form (an
//! implicit offset), and the tolerances it is made to. SolidCraft's writer of the flat arrays
//! (`flat_from_brep` in its `smlib` crate, the way every body leaves an operation there) calls it
//! for every such face; `offset_solid` of `solidcore-ops` calls it for the faces with a seam edge,
//! so that the body holds the net those arrays are written with and the seam edge is that net's
//! seam (where the check passes the edge there, `p1::seam_passes_on_net`). The two call one
//! function, so they cannot differ. `Body::to_record`, the kernel's own
//! writer, never makes this choice: it writes such a face of a grown solid as the plain net the
//! body now holds, without the definition.

use super::p1::certified_offset_surface_with_joints;
use crate::geom::tol::{approx_tol3d, approximation_tolerance};
use crate::kernel::Kernel;
use crate::offset::construction::sheets::c0_joints_meet;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::brep::p1 as bl;
use crate::topology::brep::p3::with_nurb;
use crate::topology::{edge, vertex, Brep, FaceId};
use crate::SolidError;

/// A kernel error with the upstream call it came from, as the flat arrays' writer names it in
/// its own error.
pub type Called<T> = Result<T, (&'static str, SolidError)>;

fn called(call: &'static str) -> impl Fn(SolidError) -> (&'static str, SolidError) {
    move |e| (call, e)
}

/// `SmFace::GetTolerance`: the face's own zone tolerance.
///
/// # Errors
/// The kernel's, of reading the face.
pub fn face_tolerance(b: &Brep, f: FaceId) -> Called<f64> {
    crate::topology::face::p2::tolerance(b, f).map_err(called("SmFace::GetTolerance"))
}

/// `GetMaxZoneTol3d`: the largest of the B-rep's, its faces', edges' and vertices' tolerances.
///
/// # Errors
/// The kernel's, of reading the faces, edges and vertices.
pub fn max_zone_tol(b: &Brep) -> Called<f64> {
    let mut max = b.tolerance();
    let mut take = |t: f64| {
        if t.is_finite() && t >= 0.0 && t > max {
            max = t;
        }
    };
    for f in bl::faces(b, None).map_err(called("GetFaces"))? {
        take(face_tolerance(b, f)?);
    }
    for e in bl::edges(b, None).map_err(called("GetEdges"))? {
        take(edge::tolerance(b, e).map_err(called("SmEdge::GetTolerance"))?);
    }
    for v in bl::vertices(b, None).map_err(called("GetVertices"))? {
        take(vertex::tolerance(b, v).map_err(called("SmVertex::GetTolerance"))?);
    }
    Ok(max)
}

/// The tolerance the flat arrays of `b` state for the body (their `TOLERANCE`): twice the B-rep's
/// own tolerance, or twice `zone`, its [`max_zone_tol`], where the B-rep's own is not a positive
/// number below that.
pub fn record_tolerance(b: &Brep, zone: f64) -> f64 {
    let brep_tol = b.tolerance();
    2.0 * if brep_tol.is_finite() && brep_tol > 0.0 && brep_tol < zone {
        brep_tol
    } else {
        zone
    }
}

/// The B-spline the flat arrays of `b` hold for `surface`, the surface of its face `f` with no
/// B-spline form: [`approximate_face_surface`] within half the tolerance the arrays state for
/// the face ([`approximation_tolerance`] of the face's own and `record`, the body's
/// [`record_tolerance`]), never the body's largest (#21926). `None` where the fit gives no
/// surface.
///
/// # Errors
/// Those of [`approximate_face_surface`] and of reading the face's tolerance.
pub fn written_face_surface(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    surface: &Surface,
    record: f64,
) -> Called<Option<Surface>> {
    let zone = face_tolerance(b, f)?;
    approximate_face_surface(k, surface, approximation_tolerance(zone, record), zone)
}

/// The B-spline written for a face surface with no B-spline form, within `tol` of it (#21926).
/// An implicit offset surface gets the kernel's certified net of it, proved within `tol` at
/// every parameter ([`certified_offset_surface_with_joints`], the net a shell or a thicken
/// puts in an offset face's place). Where no certificate is made (an offset of an offset, a base
/// with no B-spline form, a pole) and for every other kind, `SmSurface::ApproximateSurface`
/// fits it to `tol`, splitting its spans up to 5 times and checking it at sampled points only;
/// its failure to reach `tol` (twice `tol` along a knot where the surface steps, the face's own
/// tolerance) fails the export, as does no surface, which would leave the arrays
/// without this face's NURBS: the face's tolerance in the record cannot be raised to cover a
/// coarser fit (the record caps it at the body's), so a fit outside it would be a record whose
/// face is not where it says.
///
/// A certified net with a full-multiplicity interior knot ([`has_interior_c0_knot`]) not proved
/// smooth is written only where that fit fails. There the base is only `C0` in its parameter (a
/// revolution's circle at its quarter knots) though tangent continuous, and the net keeps the
/// knot `C0`. Its certificate bounds the net's distance from the offset, not its normal, so the
/// net can turn its normal at that knot. An offset of the written face (a thicken of an offset
/// sheet: an emboss's slab) then meets a knot it cannot prove tangent continuous and refuses the
/// face as creased, though the face is smooth. `zone` is the face's tolerance in the record,
/// which that gate proves the net's joints within ([`net_is_tangent_continuous`]). A net that is
/// its base's circles turned (#28775: the offset of a surface of revolution, built as one) is
/// written: its every such knot is one of the base's circles or a profile knot where the net holds
/// the offset's one-sided derivatives, and across each its normal turns exactly as the base's does
/// (a crease only where the base's face has one). The base's own face is written with those knots
/// too. Where the fit does not reach `tol` (a base with double knots, or one extended past its
/// smooth neighbours), the net is still within `tol`, and a face that a later offset may refuse is
/// better than none.
///
/// # Errors
/// The kernel's, each with its call: a certificate that is unported or cancelled, the fit's
/// failure to reach `tol` where no certified net is within it, the making of a NURB.
fn approximate_face_surface(
    k: &Kernel,
    surface: &Surface,
    tol: f64,
    zone: f64,
) -> Called<Option<Surface>> {
    let part = called("SmSurface::GetOrCreateGwNurbPointer");
    let certified = match surface.kind() {
        SurfaceKind::OffsetSurface(offset) => {
            certified_offset_surface_with_joints(k, offset, tol).map(Some)
        }
        _ => Ok(None),
    };
    let unproved = match certified {
        Ok(Some((net, bound, circle_joints))) if bound <= tol => {
            if circle_joints
                || !has_interior_c0_knot(k, &net).map_err(&part)?
                || (base_is_tangent_continuous(k, surface).map_err(&part)?
                    && net_is_tangent_continuous(k, surface, &net, zone).map_err(&part)?)
            {
                return Ok(Some(net));
            }
            Some(net)
        }
        Err(e) if e.is_unported_or_cancelled() => return Err(called("certified_offset_net")(e)),
        Ok(_) | Err(_) => None,
    };
    let fitted = match (
        surface.approximate_surface(k, approx_tol3d(k, tol), 5, true),
        unproved,
    ) {
        (Err(e), Some(net)) if !e.is_unported_or_cancelled() => return Ok(Some(net)),
        (fitted, _) => fitted,
    };
    Ok(fitted
        .map_err(called("SmSurface::ApproximateSurface"))?
        .surface)
}

/// Whether `surface` is an implicit offset whose base has no knot of multiplicity its degree
/// (not upstream): every joint is at least `C1` in its parameters (an imported degree-12 loft's
/// knot of multiplicity 11), so its offset is one tangent continuous surface and a certified
/// net's `C0` knot there is the offset's own. A base with a knot of full multiplicity (a
/// revolution's circle at its quarter knots, or a net written so before and offset again) is
/// refitted, as before: even where its two sides are proved to meet tangentially, a written
/// net across such a joint left a later Thicken of the sheet (an emboss on a revolved dome)
/// unable to prove its offset regular, where the refitted face builds.
fn base_is_tangent_continuous(k: &Kernel, surface: &Surface) -> crate::Result<bool> {
    let SurfaceKind::OffsetSurface(offset) = surface.kind() else {
        return Ok(false);
    };
    let base = offset
        .extended_base_surface()
        .unwrap_or_else(|| offset.base_surface());
    if with_nurb(k, base)?.is_none_or(|part| part.gw_nurb().is_none()) {
        return Ok(false);
    }
    Ok(!has_interior_c0_knot(k, base)?)
}

/// Whether the certified `net` written for the implicit offset `surface` is itself proved
/// tangent continuous at its `C0` knots (not upstream; [`c0_joints_meet`] at the offset's own
/// distance and `tol`): the gate that a later offset of the written face (a Thicken of the
/// sheet, #22180, or an Offset of it again) meets the same joints as one surface, not a crease.
/// `tol` is the face's tolerance as the record states it, the zone a later operation reads the
/// face within, not the finer one its net is fitted to: a bicubic net is a patchwork joined
/// `C0` at every knot, its normal turning there by about its fit over a patch's width, so at
/// its own fit tolerance no net finer than a few patches would ever pass.
fn net_is_tangent_continuous(
    k: &Kernel,
    surface: &Surface,
    net: &Surface,
    tol: f64,
) -> crate::Result<bool> {
    let SurfaceKind::OffsetSurface(offset) = surface.kind() else {
        return Ok(false);
    };
    let part = with_nurb(k, net)?;
    let Some(nurb) = part.as_ref().and_then(|part| part.gw_nurb()) else {
        return Ok(false);
    };
    Ok(c0_joints_meet(nurb, offset.offset_distance(), tol).unwrap_or(false))
}

/// Whether `net`, a B-spline, has an interior knot of multiplicity its degree or more in either
/// direction, where it is only `C0` in its parameter. A surface with no NURB has none.
fn has_interior_c0_knot(k: &Kernel, net: &Surface) -> crate::Result<bool> {
    let part = with_nurb(k, net)?;
    let Some(nurb) = part.as_ref().and_then(|part| part.gw_nurb()) else {
        return Ok(false);
    };
    let (p, q) = nurb.degrees();
    let c0 = |knots: &[f64], deg: usize| {
        let (Some(&lo), Some(&hi)) = (
            knots.get(deg),
            knots.len().checked_sub(deg + 1).and_then(|i| knots.get(i)),
        ) else {
            return false;
        };
        let interior: Vec<f64> = knots
            .iter()
            .copied()
            .filter(|&x| x > lo && x < hi)
            .collect();
        deg > 0 && interior.chunk_by(|a, b| a == b).any(|run| run.len() >= deg)
    };
    Ok(c0(nurb.u_knots(), p) || c0(nurb.v_knots(), q))
}
