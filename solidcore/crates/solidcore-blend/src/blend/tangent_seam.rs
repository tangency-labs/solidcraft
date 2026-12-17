//! A tangent seam can end at its trim while the end face already carries its continuation.
//! The rail crossing and the cap use the same iso-curve of the end face.

use crate::curve::curve::{Curve, CurveKind};
use crate::error::Result;
use crate::geom::extent1d::Extent1d;
use crate::kernel::Kernel;
use crate::math::{Point3, EFF_ZERO};
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::b_spline_surface::SurfParamType;
use crate::query::curve_surface_gap::{
    curve_surface_gap_bound_within, trim_same_parameter_gap_bound_within,
};
use crate::query::seam_bound::seam_angle_within;
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::p5::DropPointOptions;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::edgeuse::p1 as eu;
use crate::topology::{edge, Brep, EdgeuseId};

/// The pieces the tangent-angle enclosure may split the continuation into.
const ANGLE_PIECES: usize = 4096;

/// Extracts the end surface's untrimmed iso-curve, parameterized as the seam edge.
/// A cylindrical rail face can carry it when its whole gap stays within the seam's zone.
pub(super) fn continuation(
    k: &Kernel,
    b: &Brep,
    rail_use: EdgeuseId,
    rail: &Surface,
    tangent_tol: f64,
) -> Result<Option<Curve>> {
    if !matches!(rail.kind(), SurfaceKind::Cone(cone) if cone.is_cylinder()) {
        return Ok(None);
    }
    let (Some(seam), Some(end_use)) = (eu::edge(b, rail_use)?, eu::radial(b, rail_use)?) else {
        return Ok(None);
    };
    let Some(end_face) = eu::face(b, end_use)? else {
        return Ok(None);
    };
    let (Some(end), Some(edge_curve)) = (b.face(end_face)?.surface.as_ref(), edge::curve(b, seam)?)
    else {
        return Ok(None);
    };
    if !matches!(end.kind(), SurfaceKind::BSpline(_))
        || end.procedural_blend().is_some()
        || end.procedural_sweep().is_some()
        || end.offset_definition().is_some()
    {
        return Ok(None);
    }
    // UV trims may be discarded in the blend's target copy. Use the seam's
    // ends to identify the likely boundary, then prove the whole trimmed arc
    // lies there. The drop only chooses the boundary and its parameter map.
    let domain = end.natural_uv_domain_with_nurb(k)?;
    let old = edge::interval(b, seam)?;
    let tol = edge::tolerance(b, seam)?;
    let at = |t| {
        end.drop_point::<NoObject>(
            k,
            edge_curve.evaluate_point(k, t)?,
            &domain,
            &DropPointOptions::default(),
        )
    };
    let (a, z) = (at(old.min())?, at(old.max())?);
    if !(a.success && z.success && a.gap <= tol && z.gap <= tol) {
        return Ok(None);
    }
    let (a, z) = (a.result_uv, z.result_uv);
    let size = domain.size();
    if !(size.x.is_finite() && size.y.is_finite() && size.x > 0.0 && size.y > 0.0) {
        return Ok(None);
    }
    let middle = domain.min + size * 0.5;
    let (fixed, value, from, to, start, stop) =
        if (a.x - z.x).abs() / size.x < (a.y - z.y).abs() / size.y {
            let u = if a.x < middle.x {
                domain.min.x
            } else {
                domain.max.x
            };
            (
                SurfParamType::U,
                u,
                a.y,
                z.y,
                Point3::new(u, a.y, 0.0),
                Point3::new(u, z.y, 0.0),
            )
        } else {
            let v = if a.y < middle.y {
                domain.min.y
            } else {
                domain.max.y
            };
            (
                SurfParamType::V,
                v,
                a.x,
                z.x,
                Point3::new(a.x, v, 0.0),
                Point3::new(z.x, v, 0.0),
            )
        };
    if ![from, to].into_iter().all(f64::is_finite) || from == to {
        return Ok(None);
    }
    let mut uv = Curve::from(BSplineCurve::create_line_segment(2, start, stop)?);
    uv.edit_parameterization_exactly(k, &old)?;
    let held = trim_same_parameter_gap_bound_within(
        k,
        end,
        edge_curve,
        &uv,
        [old.min(), old.max()],
        0.0,
        [tol, tol],
        None,
    )?;
    if !held.is_some_and(|gap| gap <= tol) {
        return Ok(None);
    }

    let mut curve = end
        .create_iso_parametric_curve(k, fixed, value, tol, Some(&domain), false)?
        .curve;
    let natural = curve.natural_interval();
    let to_edge = |t| old.evaluate((t - from) / (to - from));
    let a = to_edge(natural.min());
    let z = to_edge(natural.max());
    if !a.is_finite() || !z.is_finite() || a == z {
        return Ok(None);
    }
    let range = Extent1d::from_min_max(a, z);
    let slack = EFF_ZERO * (1.0 + old.length());
    if !(range.min() < old.min() - slack || range.max() > old.max() + slack) {
        return Ok(None);
    }
    if from > to {
        curve.reverse_parameterization(k, &natural)?;
    }
    curve.edit_parameterization_exactly(k, &range)?;
    let CurveKind::BSpline(net) = curve.kind() else {
        return Ok(None);
    };
    let bound = curve_surface_gap_bound_within(
        k,
        rail,
        &rail.natural_uv_domain_with_nurb(k)?,
        net,
        [range.min(), range.max()],
        0.0,
        [tol, tol],
        false,
    )?;
    // The local seam model also requires the normal lines to stay tangent.
    // Use the same enclosure as for an existing seam, with its finite work budget.
    if !bound.is_some_and(|gap| gap <= tol)
        || !seam_angle_within(k, net, range, [end, rail], tangent_tol, ANGLE_PIECES)?
    {
        return Ok(None);
    }
    Ok(Some(curve))
}
