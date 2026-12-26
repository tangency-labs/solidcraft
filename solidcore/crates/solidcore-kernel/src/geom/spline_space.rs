//! Clamped spline operators and deterministic confluent interpolation, moved to
//! [`solidcore_nurbs::spline_space`]. The kernel keeps its types as thin wrappers so that their errors
//! stay the kernel's: each [`Refusal`] becomes the [`NurbsFailure`] of the same name under
//! operation `geom::spline_space`, as before. `Debug` prints the moved type, so it reads as it
//! did. Points ([`Vec3`]) are carried here.
use crate::error::nurbs::NurbsFailure;
use crate::math::Vec3;
use crate::{Result, SolidError};
use solidcore_nurbs::spline_space as moved;

pub use solidcore_nurbs::spline_space::{
    contract, Cond, Linear, Refusal, MAX_END_FACTOR, MAX_SPACE_DIMENSION,
};

/// The operation its failures name.
pub(crate) const OP: &str = "geom::spline_space";

/// The kernel's error for a spline-space refusal.
pub fn error(reason: Refusal) -> SolidError {
    SolidError::nurbs(
        OP,
        match reason {
            Refusal::CurveDefinition => NurbsFailure::CurveDefinition,
            Refusal::Degree => NurbsFailure::Degree,
            Refusal::Index => NurbsFailure::Index,
            Refusal::Input => NurbsFailure::Input,
            Refusal::Knots => NurbsFailure::Knots,
            Refusal::Memory => NurbsFailure::Memory,
            Refusal::Numerical => NurbsFailure::Numerical,
            Refusal::Parameter => NurbsFailure::Parameter,
            Refusal::Singular => NurbsFailure::Singular,
            Refusal::Storage => NurbsFailure::Storage,
        },
    )
}

/// Points carried by the spline space, as its raw components `[x, y, z, 0]`.
impl Linear for Vec3 {
    fn zero() -> Self {
        Vec3::ZERO
    }
    fn plus(self, other: Self) -> Self {
        self + other
    }
    fn times(self, scalar: f64) -> Self {
        self * scalar
    }
    fn to_h(self) -> [f64; 4] {
        [self.x, self.y, self.z, 0.0]
    }
    fn from_h([x, y, z, _]: [f64; 4]) -> Self {
        Vec3::new(x, y, z)
    }
    fn finite(self) -> bool {
        self.x.is_finite() && self.y.is_finite() && self.z.is_finite()
    }
}

/// A clamped B-spline space ([`moved::Space`]).
#[derive(Clone, PartialEq)]
pub struct Space(moved::Space);

impl std::fmt::Debug for Space {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

impl Space {
    /// Validate the bounded clamped knot space.
    pub fn new(degree: usize, knots: Vec<f64>) -> Result<Space> {
        moved::Space::new(degree, knots).map(Space).map_err(error)
    }

    /// Polynomials of `degree` on `[a, b]` (one Bézier piece).
    pub fn polynomial(degree: usize, a: f64, b: f64) -> Result<Space> {
        moved::Space::polynomial(degree, a, b)
            .map(Space)
            .map_err(error)
    }

    /// Splines of `degree` with a simple knot at every interior break.
    pub fn with_breaks(degree: usize, breaks: &[f64]) -> Result<Space> {
        moved::Space::with_breaks(degree, breaks)
            .map(Space)
            .map_err(error)
    }

    /// Polynomial degree.
    pub fn degree(&self) -> usize {
        self.0.degree()
    }

    /// Complete immutable clamped knot vector.
    pub fn knots(&self) -> &[f64] {
        self.0.knots()
    }

    /// The number of basis functions (control points of a spline in the space).
    pub fn count(&self) -> usize {
        self.0.count()
    }

    /// The domain `[a, b]`.
    pub fn domain(&self) -> [f64; 2] {
        self.0.domain()
    }

    /// [`moved::Space::basis`].
    pub fn basis(&self, t: f64, der: usize) -> Result<(usize, Vec<f64>)> {
        self.0.basis(t, der).map_err(error)
    }

    /// [`moved::Space::basis_left`].
    pub fn basis_left(&self, t: f64, der: usize) -> Result<(usize, Vec<f64>)> {
        self.0.basis_left(t, der).map_err(error)
    }

    /// The `der`-th derivative at `t` of the spline with control values `ctrl`.
    pub fn eval<T: Linear>(&self, ctrl: &[T], t: f64, der: usize) -> Result<T> {
        self.0.eval(ctrl, t, der).map_err(error)
    }

    /// Evaluate only local controls through a representation callback, without copying a net.
    pub fn eval_mapped<C>(
        &self,
        ctrl: &[C],
        t: f64,
        der: usize,
        value: impl Fn(&C) -> [f64; 4],
    ) -> Result<[f64; 4]> {
        self.0.eval_mapped(ctrl, t, der, value).map_err(error)
    }

