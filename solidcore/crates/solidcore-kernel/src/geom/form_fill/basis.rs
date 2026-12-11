//! Fixed tensor weights and one-sided rational derivative rows for guided fitting, moved to
//! [`solidcore_nurbs::form_fill::basis`]; the kernel's [`TensorBasis`] wraps it in its vectors.
use super::error;
use crate::{Result, Vec3};
use solidcore_nurbs::form_fill::basis as moved;

/// The U index, V index and scalar coefficient of a tensor derivative row.
pub use solidcore_nurbs::form_fill::basis::Term;

/// Validated immutable basis shared by a guided patch's repeated coordinate solves.
#[derive(Clone)]
pub struct TensorBasis(moved::TensorBasis);

impl std::fmt::Debug for TensorBasis {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

impl TensorBasis {
    /// Own bounded clamped axes and positive weights once, independently of coordinates.
    pub fn new(degree: [usize; 2], knots: [Vec<f64>; 2], weights: Vec<f64>) -> Result<Self> {
        moved::TensorBasis::new(degree, knots, weights)
            .map(Self)
            .map_err(error)
    }
    /// The fixed weights, U varying fastest.
    pub fn weights(&self) -> &[f64] {
        self.0.weights()
    }
    /// One fixed weight at its stable local coefficient identity.
    pub fn weight(&self, i: usize, j: usize) -> Option<f64> {
        self.0.weight(i, j)
    }
    /// Tensor derivative row, with exact one-sided knot ownership and total order at most five.
    pub fn row(&self, uv: [f64; 2], orders: [usize; 2], left: [bool; 2]) -> Result<Vec<Term>> {
        self.0.row(uv, orders, left).map_err(error)
    }
    /// Apply an exact row to mutable Cartesian solve coordinates, without copying their net.
    pub fn apply<C>(&self, points: &[C], row: &[Term], point: impl Fn(&C) -> Vec3) -> Result<Vec3> {
        self.0
            .apply(points, row, |c| point(c).to_array())
            .map(|[x, y, z]| Vec3::new(x, y, z))
            .map_err(error)
    }
    /// Normal using the guided fitter's existing 1e-9 differential cutoff.
    pub fn normal<C>(
        &self,
        points: &[C],
        uv: [f64; 2],
        point: impl Fn(&C) -> Vec3,
    ) -> Option<Vec3> {
        self.0
            .normal(points, uv, |c| point(c).to_array())
            .map(|[x, y, z]| Vec3::new(x, y, z))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rational() -> TensorBasis {
        TensorBasis::new(
            [1, 1],
            [vec![0., 0., 1., 1.], vec![0., 0., 1., 1.]],
            vec![1., 2., 1., 2.],
        )
        .unwrap()
    }
    #[test]
    fn rational_tensor_rows_match_closed_form_through_guided_fifth_order() {
        let basis = rational();
        let points = [Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::new(1., 1., 0.)];
        for u in [0., 0.125, 0.5, 0.875, 1.] {
            for v in [0., 0.3, 1.] {
                let row = basis.row([u, v], [0, 0], [false; 2]).unwrap();
                let point = basis.apply(&points, &row, |p| *p).unwrap();
                assert!((point.x - 2. * u / (1. + u)).abs() < 1e-14);
                assert!((point.y - v).abs() < 1e-14);
                assert!((row.iter().map(|&(_, _, c)| c).sum::<f64>() - 1.).abs() < 1e-14);
                let mut factorial = 1.;
                for order in 1..=5 {
                    factorial *= order as f64;
                    let row = basis.row([u, v], [order, 0], [false; 2]).unwrap();
                    let actual = basis.apply(&points, &row, |p| *p).unwrap();
                    let expected =
                        2. * if order % 2 == 1 {
                            factorial
                        } else {
                            -factorial
                        } / crate::math::det::powi(1. + u, order as i32 + 1);
                    assert!(
                        (actual.x - expected).abs() < 1e-11,
                        "u={u},v={v},order={order}: {} != {expected}",
                        actual.x
                    );
                    assert!(actual.y.abs() < 1e-11);
                    assert!(row.iter().map(|&(_, _, c)| c).sum::<f64>().abs() < 1e-11);
                }
                let mixed = basis
                    .apply(
                        &points,
                        &basis.row([u, v], [2, 1], [false; 2]).unwrap(),
                        |p| *p,
                    )
                    .unwrap();
                assert!(mixed.length() < 1e-12);
                assert!(
                    basis
                        .normal(&points, [u, v], |p| *p)
                        .unwrap()
                        .distance(Vec3::Z)
                        < 1e-12
                );
            }
        }
    }

    #[test]
    fn one_sided_rows_preserve_c0_knot_ownership_and_mutable_coordinate_updates() {
        let basis = TensorBasis::new(
            [1, 1],
            [vec![0., 0., 0.5, 1., 1.], vec![0., 0., 1., 1.]],
            vec![1.; 6],
        )
        .unwrap();
        let mut points = [
            Vec3::ZERO,
            Vec3::X,
            Vec3::X * 3.,
            Vec3::Y,
            Vec3::new(1., 1., 0.),
            Vec3::new(3., 1., 0.),
        ];
        let left = basis.row([0.5, 0.3], [1, 0], [true, false]).unwrap();
        let right = basis.row([0.5, 0.3], [1, 0], [false; 2]).unwrap();
        assert!(
            basis
                .apply(&points, &left, |p| *p)
                .unwrap()
                .distance(Vec3::X * 2.)
                < 1e-14
        );
        assert!(
            basis
                .apply(&points, &right, |p| *p)
                .unwrap()
                .distance(Vec3::X * 4.)
                < 1e-14
        );
        let saved = basis.weights().to_vec();
        for point in &mut points {
            *point += Vec3::new(7., 8., 9.);
        }
        assert!(
            basis
                .apply(&points, &right, |p| *p)
                .unwrap()
                .distance(Vec3::X * 4.)
                < 1e-12
        );
        assert_eq!(basis.weights(), saved);
        assert!(basis.row([0.5, 0.3], [usize::MAX, 0], [false; 2]).is_err());
        assert!(basis.row([f64::NAN, 0.3], [0, 0], [false; 2]).is_err());
        assert!(basis
            .apply(&points, &[(usize::MAX, 0, 1.)], |p| *p)
            .is_err());
        assert!(TensorBasis::new([usize::MAX, 1], [vec![], vec![]], vec![]).is_err());
        assert!(TensorBasis::new(
            [1, 1],
            [vec![0., 0., 1., 1.], vec![0., 0., 1., 1.]],
            vec![1., 0., 1., 1.]
        )
        .is_err());
    }

    /// `apply` and `normal` as solidcore had them before the move, on its `Vec3`, kept verbatim
    /// (over the moved `row`, unchanged) as the oracle the moved ones are pinned to.
    mod oracle {
        use super::super::TensorBasis as Wrapped;
        use super::super::Term;
        use crate::eval::vec::VecExt as _;
        use crate::{Result, SolidError, Vec3};
        pub(super) struct TensorBasis<'a> {
            pub(super) basis: &'a Wrapped,
            pub(super) counts: [usize; 2],
            pub(super) weights: Vec<f64>,
        }
        fn bad(reason: &'static str) -> SolidError {
            SolidError::InvalidInput {
                operation: "geom::form_fill::basis",
                reason,
            }
        }
        impl TensorBasis<'_> {
            fn row(&self, uv: [f64; 2], orders: [usize; 2], left: [bool; 2]) -> Result<Vec<Term>> {
                self.basis.row(uv, orders, left)
            }
            /// Apply an exact row to mutable Cartesian solve coordinates, without copying their net.
            pub fn apply<C>(
                &self,
                points: &[C],
                row: &[Term],
                point: impl Fn(&C) -> Vec3,
            ) -> Result<Vec3> {
                if points.len() != self.weights.len() || row.len() > 17 * 17 {
                    return Err(bad("tensor row or net dimensions"));
                }
                let mut sum = Vec3::ZERO;
                for &(i, j, c) in row {
                    if i >= self.counts[0] || j >= self.counts[1] || !c.is_finite() {
                        return Err(bad("invalid tensor row identity"));
                    }
                    let p = point(
                        points
                            .get(j * self.counts[0] + i)
                            .ok_or_else(|| bad("missing tensor row control"))?,
                    );
                    sum += p * c;
                }
                sum.to_array()
                    .into_iter()
                    .all(f64::is_finite)
                    .then_some(sum)
                    .ok_or_else(|| bad("nonfinite tensor row application"))
            }
            /// Normal using the guided fitter's existing 1e-9 differential cutoff.
            pub fn normal<C>(
                &self,
                points: &[C],
                uv: [f64; 2],
                point: impl Fn(&C) -> Vec3,
            ) -> Option<Vec3> {
                let du = self
                    .apply(points, &self.row(uv, [1, 0], [false; 2]).ok()?, &point)
                    .ok()?;
                let dv = self
                    .apply(points, &self.row(uv, [0, 1], [false; 2]).ok()?, &point)
                    .ok()?;
                du.cross(dv).normalized()
            }
        }
    }

