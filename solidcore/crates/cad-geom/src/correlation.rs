//! Values that vary together: a correlation matrix, checked and factored.
//!
//! Not every set of pairwise correlations can exist: three values cannot all move against each
//! other. A set that can exist gives a positive semidefinite matrix `R = L L^T`. `L` turns
//! independent draws into draws with these correlations, and gives the spread of a weighted sum
//! as a sum of squares, which cancellation cannot turn negative.
//!
//! Perfect correlation makes `R` singular, where the plain Cholesky factorization divides by zero.
//! This one takes the largest remaining diagonal first and stops when nothing remains (N. J.
//! Higham, "Analysis of the Cholesky decomposition of a semi-definite matrix", in Reliable
//! Numerical Computation, 1990), so `L` has one column for each independent source of variation.

/// The most values one matrix may hold.
pub const MAX_CORRELATED: usize = 256;

/// Why a set of correlations, or the numbers given with it, is refused.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CorrelationRefused {
    /// No values, or more than [`MAX_CORRELATED`].
    Size,
    /// A pair names a value that is not there, or one value twice.
    Pair(usize, usize),
    /// A pair is given more than once.
    Repeated(usize, usize),
    /// A pair's correlation is not a number from -1 to 1.
    OutOfRange(usize, usize),
    /// Each pair is possible, but no values can have all these correlations at once. The value
    /// where the contradiction shows is named.
    Impossible(usize),
    /// The list given has not one entry for each value or source, or its result is not finite.
    Numbers,
}

impl std::fmt::Display for CorrelationRefused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Size => write!(f, "correlations need 1 to {MAX_CORRELATED} values"),
            Self::Pair(a, b) => write!(f, "values {a} and {b} are not a pair of this set"),
            Self::Repeated(a, b) => {
                write!(
                    f,
                    "the correlation of values {a} and {b} is given more than once"
                )
            }
            Self::OutOfRange(a, b) => {
                write!(
                    f,
                    "the correlation of values {a} and {b} must be from -1 to 1"
                )
            }
            Self::Impossible(a) => write!(
                f,
                "no values can have all these correlations at once: those of value {a} contradict \
                 the others"
            ),
            Self::Numbers => f.write_str("the numbers do not fit this set of correlations"),
        }
    }
}

impl std::error::Error for CorrelationRefused {}

/// The factor `L` of a correlation matrix `R = L L^T`.
#[derive(Clone, Debug, PartialEq)]
pub struct Correlation {
    size: usize,
    /// The columns of `L`, each with one entry for each value.
    columns: Vec<Vec<f64>>,
}

impl Correlation {
    /// The correlations of `size` values, from `(value, value, correlation)` for each pair that is
    /// correlated; a pair not named is not. The error names values by their place, from 0.
    pub fn new(size: usize, pairs: &[(usize, usize, f64)]) -> Result<Self, CorrelationRefused> {
        if size == 0 || size > MAX_CORRELATED {
            return Err(CorrelationRefused::Size);
        }
        factor(correlation_matrix(size, pairs)?)
    }

    /// How many independent sources of variation there are: the size, less one for each value that
    /// the others fix completely.
    #[must_use]
    pub fn sources(&self) -> usize {
        self.columns.len()
    }

    /// Correlated draws from independent ones: `independent` has one value of mean 0 and standard
    /// deviation 1 for each [source](Self::sources), `out` takes one such value for each member of
    /// the set. Normal draws stay normal; a sum of draws of another kind has the right spread and
    /// correlation, but not that kind's shape.
    pub fn correlate(
        &self,
        independent: &[f64],
        out: &mut [f64],
    ) -> Result<(), CorrelationRefused> {
        if independent.len() != self.columns.len() || out.len() != self.size {
            return Err(CorrelationRefused::Numbers);
        }
        out.fill(0.0);
        for (column, z) in self.columns.iter().zip(independent) {
            for (value, l) in out.iter_mut().zip(column) {
                *value += l * z;
            }
        }
        Ok(())
    }

