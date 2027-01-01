//! Unit directions without an absolute model-length cutoff. Surface normals are
//! dimensionless: scaling a valid surface must not turn its normal into +Z.
use super::{Vec3, MAX_SPLINE_DEGREE};
use crate::plan::vec::VecExt as _;
fn direction(v: Vec3) -> Option<Vec3> {
    let scale = v.x.abs().max(v.y.abs()).max(v.z.abs());
    if !(scale > 0.0 && scale.is_finite()) {
        return None;
    }
    let v = v / scale;
    Some(v / v.len())
}
pub(super) fn normal(a: Vec3, b: Vec3) -> Option<Vec3> {
    // Keep the ordinary evaluator's operation order when the cross product
    // and the relative-angle test are representable. Rescale individual
    // tangents only when their magnitudes would underflow or overflow.
    let n = a.cross(b);
    let scale = a.len2() * b.len2();
    if scale.is_normal() && n.len2().is_normal() {
        if n.len2() <= 1e-20 * scale {
            return None;
        }
        if let Some(unit) = n.normalized() {
            return Some(unit);
        }
    }
    let n = direction(a)?.cross(direction(b)?);
    if n.len2() > 1e-20 {
        direction(n)
    } else {
        None
    }
}

/// A clamped rational boundary can be one geometric point even when its
/// homogeneous controls differ in weight. Quotient cancellation then leaves a
/// tiny nonzero tangent after placement. Recognize that pole for normal sampling
/// only; the surface point, derivatives and CAD validation stay unchanged.
/// Inspect only the active degree+1 controls, never an unbounded full row.
pub(super) fn collapsed_boundary(surface: &super::EvalSurface, u: f64, v: f64) -> bool {
    let super::EvalSurface::Nurbs {
        degree,
        knots,
        count,
        ctrl,
        ..
    } = surface
    else {
        return false;
    };
    let uv = [u, v];
    let collapsed = |d: usize| -> Option<bool> {
        let (p, n, t) = (*degree.get(d)?, *count.get(d)?, *uv.get(d)?);
        let k = knots.get(d)?;
        let row = if t == *k.get(p)? && k.get(..=p)?.iter().all(|x| *x == t) {
            0
        } else if t == *k.get(n)? && k.get(n..)?.iter().all(|x| *x == t) {
            n.checked_sub(1)?
        } else {
            return Some(false);
        };
        let other = 1usize.checked_sub(d)?;
        let p = *degree.get(other)?;
        if !(1..=MAX_SPLINE_DEGREE).contains(&p) {
            return Some(false);
        }
        let span = super::span_of(knots.get(other)?, p, *count.get(other)?, *uv.get(other)?);
        let width = *count.first()?;
        let inward = if row == 0 { 1 } else { row.checked_sub(1)? };
        let at = |i: usize, row: usize| -> Option<Vec3> {
            let index = if d == 0 {
                i.checked_mul(width)?.checked_add(row)?
            } else {
                row.checked_mul(width)?.checked_add(i)?
            };
            let &[x, y, z, w] = ctrl.get(index)?;
            let point = Vec3::new(x / w, y / w, z / w);
            point.is_finite().then_some(point)
        };
        let first = span.checked_sub(p)?;
        let anchor = at(first, row)?;
        let mut scale = 0.0_f64;
        let mut magnitude = 0.0_f64;
        let mut deviation = 0.0_f64;
        let max_component = |v: Vec3| v.x.abs().max(v.y.abs()).max(v.z.abs());
        for i in first..=span {
            let point = at(i, row)?;
            magnitude = magnitude.max(max_component(point));
            deviation = deviation.max(max_component(point - anchor));
            scale = scale.max(max_component(at(i, inward)? - point));
        }
        Some(scale.is_finite() && deviation <= 64.0 * f64::EPSILON * scale.max(magnitude))
    };
    collapsed(0).unwrap_or(false) || collapsed(1).unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan::EvalSurface;

    /// Rational quadratic quarter-sphere octant centered at `center` with radius `r`
    /// whose north pole is the collapsed boundary row `v = 1.0`.
    fn octant_patch(center: Vec3, r: f64) -> EvalSurface {
        let w = std::f64::consts::FRAC_1_SQRT_2;
        let p = |x: f64, y: f64, z: f64, weight: f64| {
            [
                (center.x + r * x) * weight,
                (center.y + r * y) * weight,
                (center.z + r * z) * weight,
                weight,
            ]
        };
        let ctrl = vec![
            // v = 0 (equator: +X -> +Y)
            p(1.0, 0.0, 0.0, 1.0),
            p(1.0, 1.0, 0.0, w),
            p(0.0, 1.0, 0.0, 1.0),
            // v = 0.5 control row (equator raised to z = 1)
            p(1.0, 0.0, 1.0, w),
            p(1.0, 1.0, 1.0, w * w),
            p(0.0, 1.0, 1.0, w),
            // v = 1 (collapsed north pole)
            p(0.0, 0.0, 1.0, 1.0),
            p(0.0, 0.0, 1.0, w),
            p(0.0, 0.0, 1.0, 1.0),
        ];
        EvalSurface::nurbs(
            [2, 2],
            [
                vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
                vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            ],
            [3, 3],
            ctrl,
        )
    }

    #[test]
    fn collapsed_boundary_detects_offset_rational_pole_noise() {
        let r = 3.0_f64;
        let w = std::f64::consts::FRAC_1_SQRT_2;
        // Find an offset coordinate in [300, 600] where dividing the weighted pole
        // back by `w` introduces a rounding difference larger than `64 * EPSILON * scale`
        // (for r = 3.0, the scale-only threshold is ~4.26e-14, while 1 ULP at 400..512 is 5.68e-14).
        let cx = (300..=600)
            .map(f64::from)
            .find(|&c| ((c * w) / w - c).abs() > 0.0)
            .expect("exists an integer coordinate in [300, 600] with rational roundoff");
        let center = Vec3::new(cx, 340.0, 0.0);
        let s = octant_patch(center, r);
        assert!(
            collapsed_boundary(&s, 0.5, 1.0),
            "pole row at center {center:?} with coordinate-magnitude rounding noise should be detected as collapsed"
        );
        let (_, n) = s.eval(0.5, 1.0);
        assert!(
            n.dot(Vec3::Z) > 0.999,
            "expected outward pole normal near +Z, got {n:?}"
        );
    }

    #[test]
    fn collapsed_boundary_rejects_tiny_real_boundary_edge() {
        // Non-collapsed patch far from origin whose boundary edge is 1e-6 (well above
        // coordinate rounding noise of ~64 * EPSILON * 400 = 5.7e-12).
        let base = 400.0_f64;
        let edge = 1e-6_f64;
        let ctrl = vec![
            [base, base, 0.0, 1.0],
            [base + edge, base, 0.0, 1.0],
            [base, base + 1.0, 0.0, 1.0],
            [base + edge, base + 1.0, 0.0, 1.0],
        ];
        let s = EvalSurface::nurbs(
            [1, 1],
            [vec![0.0, 0.0, 1.0, 1.0], vec![0.0, 0.0, 1.0, 1.0]],
            [2, 2],
            ctrl,
        );
        assert!(!collapsed_boundary(&s, 0.5, 0.0));
    }
}
