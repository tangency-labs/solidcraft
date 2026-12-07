//! A corner patch's helpers: the foot of a point on a surface, a Bernstein product and a
//! rational span. The tight corner's spec builds its patch with them.

use crate::error::blend::BlendFailure;
use crate::error::{Failure, Result, SolidError, SM_ERR_NULL_POINTER};
use crate::kernel::Kernel;
use crate::math::{Point2, Point3, EFF_ZERO};
use crate::nurbs::b_spline_curve::p1::{BSplineCurveForm, CanonicalData, KnotType};
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::b_spline_surface_n_lib::p2::EvaluateFlags;
use crate::nurbs::knots::Side;
use crate::surface::surface::Surface;

/// The operation an exact mitre curve's failures name.
pub const OP_EXACT: &str = "blend::blend_corner::exact_mitre_curve";

/// A defect of `op` where something the kernel built or just checked is missing (`why`),
/// with the `SM_ERR_NULL_POINTER` status of the `NER` it replaces.
#[track_caller]
pub fn missing_defect(op: &'static str, why: &'static str) -> SolidError {
    Failure::new(op, BlendFailure::Defect { why })
        .with_status(SM_ERR_NULL_POINTER)
        .into_error()
}

/// One Newton step of the foot's normal equations at `uv`: the change of `uv` towards the
/// point of `surface` nearest `point`. On a surface affine in its parameters (a plane's) the
/// step from any `uv` lands on the foot, also where the foot is past the surface's box.
/// `None` where the normal equations are singular.
pub fn foot_step(
    k: &Kernel,
    surface: &Surface,
    point: Point3,
    uv: Point2,
) -> Result<Option<(f64, f64)>> {
    let flags = EvaluateFlags {
        u_side: Side::Left,
        v_side: Side::Left,
        only_upper_half: true,
        non_zero_tangents: false,
    };
    let d = surface.evaluate(k, uv, 1, 1, flags)?;
    let at = |i: usize, j: usize| {
        d.get(i).and_then(|row| row.get(j)).copied().ok_or_else(|| {
            missing_defect(
                OP_EXACT,
                "the surface's evaluation to first order returned fewer derivatives than asked",
            )
        })
    };
    let r = point - at(0, 0)?;
    let su = at(1, 0)?;
    let sv = at(0, 1)?;
    let a = su.dot(su);
    let b = su.dot(sv);
    let c = sv.dot(sv);
    let det = a * c - b * b;
    if det <= EFF_ZERO * a * c {
        return Ok(None);
    }
    let ru = su.dot(r);
    let rv = sv.dot(r);
    Ok(Some(((c * ru - b * rv) / det, (a * rv - b * ru) / det)))
}

/// `sm_FootOnSurface`: the point of `surface` nearest `point` (on it), from the guess
/// `uv`: Newton on the foot's normal equations, to rounding. `None` where it does not
/// converge in 40 steps (or the normal equations are singular).
pub fn foot_on_surface(
    k: &Kernel,
    surface: &Surface,
    point: Point3,
    mut uv: Point2,
) -> Result<Option<Point2>> {
    for _ in 0..40 {
        let Some((du, dv)) = foot_step(k, surface, point, uv)? else {
            return Ok(None);
        };
        uv.x += du;
        uv.y += dv;
        if du.abs() + dv.abs() <= 4.0 * EFF_ZERO * (1.0 + uv.x.abs() + uv.y.abs()) {
            return Ok(Some(uv));
        }
    }
    Ok(None)
}

/// `sm_BernsteinProduct21`: the product of two polynomials in Bernstein form on [0, 1], of
/// degrees 2 (`q`) and 1 (`l`): the cubic's Bernstein coefficients.
pub fn bernstein_product_21(q: [f64; 3], l: [f64; 2]) -> [f64; 4] {
    [
        q[0] * l[0],
        (q[0] * l[1] + 2.0 * q[1] * l[0]) / 3.0,
        (2.0 * q[1] * l[1] + q[2] * l[0]) / 3.0,
        q[2] * l[1],
    ]
}

/// A rational B-spline of one span (`SmBSplineCurve::CreateCanonical`, end
/// multiplicities `degree + 1` on `knots`).
pub fn rational_span(
    dim: u64,
    degree: usize,
    points: &[Point3],
    weights: &[f64],
    form: BSplineCurveForm,
    knots: [f64; 2],
) -> Result<BSplineCurve> {
    BSplineCurve::create_canonical(&CanonicalData {
        dim,
        degree,
        control_points: points,
        form,
        knot_multiplicities: &[degree + 1, degree + 1],
        knots: &knots,
        knot_type: KnotType::Unspecified,
        weights: Some(weights),
        trim: None,
    })
}
