//! Geometric continuity of order `n` (G0 … G4) between two surfaces that share a curve, in the
//! linkage-curve formulation (moved to [`solidcore_nurbs::form_fill::linkage`], which documents it).
//! The kernel keeps [`surface_jet`], which reads a surface through its evaluator, and
//! [`from_partials`] in its vectors.

use crate::eval::SurfaceEval;
use solidcore_nurbs::plan::partials::MAX_PARTIAL_ORDER;

use crate::Vec3;

/// A surface's partial derivatives on the kernel's vector, as [`SurfaceEval::partials`] gives them.
type Partials = [[Vec3; MAX_PARTIAL_ORDER + 1]; MAX_PARTIAL_ORDER + 1];

pub use solidcore_nurbs::form_fill::linkage::{Jet, Target, MAX_CONTINUITY};

const _: () = assert!(MAX_CONTINUITY == MAX_PARTIAL_ORDER);

/// The surface `s` near `uv` as a height along its unit normal `n` (either sign) over its tangent
/// plane, to order `order` (2 ..= [`MAX_CONTINUITY`]), on the frame `t = n × w`, `w` (`w` a unit
/// tangent vector): see [`Jet`]. `None` where the surface has no tangent plane (a pole) or cannot
/// be evaluated.
pub fn surface_jet(s: &SurfaceEval, uv: [f64; 2], n: Vec3, w: Vec3, order: usize) -> Option<Jet> {
    if !(2..=MAX_CONTINUITY).contains(&order) {
        return None;
    }
    from_partials(&s.partials(uv[0], uv[1])?, n, w, order)
}

