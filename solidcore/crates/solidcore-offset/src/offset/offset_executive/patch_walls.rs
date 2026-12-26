//! Boundary of an untrimmed polynomial patch swept along its natural normals.
//! The caller proves injectivity on the entire sweep, including its four sides.

use super::p1::certified_offset_surface;
use crate::curve::curve::Curve;
use crate::error::Result;
use crate::geom::extent1d::Extent1d;
use crate::kernel::Kernel;
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::b_spline_surface::p1::{BSplineSurface, SurfParamType};
use crate::nurbs::b_spline_surface::p2::IsoCurveOptions;
use crate::surface::offset_surface::OffsetSurface;
use crate::surface::surface::{Surface, SurfaceKind};

pub(super) fn geometry(
    k: &Kernel,
    base: &Surface,
    d: f64,
    tol: f64,
) -> Result<Option<([Surface; 6], [Curve; 12])>> {
    use SurfParamType::{U, V};

    let unit = Extent1d::from_min_max(0.0, 1.0);
    let unit_patch = |s: &BSplineSurface| {
        let domain = s.natural_uv_domain();
        domain.u_interval() == unit && domain.v_interval() == unit
    };
    let SurfaceKind::BSpline(lower) = base.kind() else {
        return Ok(None);
    };
    if !tol.is_finite()
        || tol <= 0.0
        || !d.is_finite()
        || d.abs() < 2.0 * tol
        || base.net_is_fitted()
        || base.procedural_definition().is_some()
        || lower.gw_nurb().is_none()
        || lower.is_rational()
        || !unit_patch(lower)
    {
        return Ok(None);
    }

    // Keep the definition on the cap. Its net supplies the rails at the same
    // parameters, with the kernel's chosen rigor and no second curve fit.
    let offset = OffsetSurface::new(k, d, base.clone(), true, 0)?;
    let (top, bound) = certified_offset_surface(k, &offset, tol)?;
    let SurfaceKind::BSpline(upper) = top.kind() else {
        return Ok(None);
    };
    if !(0.0..=tol).contains(&bound) || !unit_patch(upper) || upper.is_rational() {
        return Ok(None);
    }

    let iso = |s: &BSplineSurface, fixed, t| -> Result<BSplineCurve> {
        let rail = s.create_iso_parametric_curve(k, fixed, t, IsoCurveOptions::default())?;
        Ok(rail.curve)
    };
    let side = |fixed, t| -> Result<(BSplineSurface, Curve, Curve)> {
        let a = iso(lower, fixed, t)?;
        let b = iso(upper, fixed, t)?;
        // Linear in v, so the rail error contributes v times its bound.
        let wall = BSplineSurface::create_ruled_surface(&a, &b, V)?;
        Ok((wall, a.into(), b.into()))
    };
    let (bottom, a0, b0) = side(V, 0.0)?;
    let (right, a1, b1) = side(U, 1.0)?;
    let (north, a2, b2) = side(V, 1.0)?;
    let (left, a3, b3) = side(U, 0.0)?;
    if ![&bottom, &right, &north, &left].into_iter().all(unit_patch) {
        return Ok(None);
    }
    // Both horizontal rails run left to right, not around the loop.
    let c00 = iso(&bottom, U, 0.0)?.into();
    let c10 = iso(&bottom, U, 1.0)?.into();
    let c11 = iso(&north, U, 1.0)?.into();
    let c01 = iso(&north, U, 0.0)?.into();
    let edges = [a0, a1, a2, a3, b0, b1, b2, b3, c00, c10, c11, c01];
    if edges.iter().any(|edge| edge.natural_interval() != unit) {
        return Ok(None);
    }
    Ok(Some((
        [
            base.clone(),
            top,
            bottom.into(),
            right.into(),
            north.into(),
            left.into(),
        ],
        edges,
    )))
}
