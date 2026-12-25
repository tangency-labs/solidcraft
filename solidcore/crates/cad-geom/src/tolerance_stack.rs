//! A one-dimensional tolerance stack: a chain of toleranced lengths, each with a coating if it has
//! one, added up to the clearance that is left and evaluated three ways.
//!
//! - **Worst case:** the sum of every row's extreme limits.
//! - **Root-sum-square:** the combined mean and standard deviation `sqrt(sum of variances)`, with
//!   `±k sigma` bounds and the normal approximation of the probability to bind.
//! - **Monte Carlo:** seeded samples with percentiles and a counted probability to bind.
//!
//! Plain numbers in and out. What a caller accepts, how many rows and trials, and what it takes
//! for a number left out are its own. Published replies are pinned to the last bit, so the order of
//! every sum and product here is part of the result.
//!
//! Sources: K. W. Chase & W. H. Greenwood, *Design Issues in Mechanical Tolerance Analysis*,
//! Manufacturing Review 1(1):50-59, 1988; B. R. Fischer, *Mechanical Tolerance Stackup and
//! Analysis*, 2nd ed., CRC Press, 2011, ch. 6-8.

use crate::process_spread::ProcessKind;
use crate::scatter::{SplitMix64, mean_and_std_dev, normal_cdf, quantile};

/// Which way a row's coating moves the clearance.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CoatingEffect {
    /// Always narrows the clearance, whatever the row's sign.
    #[default]
    ReduceClearance,
    /// Adds to the row's dimension, before its sign applies.
    AddToDimension,
}

/// The coating of a row's surfaces.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Coating {
    /// Thickness on one surface.
    pub thickness: f64,
    /// How far the thickness may be off to either side.
    pub tolerance: f64,
    /// How many surfaces of the row are coated.
    pub surfaces: u32,
    /// Which way it moves the clearance.
    pub effect: CoatingEffect,
}

/// One toleranced length of the chain.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Dimension {
    /// Nominal size.
    pub nominal: f64,
    /// Upper deviation from the nominal size.
    pub plus: f64,
    /// Lower deviation, `<= plus`: negative for a size that may be smaller than its nominal one.
    pub minus: f64,
    /// The factor it has in the chain's sum.
    pub sign: f64,
    /// Its coating.
    pub coating: Coating,
    /// How its size and its coating are spread over their tolerances.
    pub distribution: ProcessKind,
    /// How many standard deviations a normal spread fits in half a tolerance.
    pub sigma_level: f64,
}

/// A [`Dimension`] with the numbers every evaluation takes from it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Row {
    of: Dimension,
    dim_mid: f64,
    dim_half: f64,
    dim_sigma: f64,
    coat_shift: f64,
    coat_half: f64,
    coat_sigma: f64,
}

impl From<Dimension> for Row {
    fn from(of: Dimension) -> Self {
        let Dimension {
            nominal,
            plus,
            minus,
            sign,
            coating,
            distribution,
            sigma_level,
        } = of;
        // A band without a standard deviation counts as infinitely wide, so that `evaluate` finds
        // the overflow.
        let std_dev = |half_band: f64| {
            distribution
                .sigma(half_band, sigma_level)
                .unwrap_or(f64::INFINITY)
        };
        let dim_mid = nominal + 0.5 * (plus + minus);
        let dim_half = 0.5 * (plus - minus);
        let coat_mag = f64::from(coating.surfaces) * coating.thickness;
        // `+ 0.0` turns a negative zero (no coating, or a zero dimension times a negative sign)
        // into a plain zero.
        let coat_shift = match coating.effect {
            CoatingEffect::ReduceClearance => -sign.abs() * coat_mag,
            CoatingEffect::AddToDimension => sign * coat_mag,
        } + 0.0;
        let coat_half = sign.abs() * f64::from(coating.surfaces) * coating.tolerance;
        Self {
            of,
            dim_mid,
            dim_half,
            dim_sigma: std_dev(dim_half),
            coat_shift,
            coat_half,
            coat_sigma: std_dev(coat_half),
        }
    }
}

impl Row {
    fn effective_mean(&self) -> f64 {
        self.of.sign * self.dim_mid + self.coat_shift + 0.0
    }