    /// The standard deviation of a weighted sum of the values. `spreads` has each value's weight
    /// times its standard deviation, with the weight's sign: `[0.02, -0.01]` for `A - B`.
    pub fn sum_sigma(&self, spreads: &[f64]) -> Result<f64, CorrelationRefused> {
        if spreads.len() != self.size || !spreads.iter().all(|s| s.is_finite()) {
            return Err(CorrelationRefused::Numbers);
        }
        // Scaled by the largest, so no square overflows or vanishes.
        let largest = spreads.iter().fold(0.0_f64, |m, s| m.max(s.abs()));
        if largest == 0.0 {
            return Ok(0.0);
        }
        let mut variance = 0.0;
        for column in &self.columns {
            let part: f64 = column
                .iter()
                .zip(spreads)
                .map(|(l, s)| l * (s / largest))
                .sum();
            variance += part * part;
        }
        let sigma = largest * variance.sqrt();
        if sigma.is_finite() {
            Ok(sigma)
        } else {
            Err(CorrelationRefused::Numbers)
        }
    }

    /// Each value's share of the variance of a weighted sum, `spreads` as for
    /// [`sum_sigma`](Self::sum_sigma). What two values add together is split evenly between them, so
    /// the shares add up to 1, and one that mostly cancels others is below 0. All 0 when nothing
    /// varies, or when all of it cancels but for rounding.
    pub fn sum_shares(&self, spreads: &[f64]) -> Result<Vec<f64>, CorrelationRefused> {
        let sigma = self.sum_sigma(spreads)?;
        let mut shares = vec![0.0; self.size];
        let largest = spreads.iter().fold(0.0_f64, |m, s| m.max(s.abs()));
        if sigma <= largest * nothing(self.size).sqrt() {
            return Ok(shares);
        }
        for column in &self.columns {
            let part: f64 = column
                .iter()
                .zip(spreads)
                .map(|(l, s)| l * (s / sigma))
                .sum();
            for ((share, l), s) in shares.iter_mut().zip(column).zip(spreads) {
                *share += l * (s / sigma) * part;
            }
        }
        if shares.iter().all(|s| s.is_finite()) {
            Ok(shares)
        } else {
            Err(CorrelationRefused::Numbers)
        }
    }
}

/// The full symmetric matrix of the pairs, by rows.
fn correlation_matrix(
    size: usize,
    pairs: &[(usize, usize, f64)],
) -> Result<Vec<Vec<f64>>, CorrelationRefused> {
    let mut given: Vec<Vec<Option<f64>>> = vec![vec![None; size]; size];
    for &(a, b, r) in pairs {
        if a == b || a >= size || b >= size {
            return Err(CorrelationRefused::Pair(a, b));
        }
        if !(-1.0..=1.0).contains(&r) {
            return Err(CorrelationRefused::OutOfRange(a, b));
        }
        for (row, column) in [(a, b), (b, a)] {
            let Some(entry) = given.get_mut(row).and_then(|row| row.get_mut(column)) else {
                return Err(CorrelationRefused::Pair(a, b));
            };
            if entry.replace(r).is_some() {
                return Err(CorrelationRefused::Repeated(a, b));
            }
        }
    }
    let entry = |i: usize, j: usize, r: Option<f64>| if i == j { 1.0 } else { r.unwrap_or(0.0) };
    Ok(given
        .into_iter()
        .enumerate()
        .map(|(i, row)| {
            row.into_iter()
                .enumerate()
                .map(|(j, r)| entry(i, j, r))
                .collect()
        })
        .collect())
}

/// The rounding of a matrix's entries and of its factorization, whose error on entries of at most 1
/// grows with the size. A remainder this small is nothing.
fn nothing(size: usize) -> f64 {
    64.0 * size as f64 * f64::EPSILON
}

