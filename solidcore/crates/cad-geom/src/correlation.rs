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

use crate::det;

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

/// A standard deviation times its signed weight, with the rounding of both inputs.
#[derive(Clone, Copy, Debug, Default)]
pub struct WeightedSpread {
    signed: f64,
    rounding: f64,
}

impl WeightedSpread {
    /// The two errors are absolute. Storing the spread and multiplying cost half an
    /// epsilon each, in addition to the errors of the coefficient and an inferred spread.
    #[must_use]
    pub fn new(weight: f64, weight_error: f64, sigma: f64, sigma_error: f64) -> Self {
        let signed = weight * sigma;
        let rounding =
            weight_error * sigma + weight.abs() * sigma_error + f64::EPSILON * signed.abs();
        Self { signed, rounding }
    }

    /// The diagonal term of the variance, for reporting only.
    #[must_use]
    pub fn variance(self) -> f64 {
        self.signed * self.signed
    }

    /// Both cross terms of a pair, with the sign of each weight. Do not recover
    /// the total from these terms: they can cancel to the last digit.
    #[must_use]
    pub fn pair(self, other: Self, rho: f64) -> f64 {
        2.0 * rho * self.signed * other.signed
    }
}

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
        let matrix = correlation_matrix(size, pairs)?;
        // The rounding of the matrix's entries and of the factorization, whose error on entries of
        // at most 1 grows with the size, with room for correlations rounded coarser than that.
        factor(matrix, 64.0 * size as f64 * f64::EPSILON)
    }

    /// How many independent sources of variation there are: the size, less one for each value that
    /// the others fix completely, to rounding: a correlation less than 2e-15 from 1 counts as 1.
    #[must_use]
    pub fn sources(&self) -> usize {
        self.columns.len()
    }

    /// Correlated draws from independent ones: `independent` has one value of mean 0 and standard
    /// deviation 1 for each [source](Self::sources), `out` takes one such value for each member of
    /// the set. Normal draws stay normal; a sum of draws of another kind has the right spread and
    /// correlation, but not that kind's shape. After an error `out` holds nothing of use.
    pub fn correlate(
        &self,
        independent: &[f64],
        out: &mut [f64],
    ) -> Result<(), CorrelationRefused> {
        if independent.len() != self.columns.len()
            || out.len() != self.size
            || !independent.iter().all(|z| z.is_finite())
        {
            return Err(CorrelationRefused::Numbers);
        }
        out.fill(0.0);
        for (column, z) in self.columns.iter().zip(independent) {
            for (value, l) in out.iter_mut().zip(column) {
                *value += l * z;
            }
        }
        if out.iter().all(|value| value.is_finite()) {
            Ok(())
        } else {
            Err(CorrelationRefused::Numbers)
        }
    }

    /// As [`Self::sum_sigma`], treating a cancellation within the input errors as zero.
    /// Each row of the factor has unit length, so the sum of those errors bounds
    /// the error in the whole vector. It cannot tell whether a smaller input vanished.
    pub fn rounded_sum_sigma(&self, inputs: &[WeightedSpread]) -> Result<f64, CorrelationRefused> {
        if inputs.len() != self.size
            || inputs
                .iter()
                .any(|s| !s.rounding.is_finite() || s.rounding < 0.0)
        {
            return Err(CorrelationRefused::Numbers);
        }
        let mut spreads: Vec<_> = inputs.iter().map(|s| s.signed).collect();
        let sigma = self.sum_sigma(&spreads)?;
        if self.sources() == self.size
            || sigma == 0.0
            || sigma > inputs.iter().map(|s| s.rounding).sum()
        {
            return Ok(sigma);
        }

        // Only a singular table with a residual inside the error bound reaches here.
        // In A - B + C, A and B may already cancel on their own. Test the largest
        // weights together first, keeping equal magnitudes together in any draw order.
        let mut active: Vec<_> = inputs
            .iter()
            .enumerate()
            .filter(|(_, s)| s.signed != 0.0)
            .collect();
        if active.len() < 2 {
            return Ok(sigma);
        }
        active.sort_unstable_by(|(_, a), (_, b)| b.signed.abs().total_cmp(&a.signed.abs()));
        let mut remaining = active.as_slice();
        let mut part = vec![0.0; self.size];
        let mut error = 0.0;
        let mut count = 0;
        while let Some((&(index, input), rest)) = remaining.split_first() {
            let Some((_, next)) = rest.first() else { break };
            remaining = rest;
            *part.get_mut(index).ok_or(CorrelationRefused::Numbers)? = input.signed;
            *spreads.get_mut(index).ok_or(CorrelationRefused::Numbers)? = 0.0;
            error += input.rounding;
            count += 1;
            if count < 2
                || next.signed.abs() == input.signed.abs()
                || self.sum_sigma(&part)? > error
            {
                continue;
            }

            // The cancelled weights spend only their own rounding. Project the whole
            // remainder, including its component along the shared source.
            let left = self.sum_sigma(&spreads)?;
            if left == 0.0 || rest.len() == 1 || left > rest.iter().map(|(_, s)| s.rounding).sum() {
                return Ok(left);
            }
            part.fill(0.0);
            error = 0.0;
            count = 0;
        }
        Ok(0.0)
    }

    /// The standard deviation of a weighted sum of the values. `spreads` has each value's weight
    /// times its standard deviation, with the weight's sign: `[0.02, -0.01]` for `A - B`. A sum that
    /// is constant only through correlations other than 0 and ±1 can come out at the size of
    /// rounding, not at 0.
    pub fn sum_sigma(&self, spreads: &[f64]) -> Result<f64, CorrelationRefused> {
        if spreads.len() != self.size || !spreads.iter().all(|s| s.is_finite()) {
            return Err(CorrelationRefused::Numbers);
        }
        // Only spreads near the largest number are scaled, so that no sum of MAX_CORRELATED of them
        // overflows, and by a power of two: any other number would round them, and large ones that
        // cancel would no longer do so.
        let largest = spreads.iter().fold(0.0_f64, |m, s| m.max(s.abs()));
        let room = if largest > f64::MAX / 1024.0 {
            1024.0
        } else {
            1.0
        };
        let mut sigma = 0.0;
        for column in &self.columns {
            let terms = column.iter().zip(spreads).map(|(l, s)| l * (s / room));
            sigma = det::hypot(sigma, exact_sum(terms));
        }
        let sigma = room * sigma;
        if sigma.is_finite() {
            Ok(sigma)
        } else {
            Err(CorrelationRefused::Numbers)
        }
    }
}