    fn worst_case_half_band(&self) -> f64 {
        self.of.sign.abs() * self.dim_half + self.coat_half
    }

    fn variance(&self) -> f64 {
        let s_dim = self.of.sign * self.dim_sigma;
        s_dim * s_dim + self.coat_sigma * self.coat_sigma
    }
}

/// What a stack is evaluated for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    /// The parts bind where the clearance is below this.
    pub min_clearance: f64,
    /// How many standard deviations the root-sum-square bounds are from the mean.
    pub rss_sigma: f64,
    /// Monte Carlo samples, at least 1. They are held in memory, so the caller limits them.
    pub trials: u64,
    /// The seed of the samples. Equal seeds give equal samples.
    pub seed: u64,
}

/// Worst-case clearance.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WorstCase {
    /// The lowest clearance.
    pub min: f64,
    /// The highest clearance.
    pub max: f64,
    /// Half the distance between them.
    pub half_band: f64,
    /// Whether the lowest is below the clearance asked for.
    pub binds: bool,
}

/// Root-sum-square clearance.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rss {
    /// The mean clearance.
    pub mean: f64,
    /// Its standard deviation.
    pub std_dev: f64,
    /// How many standard deviations `min` and `max` are from the mean.
    pub sigma_multiplier: f64,
    /// The lower bound.
    pub min: f64,
    /// The upper bound.
    pub max: f64,
    /// The probability of less than the clearance asked for, taken as normally distributed.
    pub p_bind_analytical: f64,
    /// Whether the lower bound is below the clearance asked for.
    pub binds: bool,
}

/// Simulated clearance.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MonteCarlo {
    /// How many samples were taken.
    pub trials: u64,
    /// Their seed.
    pub seed: u64,
    /// Their mean.
    pub mean: f64,
    /// Their standard deviation.
    pub std_dev: f64,
    /// The lowest sample.
    pub min: f64,
    /// The highest sample.
    pub max: f64,
    /// 1 % of the samples are below this.
    pub p01: f64,
    /// 5 % are below this.
    pub p05: f64,
    /// Half are below this.
    pub p50: f64,
    /// 95 % are below this.
    pub p95: f64,
    /// 99 % are below this.
    pub p99: f64,
    /// How many samples are below the clearance asked for.
    pub bind_count: u64,
    /// The share of them.
    pub p_bind: f64,
}

/// What one row adds to the stack.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RowShare {
    /// Nominal size.
    pub nominal: f64,
    /// Upper deviation.
    pub plus: f64,
    /// Lower deviation.
    pub minus: f64,
    /// The factor in the sum.
    pub sign: f64,
    /// What it adds to the mean clearance, its coating included.
    pub effective_mean: f64,
    /// What it adds to the worst case's half band.
    pub worst_case_half_band: f64,
    /// What its coating adds to the clearance.
    pub coating_shift: f64,
    /// The standard deviation it gives the clearance.
    pub std_dev: f64,
    /// Its part of the clearance's variance, in percent.
    pub variance_share_pct: f64,
    /// How it is spread.
    pub distribution: ProcessKind,
}

/// A stack's results.
#[derive(Clone, Debug, PartialEq)]
pub struct Stack {
    /// The clearance with every size and coating at its nominal value.
    pub nominal: f64,
    /// The same without coatings.
    pub nominal_uncoated: f64,
    /// What the coatings add.
    pub coating_shift_total: f64,
    /// The clearance asked for.
    pub min_clearance: f64,
    /// Every row at its worst.
    pub worst_case: WorstCase,
    /// The rows' spreads combined.
    pub rss: Rss,
    /// The rows' spreads sampled.
    pub monte_carlo: MonteCarlo,
    /// What each row adds, in the order given.
    pub rows: Vec<RowShare>,
}