    /// The splines of this space with `breaks` added as simple knots.
    pub fn refined(&self, breaks: &[f64]) -> Result<Space> {
        self.0.refined(breaks).map(Space).map_err(error)
    }
}

/// Interpolation in a space ([`moved::Interpolant`]). It keeps its space as a kernel [`Space`]
/// too, so [`Interpolant::space`] lends one.
#[derive(Clone)]
pub struct Interpolant {
    space: Space,
    operator: moved::Interpolant,
}

impl std::fmt::Debug for Interpolant {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.operator.fmt(f)
    }
}

impl Interpolant {
    fn held(operator: moved::Interpolant) -> Interpolant {
        Interpolant {
            space: Space(operator.space().clone()),
            operator,
        }
    }

    /// Factor a determined confluent interpolation system.
    pub fn new(space: Space, conds: Vec<Cond>) -> Result<Interpolant> {
        moved::Interpolant::new(space.0, conds)
            .map(Interpolant::held)
            .map_err(error)
    }

    /// [`moved::Interpolant::lowest`].
    pub fn lowest(conds: Vec<Cond>, a: f64, b: f64) -> Result<Interpolant> {
        moved::Interpolant::lowest(conds, a, b)
            .map(Interpolant::held)
            .map_err(error)
    }

    /// [`moved::Interpolant::periodic`].
    pub fn periodic(space: Space, nodes: Vec<f64>) -> Result<Interpolant> {
        moved::Interpolant::periodic(space.0, nodes)
            .map(Interpolant::held)
            .map_err(error)
    }

    /// [`moved::Interpolant::complete`].
    pub fn complete(space: Space, breaks: &[f64]) -> Result<Interpolant> {
        moved::Interpolant::complete(space.0, breaks)
            .map(Interpolant::held)
            .map_err(error)
    }

    /// Space retained by the factored interpolation operator.
    pub fn space(&self) -> &Space {
        &self.space
    }

    /// Ordered interpolation conditions.
    pub fn conds(&self) -> &[Cond] {
        self.operator.conds()
    }

    /// The control values of the spline meeting the conditions with `data` (one per condition).
    pub fn fit<T: Linear>(&self, data: &[T]) -> Result<Vec<T>> {
        self.operator.fit(data).map_err(error)
    }
}

/// [`moved::embed`].
pub fn embed<T: Linear>(from: &Space, ctrl: &[T], to: &Space) -> Result<Vec<T>> {
    moved::embed(&from.0, ctrl, &to.0).map_err(error)
}

/// [`moved::tensor_fit`].
pub fn tensor_fit<T: Linear>(
    along: &Interpolant,
    across: &Interpolant,
    f: impl FnMut(usize, usize) -> T,
) -> Result<Vec<Vec<T>>> {
    moved::tensor_fit(&along.operator, &across.operator, f).map_err(error)
}

/// A monotone piecewise cubic Hermite function through increasing data ([`moved::Monotone`]).
#[derive(Clone, PartialEq)]
pub struct Monotone(moved::Monotone);

impl std::fmt::Debug for Monotone {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

impl Monotone {
    /// The monotone cubic through `(x, y)` ([`moved::Monotone::new`]).
    ///
    /// # Errors
    ///
    /// [`NurbsFailure::Input`] or [`NurbsFailure::Numerical`], as there.
    pub fn new(x: Vec<f64>, y: Vec<f64>) -> Result<Monotone> {
        moved::Monotone::new(x, y).map(Monotone).map_err(error)
    }

    /// [`moved::Monotone::with_end_factors`].
    ///
    /// # Errors
    ///
    /// [`NurbsFailure::Input`] or [`NurbsFailure::Numerical`], as there.
    pub fn with_end_factors(x: Vec<f64>, y: Vec<f64>, factors: [f64; 2]) -> Result<Monotone> {
        moved::Monotone::with_end_factors(x, y, factors)
            .map(Monotone)
            .map_err(error)
    }

