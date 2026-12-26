//! The range of a sum `c + c1 x1 + c2 x2 + ...` whose inputs each lie between two limits, with what
//! each input adds to either end and a bound on what rounding may have moved.
//!
//! An input named by several terms is one quantity: its coefficients are added first, so
//! `x - x` is 0 and not twice the width of `x`. So is `0.1 x + 0.2 x - 0.3 x`, although its doubles
//! leave 5.6e-17: a sum of coefficients that is no larger than its own rounding counts as 0.

/// One input: a nominal value and its lowest and highest deviation from it (`lower <= upper`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Input {
    /// The value without deviation.
    pub nominal: f64,
    /// The lowest deviation, with its sign.
    pub lower: f64,
    /// The highest deviation, with its sign.
    pub upper: f64,
}

/// One term of the sum: an input's index and its coefficient.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Term {
    /// The index into the inputs.
    pub input: usize,
    /// The factor the input is taken with.
    pub coefficient: f64,
}

/// What one input adds to the sum's range.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Share {
    /// The index into the inputs.
    pub input: usize,
    /// All of its coefficients added up, 0 where they cancel but for rounding. Above 0 the sum is
    /// lowest at the input's lower limit, below 0 at its upper one.
    pub coefficient: f64,
    /// How far `coefficient` may be from the sum of the decimal numbers it was rounded from. 0
    /// where they cancel.
    pub rounding: f64,
    /// How far the input moves the sum from its nominal value to its minimum.
    pub to_min: f64,
    /// How far the input moves the sum from its nominal value to its maximum.
    pub to_max: f64,
}

/// The range of the sum.
#[derive(Clone, Debug, PartialEq)]
pub struct LinearRange {
    /// The sum of the nominal values.
    pub nominal: f64,
    /// The lowest value the sum takes.
    pub min: f64,
    /// The highest value the sum takes.
    pub max: f64,
    /// No end is further than this from the exact one for the decimal numbers the inputs and
    /// coefficients were rounded from.
    pub rounding: f64,
    /// One share an input the terms name, in the order they first name it.
    pub shares: Vec<Share>,
}

/// Factors added up one by one, with a bound on what rounding may have moved.
///
/// With `u = 2^-53`, an addition is off by at most `u` times its result, which adds to what the
/// factors themselves are off by. Adding to 0 is exact.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct FactorSum {
    sum: f64,
    rounding: f64,
}

impl FactorSum {
    /// Adds a factor that is off by at most `rounding`.
    pub(crate) fn add(&mut self, factor: f64, rounding: f64) {
        let exact = self.sum == 0.0;
        self.sum += factor;
        self.rounding += rounding;
        if !exact {
            self.rounding += UNIT * self.sum.abs();
        }
    }

    /// The sum and how far it may be off. A sum that is no larger than that is 0 for all that is
    /// known, and counts as exactly 0: factors that cancel on paper are never left with more. One
    /// that passed a double stays infinite.
    pub(crate) fn total(self) -> (f64, f64) {
        if self.sum.is_finite() && self.sum.abs() <= self.rounding {
            (0.0, 0.0)
        } else {
            (self.sum, self.rounding)
        }
    }
}

/// `2^-53`: a decimal number is stored within this part of itself, and a sum or a product rounds by
/// at most this part of its result.
pub(crate) const UNIT: f64 = 0.5 * f64::EPSILON;