/// Evaluates a stack. `None` when a sum grows past the largest double.
#[must_use]
pub fn evaluate(rows: &[Row], settings: &Settings) -> Option<Stack> {
    let &Settings {
        min_clearance,
        rss_sigma,
        ..
    } = settings;

    let mut nominal_uncoated = 0.0;
    let mut coating_shift_total = 0.0;
    let mut mean = 0.0;
    let mut half_band = 0.0;
    let mut variance = 0.0;
    for row in rows {
        nominal_uncoated += row.of.sign * row.of.nominal;
        coating_shift_total += row.coat_shift;
        mean += row.effective_mean();
        half_band += row.worst_case_half_band();
        variance += row.variance();
    }
    let nominal = nominal_uncoated + coating_shift_total;
    if ![nominal, mean, half_band, variance]
        .into_iter()
        .all(f64::is_finite)
    {
        return None;
    }

    let worst_min = mean - half_band;
    let worst_case = WorstCase {
        min: worst_min,
        max: mean + half_band,
        half_band,
        binds: worst_min < min_clearance,
    };

    let std_dev = variance.sqrt();
    let rss_min = mean - rss_sigma * std_dev;
    let p_bind_analytical = if std_dev > 0.0 {
        normal_cdf((min_clearance - mean) / std_dev)
    } else if mean < min_clearance {
        1.0
    } else {
        0.0
    };
    let rss = Rss {
        mean,
        std_dev,
        sigma_multiplier: rss_sigma,
        min: rss_min,
        max: mean + rss_sigma * std_dev,
        p_bind_analytical,
        binds: rss_min < min_clearance,
    };

    let share = |row: &Row| {
        let var = row.variance();
        RowShare {
            nominal: row.of.nominal,
            plus: row.of.plus,
            minus: row.of.minus,
            sign: row.of.sign,
            effective_mean: row.effective_mean(),
            worst_case_half_band: row.worst_case_half_band(),
            coating_shift: row.coat_shift,
            std_dev: var.sqrt(),
            variance_share_pct: if variance > 0.0 {
                100.0 * var / variance
            } else {
                0.0
            },
            distribution: row.of.distribution,
        }
    };

    Some(Stack {
        nominal,
        nominal_uncoated,
        coating_shift_total,
        min_clearance,
        worst_case,
        rss,
        monte_carlo: simulate(rows, settings, mean),
        rows: rows.iter().map(share).collect(),
    })
}

