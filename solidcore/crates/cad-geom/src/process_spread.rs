//! How a process spreads a dimension inside its tolerance, and repeatable random draws from it.
//!
//! A draw is a pure function of the seed, the column (which dimension) and the trial, so a
//! simulation gives the same values however its trials are split into batches or shared between
//! workers. Each column is a `SplitMix64` sequence (G. L. Steele, D. Lea and C. H. Flood, "Fast
//! splittable pseudorandom number generators", OOPSLA 2014), which can start at any trial because
//! its state only counts up. Not for secrets.

use crate::det;

/// The step between two states of a `SplitMix64` sequence.
pub(crate) const GOLDEN: u64 = 0x9E37_79B9_7F4A_7C15;

/// The shape of a process's spread, symmetric about the middle of the tolerance.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProcessKind {
    /// A normal distribution: a process in control. It has no hard limits.
    Normal,
    /// Every value in the tolerance is equally likely, and none is outside it.
    Uniform,
    /// Most likely in the middle and falling in a straight line to nothing at the limits.
    Triangular,
}

impl ProcessKind {
    /// The standard deviation of a process whose tolerance reaches `half_width` to each side.
    /// `sigma_level` is how many standard deviations a normal process fits in the half width; the
    /// other kinds end at the limits and don't read it. `None` for a half width that is negative or
    /// not finite, or a normal process's level that is not positive and finite.
    #[must_use]
    pub fn sigma(self, half_width: f64, sigma_level: f64) -> Option<f64> {
        if !half_width.is_finite() || half_width < 0.0 {
            return None;
        }
        let sigma = match self {
            Self::Normal if sigma_level.is_finite() && sigma_level > 0.0 => {
                half_width / sigma_level
            }
            Self::Normal => return None,
            Self::Uniform | Self::Triangular => half_width / self.reach(),
        };
        sigma.is_finite().then_some(sigma)
    }

    /// How many standard deviations the limits are from the middle, for the kinds that have
    /// limits: the variance over a half width of 1 is 1/3 (uniform) and 1/6 (triangular).
    fn reach(self) -> f64 {
        match self {
            Self::Normal => f64::INFINITY,
            Self::Uniform => 3.0_f64.sqrt(),
            Self::Triangular => 6.0_f64.sqrt(),
        }
    }

    /// The value of this kind, with mean 0 and standard deviation 1, that two random numbers in
    /// (0, 1) give. The normal one is Box and Muller's ("A note on the generation of random normal
    /// deviates", Annals of Mathematical Statistics 29, 1958).
    fn standard(self, [first, second]: [f64; 2]) -> f64 {
        match self {
            Self::Normal => {
                (-2.0 * det::ln(first)).sqrt() * det::cos(std::f64::consts::TAU * second)
            }
            Self::Uniform => (2.0 * first - 1.0) * self.reach(),
            Self::Triangular => (first + second - 1.0) * self.reach(),
        }
    }
}

/// The random draws of one seed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Draws {
    seed: u64,
}

impl Draws {
    /// The draws of `seed`; every seed is a good one.
    #[must_use]
    pub fn new(seed: u64) -> Self {
        Self { seed }
    }

    /// A probability strictly inside (0, 1) for inverse sampling in this column.
    #[must_use]
    pub fn probability(&self, column: u32, trial: u64) -> f64 {
        let [first, _] = numbers(self.start(column), trial);
        first
    }

    /// The draw of `column` in `trial`, with mean 0 and standard deviation 1: scale it by the
    /// process's [`sigma`](ProcessKind::sigma) and add its mean.
    #[must_use]
    pub fn draw(&self, kind: ProcessKind, column: u32, trial: u64) -> f64 {
        kind.standard(numbers(self.start(column), trial))
    }

    /// The draws of `column` from trial `first_trial` on, one for each place in `out`: the same as
    /// [`draw`](Self::draw) gives one by one.
    pub fn fill(&self, kind: ProcessKind, column: u32, first_trial: u64, out: &mut [f64]) {
        let start = self.start(column);
        let mut trial = first_trial;
        for value in out {
            *value = kind.standard(numbers(start, trial));
            trial = trial.wrapping_add(1);
        }
    }

    /// Where a column's sequence starts: a mixed place, so columns and seeds don't run in step.
    fn start(self, column: u32) -> u64 {
        mix(mix(self.seed.wrapping_add(GOLDEN))
            .wrapping_add(GOLDEN.wrapping_mul(u64::from(column) + 1)))
    }
}

/// The two random numbers of a trial, each in (0, 1).
fn numbers(start: u64, trial: u64) -> [f64; 2] {
    let state = start.wrapping_add(GOLDEN.wrapping_mul(trial.wrapping_mul(2)));
    [GOLDEN, GOLDEN.wrapping_mul(2)].map(|step| {
        // 52 bits and a half are exact in an f64, so neither 0 nor 1 is reached.
        ((mix(state.wrapping_add(step)) >> 12) as f64 + 0.5) / (1u64 << 52) as f64
    })
}