/// The range of `constant` plus the sum of `terms` over `inputs`. `None` when a term names an input there is not,
/// or a number is not finite or grows past a double.
///
/// The bound `rounding`, with `u = 2^-53` and `m` terms: a coefficient, a nominal value and a
/// deviation are each stored within `u` of their decimal; adding up an input's coefficients, the
/// product, and the two sums over at most `m` inputs with their last addition round at most
/// `3 m + 2` more times. So an end is off by at most `(3 m + 5) u` times `W`, the sum of
/// `|c| (|nominal| + |deviation|)` over all terms and of `|constant|`, to first order. The constant
/// is stored within `u` and adds one more addition, so `(3 m + 6) u`. `(2 m + 8) 2^-52 W` is
/// `(4 m + 16) u W`: the `10 u` left over covers inputs that took a few more roundings to make (a
/// unit's factor, a deviation taken from two sizes), the higher orders and `W`'s own rounding. A
/// product too small for a normal double is off by up to `2^-1075` instead, whatever its size; the
/// smallest normal double for each term covers that. Coefficients that count as 0 are off by up to
/// twice their own rounding, `2 m u` of their absolute values, and take no product and no sum.
#[must_use]
pub fn linear_range(constant: f64, inputs: &[Input], terms: &[Term]) -> Option<LinearRange> {
    let mut place: Vec<Option<usize>> = vec![None; inputs.len()];
    let mut shares: Vec<Share> = Vec::new();
    let mut sums: Vec<FactorSum> = Vec::new();
    let mut weight = constant.abs();
    for term in terms {
        let input = inputs.get(term.input)?;
        let deviation = input.lower.abs().max(input.upper.abs());
        weight += term.coefficient.abs() * (input.nominal.abs() + deviation);
        let slot = place.get_mut(term.input)?;
        let at = *slot.get_or_insert(shares.len());
        if at == shares.len() {
            sums.push(FactorSum::default());
            shares.push(Share {
                input: term.input,
                coefficient: 0.0,
                rounding: 0.0,
                to_min: 0.0,
                to_max: 0.0,
            });
        }
        sums.get_mut(at)?
            .add(term.coefficient, UNIT * term.coefficient.abs());
    }

    let (mut nominal, mut to_min, mut to_max) = (constant, 0.0, 0.0);
    for (share, sum) in shares.iter_mut().zip(sums) {
        let input = inputs.get(share.input)?;
        (share.coefficient, share.rounding) = sum.total();
        let c = share.coefficient;
        let (low, high) = if c < 0.0 {
            (input.upper, input.lower)
        } else {
            (input.lower, input.upper)
        };
        // `+ 0.0` turns a negative zero into a plain one.
        share.to_min = c * low + 0.0;
        share.to_max = c * high + 0.0;
        nominal += c * input.nominal;
        to_min += share.to_min;
        to_max += share.to_max;
    }
    let range = LinearRange {
        nominal,
        min: nominal + to_min,
        max: nominal + to_max,
        rounding: (2.0 * terms.len() as f64 + 8.0) * f64::EPSILON * weight
            + terms.len() as f64 * f64::MIN_POSITIVE,
        shares,
    };
    [range.nominal, range.min, range.max, range.rounding]
        .into_iter()
        .all(f64::is_finite)
        .then_some(range)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scatter::SplitMix64;

    fn input(nominal: f64, lower: f64, upper: f64) -> Input {
        Input {
            nominal,
            lower,
            upper,
        }
    }

    fn term(input: usize, coefficient: f64) -> Term {
        Term { input, coefficient }
    }

    /// 20.5 (-0.125, +0.375) less twice 0.125 +-0.0625, exact in binary.
    #[test]
    fn a_range_adds_up_by_hand() {
        let inputs = [input(20.5, -0.125, 0.375), input(0.125, -0.0625, 0.0625)];
        let r = linear_range(0.0, &inputs, &[term(0, 1.0), term(1, -2.0)]).unwrap();
        assert_eq!((r.nominal, r.min, r.max), (20.25, 20.0, 20.75));
        let shares: Vec<_> = r
            .shares
            .iter()
            .map(|s| (s.input, s.coefficient, s.to_min, s.to_max))
            .collect();
        assert_eq!(shares, [(0, 1.0, -0.125, 0.375), (1, -2.0, -0.125, 0.125)]);
    }

    /// A fixed 11 less 10 (-0.125, +0.25): the larger part leaves the lower gap.
    #[test]
    fn a_constant_moves_the_range() {
        let r = linear_range(11.0, &[input(10.0, -0.125, 0.25)], &[term(0, -1.0)]).unwrap();
        assert_eq!((r.nominal, r.min, r.max), (1.0, 0.75, 1.125));
        assert_eq!(
            linear_range(f64::INFINITY, &[input(1.0, 0.0, 0.0)], &[term(0, 1.0)]),
            None
        );
    }

    /// One input in two terms is one quantity, so it cancels itself.
    #[test]
    fn a_repeated_input_is_one_quantity() {
        let inputs = [input(5.0, -1.0, 1.0), input(2.0, -0.5, 0.5)];
        let r = linear_range(0.0, &inputs, &[term(0, 1.0), term(1, 1.0), term(0, -1.0)]).unwrap();
        assert_eq!((r.nominal, r.min, r.max), (2.0, 1.5, 2.5));
        assert_eq!(r.shares.len(), 2);
    }

    /// Added up in doubles, `0.1 + 0.2 - 0.3` is 5.6e-17 or 2.8e-17 by the order, and
    /// `1 + 0.1 - 1 - 0.1` 8.3e-17 or 0. On paper all of them are 0.
    #[test]
    fn coefficients_that_cancel_leave_nothing() {
        let inputs = [input(30.0, -0.3, 0.3), input(2.0, -0.5, 0.5)];
        let of = |coefficients: &[f64]| {
            let own = coefficients.iter().map(|&c| term(0, c));
            let terms: Vec<Term> = own.chain([term(1, 1.0)]).collect();
            linear_range(0.0, &inputs, &terms).unwrap()
        };
        for coefficients in [
            &[0.1, 0.2, -0.3][..],
            &[-0.3, 0.2, 0.1],
            &[0.2, -0.3, 0.1],
            &[1.0, 0.1, -1.0, -0.1],
            &[0.1, 1.0, -0.1, -1.0],
        ] {
            let r = of(coefficients);
            let nothing = Share {
                input: 0,
                coefficient: 0.0,
                rounding: 0.0,
                to_min: 0.0,
                to_max: 0.0,
            };
            assert_eq!(r.shares[0], nothing, "{coefficients:?}");
            assert_eq!((r.nominal, r.min, r.max), (2.0, 1.5, 2.5));
        }
        // Whatever is left on paper stays, down to the last digits a double tells apart.
        for less in [0.999_999, 0.999_999_999_999_999] {
            let share = of(&[1.0, -less]).shares[0];
            assert_eq!(share.coefficient, 1.0 - less);
            assert!(share.to_max == 0.3 * (1.0 - less) && share.rounding < 2.3e-16);
        }
        // One coefficient is itself, however small.
        for one in [1e-300, -5e-324] {
            assert_eq!(of(&[one]).shares[0].coefficient, one);
        }
        // Two that pass a double are infinite, as is their rounding, and do not cancel.
        let small = [input(1e-9, 0.0, 0.0)];
        assert_eq!(
            linear_range(0.0, &small, &[term(0, 1e308), term(0, 1e308)]),
            None
        );
    }

    /// 1e-200 times 1e-124 is above 0 and no double: the bound says that the end may be off.
    #[test]
    fn a_product_that_vanishes_is_within_the_bound() {
        let r = linear_range(0.0, &[input(1e-200, 0.0, 0.0)], &[term(0, 1e-124)]).unwrap();
        assert!(r.min == 0.0 && r.rounding > 0.0, "{r:?}");
    }

    #[test]
    fn what_cannot_be_added_up_is_refused() {
        let inputs = [input(1e308, 0.0, 0.0)];
        assert_eq!(linear_range(0.0, &inputs, &[term(1, 1.0)]), None);
        assert_eq!(linear_range(0.0, &inputs, &[term(0, 10.0)]), None);
        assert_eq!(linear_range(0.0, &inputs, &[term(0, f64::NAN)]), None);
    }

    /// Random decimal chains against the same sums in whole numbers: every end is within the bound,
    /// and the bound is far below any length that matters.
    #[test]
    fn rounding_stays_within_the_bound() {
        let mut rng = SplitMix64::new(36_586);
        let mut draw = |span: i64| (rng.next_u64() % (2 * span as u64 + 1)) as i64 - span;
        for _ in 0..5_000 {
            // Lengths in 1/1000 mm, coefficients in 1/10.
            let whole: Vec<[i64; 3]> = (0..6)
                .map(|_| {
                    let (a, b) = (draw(900), draw(900));
                    [draw(500_000), a.min(b), a.max(b)]
                })
                .collect();
            let inputs: Vec<Input> = whole
                .iter()
                .map(|w| input(w[0] as f64 / 1e3, w[1] as f64 / 1e3, w[2] as f64 / 1e3))
                .collect();
            let picks: Vec<(usize, i64)> = (0..12)
                .map(|_| (draw(1000).unsigned_abs() as usize % 6, draw(30)))
                .collect();
            let terms: Vec<Term> = picks
                .iter()
                .map(|&(i, c)| term(i, c as f64 / 10.0))
                .collect();
            let r = linear_range(0.0, &inputs, &terms).unwrap();
            let (mut low, mut high) = (0_i64, 0_i64);
            for (i, w) in whole.iter().enumerate() {
                let c: i64 = picks.iter().filter(|p| p.0 == i).map(|p| p.1).sum();
                let ends = [c * (w[0] + w[1]), c * (w[0] + w[2])];
                low += ends[0].min(ends[1]);
                high += ends[0].max(ends[1]);
            }
            assert!((r.min - low as f64 / 1e4).abs() <= r.rounding, "{r:?}");
            assert!((r.max - high as f64 / 1e4).abs() <= r.rounding, "{r:?}");
            assert!(r.rounding < 1e-9);
        }
    }
}
