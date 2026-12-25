//! What rounding may have moved where parts are as their processes make them and not at their limits.

use super::Closing;

/// How far a closing dimension may be from the exact one, for the decimals typed in, the random values
/// and the own standard deviations as they are.
///
/// [`Closing::rounding`] covers what grows with the fixed length and with the nominal sizes and limits,
/// and no process: a mean may be far from both. This adds what grows with the sizes that are made. With
/// `u = 2^-53`, to first order, take a size that `j` additions make of numbers that come to `a` in absolute
/// values, and a sensitivity of `s` that is off by at most `r`:
///
/// - Each of these numbers is off by at most `4 u` of itself: a mean or an end by 2, an own part by 1, a
///   drift by 2 and what a shared effect adds by 4, its `std_dev` and `factor` as stored and two products.
///   A mean, an end and a drift are off by up to `6 u` times the nominal size and the limit besides.
/// - The additions add `j u a`.
/// - The product with `s` and the sums over `n` variables add `(1 + n) u |s| a`, and `r` adds `r a`.
///
/// So each variable adds at most `(r + (n + j + 5) u |s|) a`. For `m` terms `Closing::rounding` is
/// `(4 m + 16) u` times the nominal sizes, limits and fixed length. That leaves room for the `6 u`, also in
/// a prediction, which adds the sizes to the nominal sum, again over `n` variables, and then the drift: at
/// most `(3 m + 9) u` in all. An equation that is not a sum is taken as straight near nominal, by its
/// sensitivities.
pub(super) struct Rounding {
    closing: f64,
    /// Each variable that moves the dimension, with how much it adds for each mm of `a`.
    sizes: Vec<(usize, f64)>,
}

impl Rounding {
    /// `additions` says how many additions make a variable's size.
    pub fn of(closing: &Closing, additions: impl Fn(usize) -> usize) -> Self {
        let moving = || closing.influences.iter().filter(|i| i.sensitivity != 0.0);
        let count = moving().count();
        let sizes = moving().map(|i| {
            let roundings = (count + additions(i.variable) + 5) as f64;
            (i.variable, i.sensitivity_rounding + roundings * 0.5 * f64::EPSILON * i.sensitivity.abs())
        });
        Self { closing: closing.rounding, sizes: sizes.collect() }
    }

    /// The bound for sizes made of `addends`: the absolute values of the numbers of each variable's size
    /// added up. It stays finite where these pass a double.
    pub fn at(&self, addends: &[f64]) -> f64 {
        self.sizes.iter().filter_map(|(variable, by)| Some(by * addends.get(*variable)?.min(f64::MAX))).fold(self.closing, |sum, by| sum + by)
    }
}