/// The sum of `terms`, rounded only at its end: large ones that cancel leave the small ones, in
/// whatever order they come. The parts kept do not overlap (J. R. Shewchuk, "Adaptive Precision
/// Floating-Point Arithmetic and Fast Robust Geometric Predicates", 1997).
fn exact_sum(terms: impl Iterator<Item = f64>) -> f64 {
    let mut parts: Vec<f64> = Vec::new();
    for term in terms {
        let mut sum = term;
        parts.retain_mut(|part| {
            (sum, *part) = det::two_sum(sum, *part);
            *part != 0.0
        });
        parts.push(sum);
    }
    parts.iter().sum()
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

/// The most that rounding leaves of a value whose variation `columns` columns account for. Columns
/// that hold nothing of the value leave its remainder exact and are not counted.
fn own_rounding(columns: u32) -> f64 {
    8.0 * f64::EPSILON * f64::from(columns + 1)
}

/// Factors a correlation matrix, the largest remaining diagonal first, until each one is at most
/// the rounding of the number of columns taken from it.
///
/// A value varies together with another by no more than the variation it has left. While more than
/// `nothing` is left, a matrix that asks for more, by more than `nothing`, is refused. Once no value
/// has more than that left, its entries are of the size of their own rounding, and may contradict
/// each other: each is then taken for the most that is possible.
fn factor(mut rest: Vec<Vec<f64>>, nothing: f64) -> Result<Correlation, CorrelationRefused> {
    let size = rest.len();
    let mut taken = vec![0_u32; size];
    let mut columns = Vec::new();
    // What is left within `nothing`, and what the columns of such remainders take from it.
    let rounded = 2.0 * nothing;
    // A value whose variation is all accounted for has only zeros left in its row and column.
    for _ in 0..size {
        let left: Vec<f64> = rest
            .iter()
            .enumerate()
            .map(|(i, row)| row.get(i).copied().unwrap_or(0.0))
            .collect();
        let mut pivot: Option<(usize, f64)> = None;
        for (i, (&left, count)) in left.iter().zip(&taken).enumerate() {
            if left > own_rounding(*count) && pivot.is_none_or(|(_, most)| left > most) {
                pivot = Some((i, left));
            }
        }
        let Some((k, largest)) = pivot else {
            break;
        };
        let root = largest.sqrt();
        let mut column = rest.get(k).cloned().unwrap_or_default();
        for (i, (entry, &left)) in column.iter_mut().zip(&left).enumerate() {
            let shared = *entry / root;
            let (possible, shared) = if largest > nothing {
                (shared * shared - left <= nothing, shared)
            } else {
                let most = left.max(0.0).sqrt();
                (entry.abs() <= rounded, shared.clamp(-most, most))
            };
            if !possible {
                return Err(CorrelationRefused::Impossible(i));
            }
            *entry = shared;
        }
        for (i, (row, a)) in rest.iter_mut().zip(&column).enumerate() {
            for (j, (entry, b)) in row.iter_mut().zip(&column).enumerate() {
                *entry = if i == k || j == k {
                    0.0
                } else {
                    *entry - a * b
                };
            }
        }
        for (count, l) in taken.iter_mut().zip(&column) {
            *count += u32::from(*l != 0.0);
        }
        columns.push(column);
    }
    // Values with no variation of their own left cannot still vary together.
    for (i, row) in rest.iter().enumerate() {
        if row.iter().any(|entry| entry.abs() > rounded) {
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

    /// A and B cancel. The difference of C and D is smaller than the rounding of
    /// A and B but much larger than its own. Put C first so its factor row is exact.
    #[test]
    fn cancelled_weights_cannot_hide_a_smaller_difference() {
        let pairs = [
            (0, 1, 1.0),
            (0, 2, 0.5),
            (0, 3, 0.5),
            (1, 2, 0.5),
            (1, 3, 0.5),
            (2, 3, 1.0),
        ];
        let group = Correlation::new(4, &pairs).unwrap();
        let weights = [1e-10, -(1e-10 - 1e-18), 0.02, -0.02];
        let inputs = weights.map(|s: f64| WeightedSpread::new(s.signum(), 0.0, s.abs(), 0.0));
        let sigma = group.rounded_sum_sigma(&inputs).unwrap();
        let expected = weights[0] + weights[1];
        assert!(expected > 0.0);
        assert_eq!(sigma, expected);
    }

    /// The first three cancel on paper. Keep a smaller term on the same source,
    /// even if there is another cancelling pair between the two scales.
    #[test]
    fn rounding_is_local_to_the_weights_that_cancel() {
        let pairs: Vec<_> = (0..6)
            .flat_map(|i| (0..i).map(move |j| (i, j, 1.0)))
            .collect();
        let same = Correlation::new(6, &pairs).unwrap();
        let weights = [0.1, 0.2, -0.3, 1e-18, -1e-18, 1e-40];
        let mut inputs = weights.map(|s: f64| WeightedSpread::new(s.signum(), 0.0, s.abs(), 0.0));
        for _ in 0..inputs.len() {
            assert_eq!(same.rounded_sum_sigma(&inputs), Ok(1e-40));
            inputs.rotate_left(1);
        }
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

    /// `A - B` has the spread `sqrt(2 (1 - r))`, however little that is and however many other values
    /// the set has. `1 - r^2` is rounded by 1.1e-16, which is 0.6 % of 2e-14 and 6e-5 of 2e-12.
    #[test]
    fn nearly_equal_values_keep_the_spread_of_their_difference() {
        for (size, r, within) in [(2, 1.0 - 1e-14, 1e-2), (MAX_CORRELATED, 1.0 - 1e-12, 1e-4)] {
            let c = Correlation::new(size, &[(0, 1, r)]).unwrap();
            assert_eq!(c.sources(), size);
            let mut spreads = vec![0.0; size];
            spreads[..2].copy_from_slice(&[1.0, -1.0]);
            let sigma = c.sum_sigma(&spreads).unwrap();
            let exact = (2.0 * (1.0 - r)).sqrt();
            assert!(
                (sigma / exact - 1.0).abs() < within,
                "{sigma:e}, not {exact:e}"
            );
        }
    }

    /// B and C each miss a correlation of 1 with A by 1e-14, so with each other by at most 4e-14 (twice
    /// the angle). 6e-14 contradicts that in the last digits, as rounded correlations do, and is taken
    /// for 4e-14: `B - C` has the spread `sqrt(2 * 4e-14)`. A correlation is rounded by 1.1e-16, which
    /// is 1 % of 1e-14.
    #[test]
    fn a_contradiction_in_the_last_digits_is_rounding() {
        let pairs = [
            (0, 1, 1.0 - 1e-14),
            (0, 2, 1.0 - 1e-14),
            (1, 2, 1.0 - 6e-14),
        ];
        let sigma = Correlation::new(3, &pairs)
            .unwrap()
            .sum_sigma(&[0.0, 1.0, -1.0])
            .unwrap();
        assert!((sigma / 8e-14_f64.sqrt() - 1.0).abs() < 1e-2, "{sigma:e}");
    }

    /// Of values that are the same but for their size, the large ones cancel: the last number of
    /// each case is left, in whatever order they come. `3e200 - 1e200 - 2e200` is 0 in doubles too,
    /// and a sum that passes the largest number on its way does not overflow.
    #[test]
    fn large_spreads_that_cancel_leave_the_small_one() {
        for (mut spreads, left) in [
            (vec![1e200, 1e100, 1.0, -1e200, -1e100], 1.0),
            (vec![3e200, -1e200, -2e200, 1.0], 1.0),
            (vec![f64::MAX, f64::MAX, -f64::MAX], f64::MAX),
        ] {
            let pairs: Vec<_> = (0..spreads.len())
                .flat_map(|i| (0..i).map(move |j| (i, j, 1.0)))
                .collect();
            let same = Correlation::new(spreads.len(), &pairs).unwrap();
            for _ in 0..spreads.len() {
                let sigma = same.sum_sigma(&spreads).unwrap();
                assert!((sigma / left - 1.0).abs() < 1e-15, "{spreads:?}: {sigma}");
                spreads.rotate_left(1);
            }
        }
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
        let one = WeightedSpread::new(1.0, 0.0, 1.0, 0.0);
        let invalid = WeightedSpread::new(1.0, f64::NAN, 1.0, 0.0);
        assert_eq!(c.rounded_sum_sigma(&[one]), Err(No::Numbers));
        assert_eq!(c.rounded_sum_sigma(&[one, invalid]), Err(No::Numbers));
        assert_eq!(c.sum_sigma(&[1.0]), Err(No::Numbers));
        assert_eq!(c.sum_sigma(&[1.0, f64::NAN]), Err(No::Numbers));
        assert_eq!(c.sum_sigma(&[f64::MAX, f64::MAX]), Err(No::Numbers));
        assert_eq!(c.correlate(&[1.0], &mut [0.0; 2]), Err(No::Numbers));
        for z in [f64::NAN, f64::INFINITY] {
            assert_eq!(c.correlate(&[z, 1.0], &mut [0.0; 2]), Err(No::Numbers));
        }
        // The second value would be 0.5 + 0.87 times the largest number.
        let half = Correlation::new(2, &[(0, 1, 0.5)]).unwrap();
        assert_eq!(
            half.correlate(&[f64::MAX; 2], &mut [0.0; 2]),
            Err(No::Numbers)
        );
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
