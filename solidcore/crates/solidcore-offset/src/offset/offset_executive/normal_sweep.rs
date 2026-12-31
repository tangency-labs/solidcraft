//! Global injectivity of a polynomial patch swept along its unit normals.
//!
//! Enclose all three columns of the Jacobian independently in one world-frame
//! interval matrix. Between any two parameters in the box, the image difference
//! is the average Jacobian along their segment times their difference. The same
//! matrix box contains that average. A strictly positive interval determinant
//! therefore suffices; a positive pointwise determinant alone would not.
//! C1 joins make the sweep continuous, so we can integrate piecewise, using
//! either adjacent polynomial for a segment lying on a knot line.

use crate::error::Result;
use crate::kernel::Kernel;
use crate::nurbs::b_spline_surface::BSplineSurface;
use crate::nurbs::math::{NOW, NOZ};
use solidcore_kernel::eval::ray_tensor::Interval as I;

type Vector = [I; 3];

fn zip([x, y, z]: Vector, [a, b, c]: Vector, op: fn(I, I) -> I) -> Vector {
    [op(x, a), op(y, b), op(z, c)]
}

fn cross([x, y, z]: Vector, [a, b, c]: Vector) -> Vector {
    [
        y.mul(c).sub(z.mul(b)),
        z.mul(a).sub(x.mul(c)),
        x.mul(b).sub(y.mul(a)),
    ]
}

fn dot(a: Vector, b: Vector) -> I {
    zip(a, b, I::mul).into_iter().fold(I::ZERO, I::add)
}

struct Axis<'a> {
    knots: &'a [f64],
    degree: usize,
    last: usize,
}

impl Axis<'_> {
    fn clamped_c1(&self) -> bool {
        let (p, n, k) = (self.degree, self.last, self.knots);
        if p == 0 || p > n || n.checked_add(p).and_then(|x| x.checked_add(2)) != Some(k.len()) {
            return false;
        }
        let mut run = 0;
        let mut previous = f64::NEG_INFINITY;
        for (i, &t) in k.iter().enumerate() {
            if !t.is_finite() || t < previous {
                return false;
            }
            run = if previous == t { run + 1 } else { 1 };
            let valid = if i <= p {
                run == i + 1
            } else if i <= n {
                run < p
            } else {
                run == i - n
            };
            if !valid {
                return false;
            }
            previous = t;
        }
        true
    }

    // Each differentiation drops the two outer knots. For derivative order r
    // the right knot stays at i+p+1 and the left advances to i+r
    // (The NURBS Book, algorithm A3.3).
    fn difference(&self, i: usize, order: usize, a: Vector, b: Vector) -> Option<Vector> {
        let right = I::point(*self.knots.get(i + self.degree + 1)?);
        let width = right.sub(I::point(*self.knots.get(i + order)?));
        if !width.is_finite() || width.lo <= 0.0 {
            return None;
        }
        let degree = u32::try_from(self.degree + 1 - order).ok()?;
        let factor = I::point(f64::from(degree)).div(width);
        Some(zip(b, a, I::sub).map(|x| x.mul(factor)))
    }
}

// Nonnegative tensor basis functions sum to one on every open span.
// Stream the derivative controls, including both limits at second-derivative jumps.
fn hull(
    k: &Kernel,
    n: usize,
    m: usize,
    control: impl Fn(usize, usize) -> Option<Vector>,
) -> Result<Option<Vector>> {
    let Some(mut bounds) = control(0, 0) else {
        return Ok(None);
    };
    for i in 0..n {
        k.check_cancelled("Thicken normal sweep")?;
        for j in 0..m {
            let Some(point) = control(i, j) else {
                return Ok(None);
            };
            bounds = zip(bounds, point, I::hull);
        }
    }
    Ok(bounds.into_iter().all(I::is_finite).then_some(bounds))
}