/// Factors a correlation matrix, the largest remaining diagonal first.
fn factor(mut rest: Vec<Vec<f64>>) -> Result<Correlation, CorrelationRefused> {
    let size = rest.len();
    let nothing = nothing(size);
    let mut columns = Vec::new();
    // A value whose variation is all accounted for has only zeros left in its row and column.
    for _ in 0..size {
        let mut pivot = (0, 0.0);
        for (i, row) in rest.iter().enumerate() {
            let left = row.get(i).copied().unwrap_or(0.0);
            if left < -nothing {
                return Err(CorrelationRefused::Impossible(i));
            }
            if left > pivot.1 {
                pivot = (i, left);
            }
        }
        let (k, largest) = pivot;
        if largest <= nothing {
            break;
        }
        let root = largest.sqrt();
        let column: Vec<f64> = rest
            .get(k)
            .into_iter()
            .flatten()
            .map(|entry| entry / root)
            .collect();
        for (i, (row, a)) in rest.iter_mut().zip(&column).enumerate() {
            for (j, (entry, b)) in row.iter_mut().zip(&column).enumerate() {
                *entry = if i == k || j == k {
                    0.0
                } else {
                    *entry - a * b
                };
            }
        }
        columns.push(column);
    }
    // Values with no variation of their own left cannot still vary together.
    for (i, row) in rest.iter().enumerate() {
        if row.iter().any(|entry| entry.abs() > nothing) {
            return Err(CorrelationRefused::Impossible(i));
        }
    }
    Ok(Correlation { size, columns })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::process_spread::{Draws, ProcessKind};

    /// `L L^T`.
    fn product(c: &Correlation, i: usize, j: usize) -> f64 {
        c.columns.iter().map(|column| column[i] * column[j]).sum()
    }

    /// `A - B`: `sqrt(0.02^2 + 0.01^2 - 2 r 0.02 0.01)` is `sqrt(5e-4)` at 0 and `sqrt(3e-4)` at 0.5.
    #[test]
    fn a_shared_cause_narrows_a_difference() {
        let sigma = |r| {
            Correlation::new(2, &[(0, 1, r)])
                .unwrap()
                .sum_sigma(&[0.02, -0.01])
        };
        assert!((sigma(0.0).unwrap() - 0.022_360_679_774_997_9).abs() < 1e-15);
        assert!((sigma(0.5).unwrap() - 0.017_320_508_075_688_77).abs() < 1e-15);
        assert_eq!(
            Correlation::new(2, &[]).unwrap().sum_sigma(&[0.02, -0.01]),
            sigma(0.0)
        );
    }

    /// Each pair of -0.9 is possible, but the sum of three such values would have the variance
    /// `3 + 6 * -0.9 = -2.4`. At -0.5 it is exactly 0, the most three values can oppose each other.
    #[test]
    fn three_values_cannot_all_oppose_each_other() {
        let all = |r| Correlation::new(3, &[(0, 1, r), (0, 2, r), (1, 2, r)]);
        assert!(matches!(all(-0.9), Err(CorrelationRefused::Impossible(_))));
        assert!(matches!(
            all(-0.500_001),
            Err(CorrelationRefused::Impossible(_))
        ));
        let limit = all(-0.5).unwrap();
        assert_eq!(limit.sources(), 2);
        assert!(limit.sum_sigma(&[1.0; 3]).unwrap() < 1e-7);
        assert_eq!(limit.sum_shares(&[1.0; 3]), Ok(vec![0.0; 3]));
    }

    /// `A - B` at 0.5 has the variance `4e-4 + 1e-4 - 2e-4 = 3e-4`. A adds `4e-4 - 1e-4` of it, all,
    /// and B `1e-4 - 1e-4`, nothing. At 0.8 it is `1.8e-4`: A adds 2.4e-4 and B takes 0.6e-4 back.
    #[test]
    fn shares_split_what_two_values_add_together() {
        let shares = |r| {
            Correlation::new(2, &[(0, 1, r)])
                .unwrap()
                .sum_shares(&[0.02, -0.01])
                .unwrap()
        };
        for (r, want) in [
            (0.0, [0.8, 0.2]),
            (0.5, [1.0, 0.0]),
            (0.8, [4.0 / 3.0, -1.0 / 3.0]),
        ] {
            let got = shares(r);
            assert!(
                got.iter().zip(want).all(|(g, w)| (g - w).abs() < 1e-14),
                "{r}: {got:?}"
            );
        }
        let same = Correlation::new(2, &[(0, 1, 1.0)]).unwrap();
        assert_eq!(same.sum_shares(&[0.02, -0.02]), Ok(vec![0.0; 2]));
        assert_eq!(same.sum_shares(&[1.0]), Err(CorrelationRefused::Numbers));
    }

    #[test]
    fn perfectly_correlated_values_are_one_source() {
        let same = Correlation::new(2, &[(0, 1, 1.0)]).unwrap();
        assert_eq!(same.sources(), 1);
        assert_eq!(same.sum_sigma(&[0.02, -0.02]), Ok(0.0));
        assert!((same.sum_sigma(&[0.02, 0.01]).unwrap() - 0.03).abs() < 1e-15);
        let opposite = Correlation::new(2, &[(0, 1, -1.0)]).unwrap();
        let mut pair = [0.0; 2];
        opposite.correlate(&[1.5], &mut pair).unwrap();
        assert_eq!(pair, [1.5, -1.5]);
        // A and B are the same, so C cannot follow one and not the other.
        let split = Correlation::new(3, &[(0, 1, 1.0), (0, 2, 0.5)]);
        assert!(matches!(split, Err(CorrelationRefused::Impossible(_))));
    }

    /// Correlations made from known directions are possible by construction, whatever their
    /// rounding: 40 values from 5 sources, `R_ij = u_i . u_j`. The factor gives them back.
    #[test]
    fn a_large_singular_set_is_factored() {
        let draws = Draws::new(11);
        let rows: Vec<Vec<f64>> = (0..40)
            .map(|i| {
                let row: Vec<f64> = (0..5)
                    .map(|j| draws.draw(ProcessKind::Normal, j, i))
                    .collect();
                let length = row.iter().map(|x| x * x).sum::<f64>().sqrt();
                row.iter().map(|x| x / length).collect()
            })
            .collect();
        let dot = |i: usize, j: usize| rows[i].iter().zip(&rows[j]).map(|(a, b)| a * b).sum();
        let mut pairs: Vec<(usize, usize, f64)> = Vec::new();
        for i in 0..40 {
            pairs.extend((0..i).map(|j| (i, j, dot(i, j))));
        }
        let c = Correlation::new(40, &pairs).unwrap();
        assert_eq!(c.sources(), 5);
        for &(i, j, r) in &pairs {
            assert!((product(&c, i, j) - r).abs() < 1e-12);
        }
        assert!((0..40).all(|i| (product(&c, i, i) - 1.0).abs() < 1e-12));
    }

    /// Over `n` draws a correlation `r` shows within five standard errors, `(1 - r^2) / sqrt n`
    /// each for normal values; the bound uses the larger `sqrt((1 + r^2) / n)` of the raw product.
    #[test]
    fn correlated_draws_show_their_correlation() {
        let (n, r) = (100_000, -0.8);
        let c = Correlation::new(2, &[(0, 1, r)]).unwrap();
        let draws = Draws::new(5);
        let mut sum = 0.0;
        for trial in 0..n {
            let z = [0, 1].map(|column| draws.draw(ProcessKind::Normal, column, trial));
            let mut pair = [0.0; 2];
            c.correlate(&z, &mut pair).unwrap();
            sum += pair[0] * pair[1];
        }
        let shown = sum / n as f64;
        assert!(
            (shown - r).abs() < 5.0 * ((1.0 + r * r) / n as f64).sqrt(),
            "{shown}"
        );
    }

    #[test]
    fn numbers_that_are_no_correlations_are_refused() {
        use CorrelationRefused as No;
        assert_eq!(Correlation::new(0, &[]), Err(No::Size));
        assert_eq!(Correlation::new(usize::MAX, &[]), Err(No::Size));
        assert_eq!(Correlation::new(2, &[(0, 2, 0.1)]), Err(No::Pair(0, 2)));
        assert_eq!(Correlation::new(2, &[(1, 1, 1.0)]), Err(No::Pair(1, 1)));
        assert_eq!(
            Correlation::new(2, &[(0, 1, 0.1), (1, 0, 0.1)]),
            Err(No::Repeated(1, 0))
        );
        for r in [f64::NAN, f64::INFINITY, 1.000_001, -2.0] {
            assert_eq!(Correlation::new(2, &[(0, 1, r)]), Err(No::OutOfRange(0, 1)));
        }
        let c = Correlation::new(2, &[]).unwrap();
        assert_eq!(c.sum_sigma(&[1.0]), Err(No::Numbers));
        assert_eq!(c.sum_sigma(&[1.0, f64::NAN]), Err(No::Numbers));
        assert_eq!(c.sum_sigma(&[f64::MAX, f64::MAX]), Err(No::Numbers));
        assert_eq!(c.correlate(&[1.0], &mut [0.0; 2]), Err(No::Numbers));
        assert!(
            c.sum_sigma(&[3e200, 4e200])
                .is_ok_and(|s| (s / 5e200 - 1.0).abs() < 1e-15)
        );
        assert_eq!(
            Correlation::new(MAX_CORRELATED, &[]).unwrap().sources(),
            MAX_CORRELATED
        );
    }
}