/// Samples the clearance about `mean`. A trial draws each row's dimension, then its coating.
fn simulate(rows: &[Row], settings: &Settings, mean: f64) -> MonteCarlo {
    let &Settings {
        min_clearance,
        trials,
        seed,
        ..
    } = settings;
    let mut rng = SplitMix64::new(seed);
    let mut bind_count: u64 = 0;
    let mut samples: Vec<f64> = (0..trials)
        .map(|_| {
            let mut g = mean;
            for row in rows {
                let d_dim = rng.sample(row.of.distribution, row.dim_half, row.dim_sigma);
                let d_coat = rng.sample(row.of.distribution, row.coat_half, row.coat_sigma);
                g += row.of.sign * d_dim + d_coat;
            }
            if g < min_clearance {
                bind_count += 1;
            }
            g
        })
        .collect();
    let (sample_mean, std_dev) = mean_and_std_dev(&samples);
    samples.sort_by(f64::total_cmp);
    MonteCarlo {
        trials,
        seed,
        mean: sample_mean,
        std_dev,
        min: samples.first().copied().unwrap_or(mean),
        max: samples.last().copied().unwrap_or(mean),
        p01: quantile(&samples, 0.01),
        p05: quantile(&samples, 0.05),
        p50: quantile(&samples, 0.50),
        p95: quantile(&samples, 0.95),
        p99: quantile(&samples, 0.99),
        bind_count,
        p_bind: bind_count as f64 / trials as f64,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SETTINGS: Settings = Settings {
        min_clearance: 0.15,
        rss_sigma: 3.0,
        trials: 2_000,
        seed: 42,
    };

    fn row(nominal: f64, plus: f64, minus: f64, sign: f64, coating: Coating) -> Row {
        let (distribution, sigma_level) = (ProcessKind::Normal, 3.0);
        Row::from(Dimension {
            nominal,
            plus,
            minus,
            sign,
            coating,
            distribution,
            sigma_level,
        })
    }

    fn near(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-12
    }

    /// A bore of 10 +0.1/0 takes a pin of 9.8 ±0.05 with a coating of 0.01 ±0.002. The means are
    /// 10.05 and 9.8 + 0.01, the half bands 0.05, 0.05 and 0.002, and a third of each is its
    /// standard deviation.
    #[test]
    fn a_coated_pin_in_a_bore_by_hand() {
        let coating = Coating {
            thickness: 0.01,
            tolerance: 0.002,
            surfaces: 1,
            effect: CoatingEffect::ReduceClearance,
        };
        let bore = row(10.0, 0.1, 0.0, 1.0, Coating::default());
        let pin = row(9.8, 0.05, -0.05, -1.0, coating);
        let s = evaluate(&[bore, pin], &SETTINGS).unwrap();
        assert!(near(s.nominal_uncoated, 0.2) && near(s.nominal, 0.19));
        assert!(near(s.coating_shift_total, -0.01) && near(s.rss.mean, 0.24));
        assert!(near(s.worst_case.min, 0.138) && near(s.worst_case.max, 0.342));
        let spread = 0.005_004_f64.sqrt();
        assert!(near(s.rss.min, 0.24 - spread) && near(s.rss.max, 0.24 + spread));
        assert!(s.worst_case.binds && !s.rss.binds);
        assert!(near(s.rows[0].variance_share_pct, 0.25 / 0.005_004));
        // 0.09 below the mean is 3.8 standard deviations of 0.0236.
        assert!(s.rss.p_bind_analytical > 0.0 && s.rss.p_bind_analytical < 1e-3);
        let mc = s.monte_carlo;
        assert!((mc.mean - 0.24).abs() < 0.003 && (mc.std_dev - spread / 3.0).abs() < 0.002);
        assert!(mc.min <= mc.p01 && mc.p01 < mc.p50 && mc.p50 < mc.p99 && mc.p99 <= mc.max);
    }

    /// Two coated surfaces of 0.01 widen a bore's size by 0.02, or narrow the clearance by it.
    #[test]
    fn a_coating_goes_with_the_size_or_against_the_clearance() {
        let shift = |sign: f64, effect: CoatingEffect| {
            let coating = Coating {
                thickness: 0.01,
                tolerance: 0.0,
                surfaces: 2,
                effect,
            };
            let s = evaluate(&[row(10.0, 0.0, 0.0, sign, coating)], &SETTINGS).unwrap();
            s.coating_shift_total
        };
        for sign in [1.0, -1.0] {
            assert!(near(shift(sign, CoatingEffect::ReduceClearance), -0.02));
            assert!(near(
                shift(sign, CoatingEffect::AddToDimension),
                0.02 * sign
            ));
        }
    }

    /// Exact sizes leave one clearance, which binds always or never.
    #[test]
    fn exact_sizes_do_not_vary() {
        for (pin, binds) in [(9.75, false), (9.875, true)] {
            let rows = [(10.0, 1.0), (pin, -1.0)];
            let rows = rows.map(|(size, sign)| row(size, 0.0, 0.0, sign, Coating::default()));
            let s = evaluate(&rows, &SETTINGS).unwrap();
            let clearance = 10.0 - pin;
            assert_eq!((s.worst_case.min, s.worst_case.max), (clearance, clearance));
            assert_eq!((s.rss.std_dev, s.rss.binds), (0.0, binds));
            let mc = s.monte_carlo;
            assert_eq!((mc.min, mc.max, mc.std_dev), (clearance, clearance, 0.0));
            assert_eq!(mc.bind_count, if binds { mc.trials } else { 0 });
            assert_eq!(s.rss.p_bind_analytical, mc.p_bind);
        }
    }

    #[test]
    fn a_sum_past_the_largest_double_is_none() {
        let huge = row(1e308, 0.0, 0.0, 1.0, Coating::default());
        assert!(evaluate(&[huge], &SETTINGS).is_some());
        assert_eq!(evaluate(&[huge, huge], &SETTINGS), None);
        let wide = row(0.0, 1.7e308, -1.7e308, 1.0, Coating::default());
        assert_eq!(evaluate(&[wide], &SETTINGS), None);
    }
}
