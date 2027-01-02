//! Unit directions without an absolute model-length cutoff. Surface normals are
//! dimensionless: scaling a valid surface must not turn its normal into +Z.
use super::{Vec3, MAX_SPLINE_DEGREE};
use crate::plan::vec::VecExt as _;
use cad_geom::interval::gamma;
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

/// Whether a partial has no direction: each of its coordinates is within the largest `rounding` it
/// can have ([`Rounding`]; zero where that was not worked out, a partial far longer).
pub(super) fn lost(partial: Vec3, rounding: f64) -> bool {
    rounding > 0.0 && largest(partial.x, partial.y, partial.z) <= rounding
}

/// The largest rounding at a point of a spline: of each coordinate of its two first partials, and of
/// the distance between two points there that are one ([`Terms`]). Zeros where it was not worked out.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Rounding {
    pub(super) partials: [f64; 2],
    pub(super) points: f64,
}

fn largest(x: f64, y: f64, z: f64) -> f64 {
    x.abs().max(y.abs()).max(z.abs())
}

/// What the rounding of a rational spline's partial `S_d = (X_d - p W_d) / W` is worked out from, added
/// up beside its sum over the differences of neighbouring homogeneous control points `(X, W)`:
/// `X_d = Σ c_k (X_b - X_a)` and `W_d = Σ c_k (W_b - W_a)`, with `p = X / W` the point. Below, `γ_n` is
/// Higham's bound ([`gamma`]) of the relative error of a term rounded `n` times.
///
/// 1. The control points themselves. `X` is `W` times a coordinate of a point that was placed with
///    its body: four products and three sums, one product with the weight, one rounding into
///    storage. So no term of it is rounded more than six times. The terms of the placement
///    `p' = R p + t` are together at most `1 + 2 sqrt(3)` times the largest coordinate where the body
///    lay no farther out before: `|R p| <= sqrt(3) |p|` and `|t| <= |p'| + |R p|`. So `X` is off by at
///    most `ρ |X|`, `ρ = γ_6 (1 + 2 sqrt(3))`, and both ends of each difference are:
///    `ρ Σ c_k (|X_a| + |X_b|)`. The weight is not placed: it is exact here. (A body that was made
///    farther out and moved back keeps the rounding from there, which its points do not tell: a
///    tip of it can lie outside this bound, and then keeps the normal it had.)
/// 2. The sums. The coefficients `c_k` are the same numbers in all four coordinates, so their own
///    rounding only scales the differences. Beside it a term is rounded once in its difference, once
///    in its product, and once in each sum: at most `n = (p_u + 1)(p_v + 1) + 1` times, and four
///    times more in `(X_d - p W_d) / W`: `γ_(n+4) Σ c_k (|X_b - X_a| + |p| |W_b - W_a|)`.
/// 3. The point `p`, in `p W_d`: `X` and `W` are sums over the same control points, of the terms
///    `N_k X_k` and `N_k W_k`, so `p` is off by `δ = (ρ + 2 γ_n) q`, `q = Σ N_k |X_k| / |W|`, and the
///    product by `δ Σ c_k |W_b - W_a|`. (`q` bounds `|p|` in 2, and with weights of one sign it is no
///    larger than the largest coordinate, however much they differ.)
///
/// The three over `|W|` ([`Terms::rounding`]). No constant is chosen here: a partial that is zero but
/// for its rounding is within it, and a partial above it is not all rounding.
///
/// Two points that are one can lie `2 sqrt(3) δ` apart: each is off by `δ` in each coordinate. A node
/// on that point is placed no better: it can lie `sqrt(3) δ` beside it, where the circle of a cone is
/// at most twice as wide. So a side is asked for as a pole up to `4 sqrt(3) δ` ([`Terms::points`]).
/// (It is no bound for a surface that opens faster than a cone: there a node keeps the normal it
/// had.) There are no knots in it: over a very short span a partial's rounding is as long as the
/// face, and its points are as good as ever.
#[derive(Clone, Copy)]
pub(super) struct Terms {
    /// The weight `W`, and `q`.
    weight: f64,
    point: f64,
    /// The control points in the sums.
    count: usize,
    /// `Σ c_k (|X_a| + |X_b|)`, `Σ c_k |X_b - X_a|` and `Σ c_k |W_b - W_a|`.
    ends: f64,
    differences: f64,
    weights: f64,
}

impl Terms {
    /// For the partials at the homogeneous point `s`, whose terms are still to be given
    /// ([`Terms::point`]).
    pub(super) fn new(s: [f64; 4]) -> Terms {
        Terms {
            weight: s[3].abs(),
            point: 0.0,
            count: 0,
            ends: 0.0,
            differences: 0.0,
            weights: 0.0,
        }
    }

    /// The term `n c` of the point: the control point `c` at the basis function's value `n`.
    pub(super) fn point(&mut self, n: f64, c: [f64; 4]) {
        self.point += n.abs() * largest(c[0], c[1], c[2]) / self.weight;
        self.count += 1;
    }

    /// The term `c (b - a)` of a partial.
    pub(super) fn add(&mut self, c: f64, a: [f64; 4], b: [f64; 4]) {
        self.ends += c.abs() * (largest(a[0], a[1], a[2]) + largest(b[0], b[1], b[2]));
        self.differences += c.abs() * largest(b[0] - a[0], b[1] - a[1], b[2] - a[2]);
        self.weights += c.abs() * (b[3] - a[3]).abs();
    }

    /// How often a term of a sum is rounded, `n`.
    fn n(&self) -> usize {
        self.count + 1
    }

    /// `ρ`: how far off a control point's coordinate can be, relative to it.
    fn placed() -> f64 {
        gamma(6) * (1.0 + 2.0 * 3f64.sqrt())
    }

    /// `δ`: how far off a coordinate of the point can be.
    fn off(&self) -> f64 {
        (Self::placed() + 2.0 * gamma(self.n())) * self.point
    }

    /// The largest rounding of a coordinate of the partial.
    pub(super) fn rounding(&self) -> f64 {
        (Self::placed() * self.ends
            + gamma(self.n() + 4) * (self.differences + self.point * self.weights)
            + self.off() * self.weights)
            / self.weight
    }

    /// How far apart rounding can put two points that are one, where a node may lie beside them.
    pub(super) fn points(&self) -> f64 {
        4.0 * 3f64.sqrt() * self.off()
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