/// Height jet from the source surface's exact partial derivative data
/// ([`solidcore_nurbs::form_fill::linkage::from_partials`]).
pub fn from_partials(d: &Partials, n: Vec3, w: Vec3, order: usize) -> Option<Jet> {
    solidcore_nurbs::form_fill::linkage::from_partials(
        &d.map(|row| row.map(Vec3::to_array)),
        n.to_array(),
        w.to_array(),
        order,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::eval::vec::VecExt;
    use crate::eval::{Frame, Surface};
    use crate::math::det;

    fn frame() -> Frame {
        Frame {
            origin: [1.0, -2.0, 0.5],
            x_axis: [1.0, 0.0, 0.0],
            y_axis: [0.0, 1.0, 0.0],
        }
    }

    /// A sphere of radius `r` as a height over its tangent plane along the outward normal:
    /// `H(x) = √(r² − |x|²) − r`, so `H₂(a) = −|a|²/r`, `H₃ = 0`, `H₄(a) = −3|a|⁴/r³`.
    #[test]
    fn a_sphere_is_a_height_whose_forms_are_its_radius_s() {
        let r = 7.0;
        let s = SurfaceEval::new(&Surface::Sphere {
            frame: frame(),
            radius: r,
        })
        .unwrap();
        for uv in [[0.3, 0.2], [2.0, -0.9], [4.5, 1.1]] {
            let (_, su, sv) = s.derivs(uv[0], uv[1]).unwrap();
            let n = su.cross(sv).normalized().unwrap();
            let w = (su + sv * 0.5).normalized().unwrap();
            let jet = surface_jet(&s, uv, n, w, 4).unwrap();
            for (a, len2) in [
                ([1.0, 0.0], 1.0),
                ([0.0, 1.0], 1.0),
                ([1.0, 1.0], 2.0),
                ([0.6, -0.8], 1.0),
            ] {
                assert!(
                    (jet.form(2, a).unwrap() + len2 / r).abs() < 1e-12,
                    "H2 at {uv:?} along {a:?}"
                );
                assert!(
                    jet.form(3, a).unwrap().abs() < 1e-11,
                    "H3 at {uv:?} along {a:?}"
                );
                assert!(
                    (jet.form(4, a).unwrap() + 3.0 * len2 * len2 / det::powi(r, 3)).abs() < 1e-11,
                    "H4 at {uv:?} along {a:?}"
                );
            }
        }
    }

    /// A cylinder bends across its axis only: the height depends on the component round it, as the
    /// circle's `√(r² − x²) − r` does; along its axis it is straight.
    #[test]
    fn a_cylinder_bends_round_its_axis_and_not_along_it() {
        let r = 4.0;
        let s = SurfaceEval::new(&Surface::Cylinder {
            frame: frame(),
            radius: r,
        })
        .unwrap();
        let uv = [0.7, 3.0];
        let (_, su, sv) = s.derivs(uv[0], uv[1]).unwrap();
        let n = su.cross(sv).normalized().unwrap();
        // w along the axis: t = n × w runs round the cylinder.
        let jet = surface_jet(&s, uv, n, sv.normalized().unwrap(), 4).unwrap();
        let around = [1.0, 0.0];
        assert!((jet.form(2, around).unwrap().abs() - 1.0 / r).abs() < 1e-12);
        assert!((jet.form(4, around).unwrap().abs() - 3.0 / det::powi(r, 3)).abs() < 1e-11);
        for m in 2..=4 {
            assert!(
                jet.form(m, [0.0, 1.0]).unwrap().abs() < 1e-12,
                "straight along the axis: H{m}"
            );
        }
    }

    /// The same cylinder on its NURBS form (rational quadratic arcs, as SMLib holds it) has the same
    /// jet: the height is the surface's, whatever its parameterisation.
    #[test]
    fn a_cylinder_and_its_nurbs_form_have_one_jet() {
        let label = Surface::Cylinder {
            frame: frame(),
            radius: 4.0,
        };
        let (form, _) = crate::eval::form::surface(&label, [[0.0, 2.0], [-1.0, 5.0]]).unwrap();
        let (a, b) = (
            SurfaceEval::new(&label).unwrap(),
            SurfaceEval::new(&form).unwrap(),
        );
        let p = a.point([0.9, 2.0]).unwrap();
        let uv = b.project(p, None, 1e-9).unwrap();
        let (_, su, sv) = a.derivs(0.9, 2.0).unwrap();
        let n = su.cross(sv).normalized().unwrap();
        let w = (su.normalized().unwrap() * 0.6 + sv * 0.8)
            .normalized()
            .unwrap();
        let (ja, jb) = (
            surface_jet(&a, [0.9, 2.0], n, w, 4).unwrap(),
            surface_jet(&b, uv, n, w, 4).unwrap(),
        );
        for m in 2..=4 {
            for x in [[1.0, 0.0], [0.0, 1.0], [0.3, 0.7]] {
                let (fa, fb) = (ja.form(m, x).unwrap(), jb.form(m, x).unwrap());
                assert!(
                    (fa - fb).abs() < 1e-9 * fa.abs().max(1.0),
                    "H{m}({x:?}): {fa} vs {fb}"
                );
            }
        }
    }

    /// The targets are the linkage conditions: order 2 the form in the curve's direction, order 3
    /// `3·H₂(x₁, x₂) + H₃(x₁)`.
    #[test]
    fn the_targets_are_the_height_s_taylor_terms_along_the_curve() {
        let mut forms = [[0.0; MAX_CONTINUITY + 1]; MAX_CONTINUITY - 1];
        forms[0] = [2.0, 0.5, -1.0, 0.0, 0.0];
        forms[1] = [0.3, -0.2, 0.1, 0.7, 0.0];
        let jet = Jet { order: 3, forms };
        let (x1, x2) = ([0.8, 0.4], [0.1, -0.5]);
        let got = jet.targets(&[x1, x2]).unwrap();
        let h2 = |a: [f64; 2], b: [f64; 2]| {
            2.0 * a[0] * b[0] + 0.25 * (a[0] * b[1] + a[1] * b[0]) - a[1] * b[1]
        };
        assert!((got[0] - h2(x1, x1)).abs() < 1e-14);
        assert!((got[1] - (3.0 * h2(x1, x2) + jet.form(3, x1).unwrap())).abs() < 1e-14);
        assert!(jet.targets(&[x1]).is_none(), "order 3 reads c″");
    }

    #[test]
    fn hostile_orders_and_degenerate_points_are_refused() {
        let s = SurfaceEval::new(&Surface::Sphere {
            frame: frame(),
            radius: 2.0,
        })
        .unwrap();
        let (n, w) = (Vec3::Z, Vec3::X);
        assert!(surface_jet(&s, [0.0, 0.0], Vec3::X, Vec3::Y, 5).is_none());
        assert!(surface_jet(&s, [0.0, 0.0], Vec3::X, Vec3::Y, 1).is_none());
        // At the pole the latitude's parameterisation has no tangent plane.
        assert!(surface_jet(&s, [0.0, std::f64::consts::FRAC_PI_2], n, w, 2).is_none());
        assert!(surface_jet(&s, [f64::NAN, 0.0], n, w, 2).is_none());
        let jet = Jet {
            order: 2,
            forms: [[f64::NAN; MAX_CONTINUITY + 1]; MAX_CONTINUITY - 1],
        };
        assert!(!jet.is_finite());
        assert!(jet.form(3, [1.0, 0.0]).is_none(), "beyond its order");
    }

    #[test]
    fn linkage_linearised_targets_have_the_closed_form_polynomial_gradients() {
        let mut forms = [[0.; 5]; 3];
        forms[0] = [2., 0.5, -1., 0., 0.];
        forms[1] = [0.3, -0.2, 0.1, 0.7, 0.];
        let jet = Jet { order: 3, forms };
        let (a, b, c, d) = (0.8, 0.4, 0.1, -0.5);
        let targets = jet.linearised(&[[a, b], [c, d]]).unwrap();
        let h2 = 2. * a * a + 0.5 * a * b - b * b;
        let h3 = 0.3 * a * a * a - 0.2 * a * a * b + 0.1 * a * b * b + 0.7 * b * b * b;
        assert!((targets[0].value - h2).abs() < 1e-14);
        assert!(
            (targets[1].value - (3. * (2. * a * c + 0.25 * (a * d + b * c) - b * d) + h3)).abs()
                < 1e-14
        );
        let expected2 = [[4. * a + 0.5 * b, 0.5 * a - 2. * b], [0., 0.], [0., 0.]];
        let expected3 = [
            [
                3. * (2. * c + 0.25 * d) + 0.9 * a * a - 0.4 * a * b + 0.1 * b * b,
                3. * (0.25 * c - d) - 0.2 * a * a + 0.2 * a * b + 2.1 * b * b,
            ],
            [3. * (2. * a + 0.25 * b), 3. * (0.25 * a - b)],
            [0., 0.],
        ];
        for (actual, expected) in targets[0]
            .gradient
            .iter()
            .flatten()
            .zip(expected2.iter().flatten())
        {
            assert!((actual - expected).abs() < 1e-13);
        }
        for (actual, expected) in targets[1]
            .gradient
            .iter()
            .flatten()
            .zip(expected3.iter().flatten())
        {
            assert!((actual - expected).abs() < 1e-13);
        }
        assert!(Jet {
            order: usize::MAX,
            forms
        }
        .linearised(&[])
        .is_none());
    }

    /// `from_partials` and its series as solidcore had them before the move, on its `Vec3`, kept
    /// verbatim as the oracle the moved one is pinned to (the jet's forms only: the jet's
    /// methods moved unchanged and read no vectors).
    mod oracle {
        use super::super::Partials;
        use super::super::{Jet, MAX_CONTINUITY};
        use crate::eval::vec::VecExt;
        use crate::Vec3;
        /// `k!` as a float (small k).
        fn factorial(k: usize) -> f64 {
            (1..=k).map(|i| i as f64).product()
        }

        /// The numbers the series below are over: plain floats and [`Dual`]s.
        trait Coefficient: Copy + std::ops::Add<Output = Self> + std::ops::Mul<Output = Self> {
            const ZERO: Self;
            const ONE: Self;
        }

        impl Coefficient for f64 {
            const ZERO: f64 = 0.0;
            const ONE: f64 = 1.0;
        }

        /// The product of two truncated series (coefficients of `σ⁰ … σ^top`).
        fn mul<T: Coefficient>(a: &[T], b: &[T], top: usize) -> Vec<T> {
            let mut out = vec![T::ZERO; top + 1];
            for (i, x) in a.iter().enumerate().take(top + 1) {
                for (j, y) in b.iter().enumerate().take(top + 1 - i) {
                    if let Some(slot) = out.get_mut(i + j) {
                        *slot = *slot + *x * *y;
                    }
                }
            }
            out
        }

        /// A truncated series to the power `e`.
        fn power<T: Coefficient>(a: &[T], e: usize, top: usize) -> Vec<T> {
            let mut one = vec![T::ZERO; top + 1];
            if let Some(c) = one.first_mut() {
                *c = T::ONE;
            }
            (0..e).fold(one, |acc, _| mul(&acc, a, top))
        }
        /// Height jet from the source surface's exact partial derivative data.
        /// This entry point lets record adapters retain their existing evaluator.
        pub(super) fn from_partials(d: &Partials, n: Vec3, w: Vec3, order: usize) -> Option<Jet> {
            const NODES: [f64; MAX_CONTINUITY + 1] = [0.0, 1.0, -1.0, 2.0, -2.0];
            if !(2..=MAX_CONTINUITY).contains(&order) {
                return None;
            }
            let t = n.cross(w);
            let mut forms = [[0.0; MAX_CONTINUITY + 1]; MAX_CONTINUITY - 1];
            // H_m(t + λ w) is a polynomial of degree m in λ: its coefficients are the form's.
            let along: Vec<Vec<f64>> = NODES
                .iter()
                .map(|l| heights(d, n, t + w * *l, order))
                .collect::<Option<_>>()?;
            for m in 2..=order {
                let values: Vec<f64> = along
                    .iter()
                    .take(m + 1)
                    .map(|h| h.get(m).copied().unwrap_or(f64::NAN))
                    .collect();
                let coefficients = polynomial_through(NODES.get(..=m)?, &values)?;
                let slot = forms.get_mut(m - 2)?;
                for (x, c) in slot.iter_mut().zip(coefficients) {
                    *x = c;
                }
            }
            let jet = Jet { order, forms };
            jet.is_finite().then_some(jet)
        }

        /// `H_m(a)` for `m = 0 ..= order` from the partials `d` (`d[i][j] = S^(i,j)`): the curve on
        /// the surface whose foot runs straight along `a` (module docs), its parameter series solved
        /// order by order. `None` where the tangent plane degenerates.
        fn heights(d: &Partials, n: Vec3, a: Vec3, order: usize) -> Option<Vec<f64>> {
            let at = |i: usize, j: usize| d.get(i).and_then(|r| r.get(j)).copied();
            let (su, sv) = (at(1, 0)?, at(0, 1)?);
            let (e, f, g) = (su.dot(su), su.dot(sv), sv.dot(sv));
            let det = e * g - f * f;
            // A pole: one parameter direction collapses against the other (or the two run together).
            if !(e.min(g) > 1e-20 * e.max(g) && det > 1e-12 * e * g) {
                return None;
            }
            // The rates (du, dv) whose image S_u du + S_v dv has tangent-plane part `b`.
            let rates = |b: Vec3| {
                let (bu, bv) = (b.dot(su), b.dot(sv));
                ((g * bu - f * bv) / det, (e * bv - f * bu) / det)
            };
            let tangential = |x: Vec3| x - n * x.dot(n);
            let mut du = vec![0.0; order + 1];
            let mut dv = vec![0.0; order + 1];
            for k in 1..=order {
                // The coefficient of τᵏ with this order's rates still nought, then the rates that make
                // its tangent-plane part `a` (k = 1) or zero.
                let have = composed(d, &du, &dv, order)?.get(k).copied()?;
                let want = if k == 1 { tangential(a) } else { Vec3::ZERO };
                let (x, y) = rates(want - tangential(have));
                *du.get_mut(k)? = x;
                *dv.get_mut(k)? = y;
            }
            let c = composed(d, &du, &dv, order)?;
            Some(
                c.iter()
                    .enumerate()
                    .map(|(k, x)| factorial(k) * n.dot(*x))
                    .collect(),
            )
        }

        /// The Taylor coefficients of `S(u₀ + δu(τ), v₀ + δv(τ)) − S(u₀, v₀)` to order `order`, for the
        /// series `δu`, `δv` (no constant term) and the partials `d`.
        fn composed(d: &Partials, du: &[f64], dv: &[f64], order: usize) -> Option<Vec<Vec3>> {
            let mut out = vec![Vec3::ZERO; order + 1];
            for (i, row) in d.iter().enumerate() {
                for (j, partial) in row.iter().enumerate() {
                    if i + j == 0 || i + j > order {
                        continue;
                    }
                    let term = mul(&power(du, i, order), &power(dv, j, order), order);
                    let scale = 1.0 / (factorial(i) * factorial(j));
                    for (o, x) in out.iter_mut().zip(&term) {
                        *o += *partial * (x * scale);
                    }
                }
            }
            out.iter().all(|p| p.is_finite()).then_some(out)
        }
        /// The coefficients `c₀ … c_m` of the polynomial of degree `m = nodes.len() − 1` through
        /// `(nodes[i], values[i])` (Newton's divided differences, expanded).
        fn polynomial_through(nodes: &[f64], values: &[f64]) -> Option<Vec<f64>> {
            let m = nodes.len();
            if values.len() != m || m == 0 {
                return None;
            }
            let mut dd = values.to_vec();
            for level in 1..m {
                for i in (level..m).rev() {
                    let span = nodes.get(i)? - nodes.get(i - level)?;
                    if span == 0.0 {
                        return None;
                    }
                    *dd.get_mut(i)? = (dd.get(i)? - dd.get(i - 1)?) / span;
                }
            }
            // Horner on the Newton form: p(λ) = dd₀ + (λ − x₀)(dd₁ + (λ − x₁)(…)).
            let mut c = vec![0.0; m];
            for i in (0..m).rev() {
                // c ← c·(λ − x_i) + dd_i.
                let x = *nodes.get(i)?;
                let mut next = vec![0.0; m];
                for (k, ck) in c.iter().enumerate() {
                    if let Some(slot) = next.get_mut(k + 1) {
                        *slot += ck;
                    }
                    if let Some(slot) = next.get_mut(k) {
                        *slot -= ck * x;
                    }
                }
                if let Some(slot) = next.get_mut(0) {
                    *slot += dd.get(i)?;
                }
                c = next;
            }
            c.iter().all(|x| x.is_finite()).then_some(c)
        }
    }

    /// The moved `from_partials` gives the oracle's jets bit for bit, over seeded partials
    /// (regular, nearly degenerate and pole-like tangent planes), frames and orders 1 to 5.
    #[test]
    fn the_moved_from_partials_matches_the_kernel_one_bit_for_bit() {
        let mut seed = 0x51_7cc1_b727_220a_u64;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 11) as f64 / (1u64 << 53) as f64
        };
        let (mut built, mut none) = (0, 0);
        for case in 0..3000 {
            let mut d = [[Vec3::ZERO; MAX_CONTINUITY + 1]; MAX_CONTINUITY + 1];
            for (i, row) in d.iter_mut().enumerate() {
                for (j, p) in row.iter_mut().enumerate() {
                    if i + j <= MAX_CONTINUITY {
                        *p = Vec3::new(next() * 4.0 - 2.0, next() * 4.0 - 2.0, next() * 4.0 - 2.0);
                    }
                }
            }
            match case % 5 {
                // a pole: S_v collapses
                3 => d[0][1] *= 1e-12,
                // S_u and S_v nearly together
                4 => d[0][1] = d[1][0] + Vec3::new(1e-7, 0.0, 0.0),
                _ => {}
            }
            let Some(n) = d[1][0].cross(d[0][1]).normalized() else {
                continue;
            };
            let w = (d[1][0] + d[0][1] * (next() - 0.5))
                .normalized()
                .unwrap_or(d[1][0]);
            let order = 1 + case % 5;
            let moved = from_partials(&d, n, w, order);
            let kernel = oracle::from_partials(&d, n, w, order);
            let bits = |j: Option<Jet>| j.map(|j| (j.order, j.forms.map(|r| r.map(f64::to_bits))));
            assert_eq!(bits(moved), bits(kernel), "case {case}");
            if moved.is_some() {
                built += 1;
            } else {
                none += 1;
            }
        }
        assert!(built > 1000 && none > 300, "{built} built, {none} none");
    }
}