/// `SplitMix64`'s finaliser: every bit of the result depends on every bit of `z`.
pub(crate) fn mix(mut z: u64) -> u64 {
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

#[cfg(test)]
mod tests {
    use super::*;

    const KINDS: [ProcessKind; 3] = [
        ProcessKind::Normal,
        ProcessKind::Uniform,
        ProcessKind::Triangular,
    ];

    fn bits(values: &[f64]) -> Vec<u64> {
        values.iter().map(|v| v.to_bits()).collect()
    }

    #[test]
    fn the_same_seed_draws_the_same_values_in_any_batches() {
        let draws = Draws::new(42);
        for kind in KINDS {
            let mut whole = vec![0.0; 1000];
            draws.fill(kind, 3, 0, &mut whole);
            for size in [1, 7, 64, 999] {
                let mut batched = vec![0.0; 1000];
                let mut first = 0;
                for batch in batched.chunks_mut(size) {
                    draws.fill(kind, 3, first, batch);
                    first += batch.len() as u64;
                }
                assert_eq!(
                    bits(&batched),
                    bits(&whole),
                    "{kind:?} in batches of {size}"
                );
            }
            // Backwards, one at a time.
            for (trial, value) in whole.iter().enumerate().rev() {
                assert_eq!(draws.draw(kind, 3, trial as u64).to_bits(), value.to_bits());
            }
        }
    }

    /// Over `n` draws the mean is within `5 / sqrt n` of 0 and the variance within
    /// `5 sqrt((k - 1) / n)` of 1, `k` the kind's kurtosis (3, 9/5 and 12/5): five standard errors.
    #[test]
    fn draws_have_the_spread_of_their_kind() {
        let n = 200_000;
        for (kind, kurtosis) in KINDS.into_iter().zip([3.0, 1.8, 2.4]) {
            let mut values = vec![0.0; n];
            Draws::new(7).fill(kind, 0, 0, &mut values);
            let mean = values.iter().sum::<f64>() / n as f64;
            let variance = values.iter().map(|v| v * v).sum::<f64>() / n as f64;
            assert!(
                mean.abs() < 5.0 / (n as f64).sqrt(),
                "{kind:?}: mean {mean}"
            );
            let bound = 5.0 * ((kurtosis - 1.0) / n as f64).sqrt();
            assert!(
                (variance - 1.0).abs() < bound,
                "{kind:?}: variance {variance}"
            );
            assert!(
                values.iter().all(|v| v.abs() < kind.reach()),
                "{kind:?}: beyond its limits"
            );
        }
    }

    /// Neighbouring columns and neighbouring seeds are not correlated: within five standard errors.
    #[test]
    fn columns_and_seeds_are_independent() {
        let n = 200_000;
        let normals = |seed, column| {
            let mut values = vec![0.0; n];
            Draws::new(seed).fill(ProcessKind::Normal, column, 0, &mut values);
            values
        };
        let base = normals(1, 0);
        for other in [normals(1, 1), normals(2, 0), normals(0, 1)] {
            let r = base.iter().zip(&other).map(|(a, b)| a * b).sum::<f64>() / n as f64;
            assert!(r.abs() < 5.0 / (n as f64).sqrt(), "{r}");
        }
    }

    #[test]
    fn extreme_seeds_and_trials_draw_finite_values() {
        for seed in [0, 1, u64::MAX] {
            for trial in [0, u64::MAX / 2, u64::MAX] {
                for kind in KINDS {
                    assert!(Draws::new(seed).draw(kind, u32::MAX, trial).is_finite());
                }
            }
            Draws::new(seed).fill(ProcessKind::Normal, 0, u64::MAX, &mut [0.0; 3]);
        }
        // The largest and smallest random numbers there are stay inside (0, 1).
        let ends = [0, u64::MAX].map(|b: u64| ((b >> 12) as f64 + 0.5) / (1u64 << 52) as f64);
        assert!(ends[0] > 0.0 && ends[1] < 1.0);
    }

    /// Half widths 0.3 and 0.06: 0.3 / 3, 0.3 / sqrt 3 and 0.06 / sqrt 6.
    #[test]
    fn a_tolerance_gives_the_standard_deviation_of_its_kind() {
        let close = |got: Option<f64>, want: f64| (got.unwrap() - want).abs() < 1e-15;
        assert!(close(ProcessKind::Normal.sigma(0.3, 3.0), 0.1));
        assert!(close(
            ProcessKind::Uniform.sigma(0.3, 3.0),
            0.173_205_080_756_887_73
        ));
        assert!(close(
            ProcessKind::Triangular.sigma(0.06, 3.0),
            0.024_494_897_427_831_78
        ));
        for kind in KINDS {
            assert_eq!(kind.sigma(0.0, 3.0), Some(0.0));
            for half_width in [-0.1, f64::NAN, f64::INFINITY] {
                assert_eq!(kind.sigma(half_width, 3.0), None);
            }
        }
        for level in [0.0, -3.0, f64::NAN, f64::INFINITY, 1e-320] {
            assert_eq!(ProcessKind::Normal.sigma(0.3, level), None);
        }
    }
}