    /// The moved `apply` and `normal` give the oracle's bits: rows of every order up to five at
    /// seeded parameters (one-sided at knots too) over seeded rational and polynomial nets of
    /// degrees 1 to 3, the sums and normals compared coordinate by coordinate.
    #[test]
    fn the_moved_apply_and_normal_match_the_kernel_ones_bit_for_bit() {
        let mut seed = 0x2545_f491_4f6c_dd1d_u64;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 11) as f64 / (1u64 << 53) as f64
        };
        let mut compared = 0;
        for case in 0..300 {
            let degree = [1 + (next() * 3.0) as usize, 1 + (next() * 3.0) as usize];
            let knots = degree.map(|p| {
                let mut k: Vec<f64> = std::iter::repeat_n(0.0, p + 1).collect();
                if case % 2 == 0 {
                    k.push(0.5);
                }
                k.extend(std::iter::repeat_n(1.0, p + 1));
                k
            });
            let counts = [
                knots[0].len() - degree[0] - 1,
                knots[1].len() - degree[1] - 1,
            ];
            let n = counts[0] * counts[1];
            let weights: Vec<f64> = (0..n)
                .map(|_| {
                    if case % 3 == 0 {
                        1.0
                    } else {
                        0.25 + 3.75 * next()
                    }
                })
                .collect();
            let basis = TensorBasis::new(degree, knots, weights.clone()).unwrap();
            let points: Vec<Vec3> = (0..n)
                .map(|_| {
                    Vec3::new(
                        next() * 20.0 - 10.0,
                        next() * 20.0 - 10.0,
                        next() * 20.0 - 10.0,
                    )
                })
                .collect();
            let old = oracle::TensorBasis {
                basis: &basis,
                counts,
                weights,
            };
            for _ in 0..8 {
                let uv = [next(), next()].map(|t| if next() < 0.2 { 0.5 } else { t });
                let left = [next() < 0.5, next() < 0.5];
                for du in 0..=3 {
                    for dv in 0..=(5 - du).min(2) {
                        let Ok(row) = basis.row(uv, [du, dv], left) else {
                            continue;
                        };
                        let moved = basis.apply(&points, &row, |p| *p).map(Vec3::to_array);
                        let kernel = old.apply(&points, &row, |p| *p).map(Vec3::to_array);
                        assert_eq!(
                            moved.map(|p| p.map(f64::to_bits)).ok(),
                            kernel.map(|p| p.map(f64::to_bits)).ok(),
                            "case {case} {uv:?} {du} {dv}"
                        );
                        compared += 1;
                    }
                }
                let moved = basis.normal(&points, uv, |p| *p).map(Vec3::to_array);
                let kernel = old.normal(&points, uv, |p| *p).map(Vec3::to_array);
                assert_eq!(
                    moved.map(|p| p.map(f64::to_bits)),
                    kernel.map(|p| p.map(f64::to_bits)),
                    "case {case} normal {uv:?}"
                );
            }
        }
        assert!(compared > 10_000, "{compared}");
    }
}