    /// The value and the first two derivatives at `t` (clamped to the points' range).
    pub fn eval(&self, t: f64) -> [f64; 3] {
        self.0.eval(t)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn standard_nurbs_failures_keep_unsupported_limit_and_invalid_classification() {
        let unsupported = Space::polynomial(usize::MAX, 0., 1.).unwrap_err();
        assert_eq!(unsupported.nurbs_failure(), Some(&NurbsFailure::Degree));
        let limit = Space::with_breaks(1, &vec![0.; MAX_SPACE_DIMENSION + 1]).unwrap_err();
        assert_eq!(limit.nurbs_failure(), Some(&NurbsFailure::Storage));
        let invalid = Space::new(1, vec![0., 0., f64::NAN, 1.]).unwrap_err();
        assert_eq!(invalid.nurbs_failure(), Some(&NurbsFailure::Knots));
        let singular = Interpolant::new(
            Space::polynomial(1, 0., 1.).unwrap(),
            vec![Cond { t: 0.5, der: 0 }; 2],
        )
        .unwrap_err();
        assert_eq!(singular.nurbs_failure(), Some(&NurbsFailure::Singular));
        for error in [unsupported, limit, invalid, singular] {
            assert!(!error.is_defect());
        }
    }
    #[test]
    fn ordered_fill_band_and_dense_solve_the_analytic_tridiagonal_system() {
        use crate::geom::ordered_solve::{Band, Normal};
        // A has diagonal 4 and adjacent entries -1. x_i=i+1 gives
        // b=(2,4,...,14,25) for eight scalar coordinates.
        let rhs = vec![2., 4., 6., 8., 10., 12., 14., 25.];
        let mut left = Band::new(8, 1).unwrap();
        let mut right = Normal::new(8, 1).unwrap();
        let mut dense = Normal::new(8, 7).unwrap();
        for r in 0usize..8 {
            for s in 0usize..8 {
                let value = if r == s {
                    4.
                } else if r.abs_diff(s) == 1 {
                    -1.
                } else {
                    0.
                };
                left.add(r, s, value);
                right.add(r, s, value);
                dense.add(r, s, value);
            }
        }
        for actual in [
            left.solve(rhs.clone()).unwrap(),
            right.solve(rhs.clone()).unwrap(),
            dense.solve(rhs).unwrap(),
        ] {
            for (i, value) in actual.into_iter().enumerate() {
                assert!((value - (i + 1) as f64).abs() < 1e-12);
            }
        }
    }

    #[test]
    fn ordered_fill_schur_elimination_and_cross_patch_promotion_preserve_known_solution() {
        use crate::geom::ordered_solve::Normal;
        // The two interiors meet at shared coordinate 2. Optionally coupling
        // coordinates 1 and 3 promotes both into the dense Schur block.
        for cross in [false, true] {
            let mut matrix =
                Normal::blocks(vec![Some(0), Some(0), None, Some(1), Some(1)]).unwrap();
            for r in 0usize..5 {
                for s in 0usize..5 {
                    let value = if r == s {
                        4.
                    } else if r.abs_diff(s) == 1 {
                        -1.
                    } else if cross && matches!((r, s), (1, 3) | (3, 1)) {
                        0.25
                    } else {
                        0.
                    };
                    matrix.add(r, s, value);
                }
            }
            let rhs = if cross {
                vec![6., -8.75, 1., 12., -7.]
            } else {
                vec![6., -9.5, 1., 12.5, -7.]
            };
            let actual = matrix.solve(rhs).unwrap();
            for (value, want) in actual.into_iter().zip([1., -2., 0.5, 3., -1.]) {
                assert!((value - want).abs() < 1e-12);
            }
        }
        let mut no_shared = Normal::blocks(vec![Some(0), Some(0)]).unwrap();
        no_shared.add(0, 0, 2.);
        no_shared.add(1, 1, 4.);
        for (value, want) in no_shared
            .solve(vec![6., -8.])
            .unwrap()
            .into_iter()
            .zip([3., -2.])
        {
            assert!((value - want).abs() < 1e-12);
        }
    }

    #[test]
    fn ordered_fill_refuses_hostile_dimensions_shapes_and_singular_systems_with_standard_errors() {
        use crate::error::nurbs::LinearSolveFailure as F;
        use crate::geom::ordered_solve::{Band, Normal, MAX_SHARED_UNKNOWNS};
        let check = |error: F, reason: F| {
            let error: SolidError = crate::geom::ordered_solve::error(error);
            assert_eq!(
                error.nurbs_failure(),
                Some(&NurbsFailure::LinearSolve(reason))
            );
            assert!(!error.is_defect());
        };
        check(Band::new(usize::MAX, 0).err().unwrap(), F::TooLarge);
        check(Band::new(1, usize::MAX).err().unwrap(), F::InvalidShape);
        check(
            Normal::blocks(vec![Some(usize::MAX)]).err().unwrap(),
            F::InvalidShape,
        );
        check(
            Band::new(1, 0).unwrap().solve(vec![0.]).unwrap_err(),
            F::FitSingular,
        );
        check(
            Normal::new(2, 1).unwrap().solve(vec![0., 0.]).unwrap_err(),
            F::PatchSingular,
        );
        let mut band = Band::new(1, 0).unwrap();
        band.add(0, 0, 1.);
        check(band.clone().solve(vec![]).unwrap_err(), F::InvalidShape);
        check(band.solve(vec![f64::NAN]).unwrap_err(), F::FitNonFinite);
        let mut dense = Normal::new(1, 1).unwrap();
        dense.add(0, 0, 1.);
        check(dense.solve(vec![f64::NAN]).unwrap_err(), F::PatchNonFinite);
        let mut blocks = Normal::blocks(vec![None]).unwrap();
        blocks.add(usize::MAX, 0, 1.);
        check(blocks.solve(vec![0.]).unwrap_err(), F::InvalidShape);
        let count = MAX_SHARED_UNKNOWNS + 1;
        check(
            Normal::blocks(vec![None; count])
                .unwrap()
                .solve(vec![0.; count])
                .unwrap_err(),
            F::SharedLimit { given: count },
        );
        let mut band = Band::new(1, 0).unwrap();
        band.add(0, 0, 4.);
        band.add(usize::MAX, usize::MAX, 1.);
        assert_eq!(band.solve(vec![4.]).unwrap(), vec![1.]);
    }

    fn close_to(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-10
    }

    /// The end slopes of extreme data and factors (#24168 review). A finite secant of 2^1023
    /// (a rise of 2^508 over 2^-515) times 3 overflows: refused as numerical, through two
    /// points (the slope scaled) and through three (the change of speed), at either end; at
    /// factor 1 the same data still builds. A factor of 2^-55 is in range: through three
    /// points the end slope is that factor times the end secant, at either end, where
    /// `1 + (σ − 1) g` would round `σ − 1` to −1 and give 0.
    #[test]
    fn monotone_end_factors_refuse_an_overflow_and_keep_a_tiny_slope() {
        let numerical = |r: &Result<Monotone>| {
            r.as_ref()
                .is_err_and(|e| matches!(e.nurbs_failure(), Some(NurbsFailure::Numerical)))
        };
        let (w, rise) = (
            crate::math::det::powi(2.0, -515),
            crate::math::det::powi(2.0, 508),
        );
        // the steep secant at the first end, then at the last; through three points the other
        // interval is a unit wide, so the inner slope stays a number
        let cases = [
            (vec![0.0, w], vec![0.0, rise], [[3.0, 1.0], [1.0, 3.0]]),
            (
                vec![0.0, w, 1.0],
                vec![0.0, rise, 2.0 * rise],
                [[3.0, 1.0], [3.0, 3.0]],
            ),
            (
                vec![-1.0, 0.0, w],
                vec![0.0, rise, 2.0 * rise],
                [[1.0, 3.0], [3.0, 3.0]],
            ),
        ];
        for (x, y, scaled) in cases {
            assert!(Monotone::with_end_factors(x.clone(), y.clone(), [1.0, 1.0]).is_ok());
            for factors in scaled {
                let r = Monotone::with_end_factors(x.clone(), y.clone(), factors);
                assert!(numerical(&r), "{factors:?}: {r:?}");
            }
        }
        let tiny = crate::math::det::powi(2.0, -55);
        let (x, y) = (vec![0.0, 0.5, 1.0], vec![0.0, 0.5, 1.0]);
        let first = Monotone::with_end_factors(x.clone(), y.clone(), [tiny, 1.0]).unwrap();
        let last = Monotone::with_end_factors(x, y, [1.0, tiny]).unwrap();
        assert_eq!(first.eval(0.0)[1], tiny);
        assert_eq!(last.eval(1.0)[1], tiny);
    }

    #[test]
    fn monotone_cubic_is_monotone_and_straight_through_two_points() {
        let m = Monotone::new(vec![0.0, 0.3, 0.5, 1.0], vec![0.0, 0.05, 0.9, 1.0]).unwrap();
        let mut last = -1.0;
        for k in 0..=200 {
            let [y, d, _] = m.eval(f64::from(k) / 200.0);
            assert!(y >= last && d >= 0.0, "{k}");
            last = y;
        }
        assert!(close_to(m.eval(0.3)[0], 0.05) && close_to(m.eval(0.5)[0], 0.9));
        let line = Monotone::new(vec![0.0, 1.0], vec![2.0, 4.0]).unwrap();
        assert!(
            close_to(line.eval(0.25)[0], 2.5)
                && close_to(line.eval(0.7)[1], 2.0)
                && close_to(line.eval(0.7)[2], 0.0)
        );
        assert!(Monotone::new(vec![0.0, 0.0], vec![0.0, 1.0]).is_err());
        assert!(Monotone::new(vec![0.0, 1.0], vec![1.0, 0.0]).is_err());
        assert!(Monotone::new(vec![0.0, f64::NAN], vec![0.0, 1.0]).is_err());
        // A width below the smallest normal number: each point is finite and increases, but
        // the secant 1 / 1e-310 overflows. Refused, not a cubic whose value is NaN at its ends.
        let tiny = Monotone::new(vec![0.0, 1e-310], vec![0.0, 1.0]);
        assert!(
            tiny.as_ref()
                .is_err_and(|e| matches!(e.nurbs_failure(), Some(NurbsFailure::Numerical))),
            "{tiny:?}"
        );
    }
}