/// Certify `S + t normalize(S_u cross S_v)` for all t between zero and
/// `distance`, inclusive. False means unknown. The net must be the definition,
/// not an approximation, and the sign must refer to its own parameter order.
pub(super) fn injective(k: &Kernel, net: &BSplineSurface, distance: f64) -> Result<bool> {
    let Some(s) = net.gw_nurb() else {
        return Ok(false);
    };
    let (n, m) = (s.n(), s.m());
    let u = Axis {
        knots: s.u_knots(),
        degree: s.p(),
        last: n,
    };
    let v = Axis {
        knots: s.v_knots(),
        degree: s.q(),
        last: m,
    };
    if !distance.is_finite() || !u.clamped_c1() || !v.clamped_c1() {
        return Ok(false);
    }
    let point = |i, j| {
        let p = s.cpt(i, j).ok()?;
        let xyz = [p.x, p.y, p.z];
        (p.w == NOW && p.z != NOZ && xyz.into_iter().all(f64::is_finite)).then(|| xyz.map(I::point))
    };
    let du = |i, j| u.difference(i, 1, point(i, j)?, point(i + 1, j)?);
    let dv = |i, j| v.difference(j, 1, point(i, j)?, point(i, j + 1)?);
    let Some(a) = hull(k, n, m + 1, du)? else {
        return Ok(false);
    };
    let Some(b) = hull(k, n + 1, m, dv)? else {
        return Ok(false);
    };
    let aa = if u.degree == 1 {
        Some([I::ZERO; 3])
    } else {
        hull(k, n - 1, m + 1, |i, j| {
            u.difference(i, 2, du(i, j)?, du(i + 1, j)?)
        })?
    };
    let ab = hull(k, n, m, |i, j| v.difference(j, 1, du(i, j)?, du(i, j + 1)?))?;
    let bb = if v.degree == 1 {
        Some([I::ZERO; 3])
    } else {
        hull(k, n + 1, m - 1, |i, j| {
            v.difference(j, 2, dv(i, j)?, dv(i, j + 1)?)
        })?
    };

    let (Some(aa), Some(ab), Some(bb)) = (aa, ab, bb) else {
        return Ok(false);
    };
    let w = cross(a, b);
    let length = w.map(I::square).into_iter().fold(I::ZERO, I::add).sqrt();
    if !length.is_finite() || length.lo <= 0.0 {
        return Ok(false);
    }
    let normal = w.map(|x| x.div(length));
    let t = I::ZERO.hull(I::point(distance));
    // dN = (dw - N (N dot dw)) / |w|.
    let column = |tangent, da, db| {
        let dw = zip(cross(da, b), cross(a, db), I::add);
        let radial = dot(normal, dw);
        let projected = zip(dw, normal.map(|x| x.mul(radial)), I::sub);
        zip(tangent, projected.map(|x| x.div(length).mul(t)), I::add)
    };
    let d = dot(cross(column(a, aa, ab), column(b, ab, bb)), normal);
    Ok(d.is_finite() && d.lo > 0.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nurbs::math::CPoint;

    fn injective(net: &BSplineSurface, distance: f64) -> bool {
        super::injective(&Kernel::default(), net, distance).unwrap()
    }

    #[test]
    fn cancelled_sweep_is_not_an_eligibility_refusal() {
        let mut k = Kernel::default();
        let token = crate::kernel::CancelToken::new();
        k.set_cancel_token(token.clone());
        let patch = extrusion(&[(0.0, 0.0), (1.0, 0.0)], 1, &[0.0, 0.0, 1.0, 1.0], 0.0);
        token.cancel();
        assert!(matches!(
            super::injective(&k, &patch, 1.0),
            Err(crate::error::SolidError::Cancelled { .. })
        ));
    }

    fn extrusion(
        profile: &[(f64, f64)],
        degree: usize,
        knots: &[f64],
        shear: f64,
    ) -> BSplineSurface {
        let rows = [0.0, 1.0].map(|u| {
            profile
                .iter()
                .map(|&(x, y)| CPoint::new(x, y + shear * u, 120.0 * u, NOW))
                .collect()
        });
        BSplineSurface::from_data(
            1,
            profile.len() - 1,
            1,
            degree,
            3,
            knots.len() - 1,
            &rows,
            &[0.0, 0.0, 1.0, 1.0],
            knots,
        )
        .unwrap()
    }

    #[test]
    fn bowed_rib_with_double_cubic_knot() {
        // Two cubic spans of y = 2 - x^2/200, sharing their midpoint tangent.
        let rib = extrusion(
            &[
                (-20.0, 0.0),
                (-40.0 / 3.0, 4.0 / 3.0),
                (-20.0 / 3.0, 2.0),
                (20.0 / 3.0, 2.0),
                (40.0 / 3.0, 4.0 / 3.0),
                (20.0, 0.0),
            ],
            3,
            &[0.0, 0.0, 0.0, 0.0, 0.5, 0.5, 1.0, 1.0, 1.0, 1.0],
            8.0,
        );
        assert!(injective(&rib, 3.0));
        assert!(injective(&rib, -3.0));
        assert!(!injective(&rib, f64::NAN));
    }

    #[test]
    fn focal_distance_is_signed_and_inclusive() {
        // y = x^2/2, normal towards +y at the apex, radius one there.
        let patch = extrusion(
            &[(-0.1, 0.005), (0.0, -0.005), (0.1, 0.005)],
            2,
            &[0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            0.0,
        );
        assert!(injective(&patch, -2.0));
        assert!(!injective(&patch, 1.0));
        assert!(!injective(&patch, 2.0));
    }

    #[test]
    fn rejects_a_crease_and_a_singular_tangent() {
        let crease = extrusion(
            &[(0.0, 0.0), (1.0, 0.0), (2.0, 0.1)],
            1,
            &[0.0, 0.0, 0.5, 1.0, 1.0],
            0.0,
        );
        let singular = extrusion(&[(0.0, 0.0); 2], 1, &[0.0, 0.0, 1.0, 1.0], 0.0);
        assert!(!injective(&crease, 0.1));
        assert!(!injective(&singular, 0.0));
    }
}
