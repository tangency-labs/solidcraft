//! A one-dimensional tolerance stack: a chain of mating features (pins and bores, slots and tabs,
//! stacked plates) with tolerances and optional coating buildup, evaluated three ways.
//!
//! - **Worst case:** the sum of every row's extreme limits.
//! - **Root-sum-square:** the combined mean and standard deviation `sqrt(sum of variances)`, with
//!   `±k sigma` bounds and the normal approximation of the probability to bind.
//! - **Monte Carlo:** seeded samples with percentiles and a counted probability to bind.
//!
//! The replies of `inspect.tolerance_stack` are pinned to the last bit, so the order of every sum
//! and product here is part of the result.
//!
//! Sources: K. W. Chase & W. H. Greenwood, *Design Issues in Mechanical Tolerance Analysis*,
//! Manufacturing Review 1(1):50-59, 1988; B. R. Fischer, *Mechanical Tolerance Stackup and
//! Analysis*, 2nd ed., CRC Press, 2011, ch. 6-8.

use cad_geom::process_spread::ProcessKind;
use cad_geom::scatter::{SplitMix64, mean_and_std_dev, normal_cdf, quantile};
use thiserror::Error;

/// Most rows of one stack.
pub const MAX_ROWS: usize = 256;
/// Most Monte Carlo trials of one stack.
pub const MAX_TRIALS: u64 = 500_000;
/// Trials when the request names none.
pub const DEFAULT_TRIALS: u64 = 10_000;
/// Seed when the request names none.
pub const DEFAULT_SEED: u64 = 42;
/// Standard deviations a band or an interval spans when the request names none.
pub const DEFAULT_SIGMA: f64 = 3.0;
/// Most standard deviations a band or an interval may span.
pub const MAX_SIGMA: f64 = 12.0;
/// Most coated surfaces of one row.
pub const MAX_COATING_SURFACES: u32 = 16;

/// Which way a row's coating moves the clearance.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum CoatingEffect {
    /// Always narrows the clearance, whatever the row's sign.
    #[default]
    ReduceClearance,
    /// Adds to the row's dimension, before its sign applies.
    AddToDimension,
}

/// A row's numbers as requested, beside its nominal. Lengths in mm.
#[derive(Debug, Clone)]
pub struct RowInput {
    /// Symmetric tolerance, instead of `plus` and `minus`.
    pub tolerance: Option<f64>,
    pub plus: Option<f64>,
    pub minus: Option<f64>,
    /// The row's factor in the stack's sum. Default: 1.
    pub sign: Option<f64>,
    pub coating_thickness: Option<f64>,
    pub coating_tolerance: Option<f64>,
    /// Default: 1 with a coating, else 0.
    pub coating_surfaces: Option<u32>,
    pub coating_effect: CoatingEffect,
    pub distribution: ProcessKind,
    /// Default: [`DEFAULT_SIGMA`].
    pub sigma_level: Option<f64>,
}

/// Why a row's numbers are refused. The caller puts the row's place and name in front.
#[derive(Debug, Clone, PartialEq, Error)]
pub enum RowRefusal {
    #[error("give `tolerance` or `plus`/`minus`, not both")]
    ToleranceTwice,
    #[error("`tolerance` must be finite and >= 0")]
    Tolerance,
    #[error("`plus` and `minus` must be finite")]
    Limits,
    #[error("`minus` ({minus}) must be <= `plus` ({plus})")]
    LimitsCrossed { minus: f64, plus: f64 },
    #[error("`sign` must be finite and non-zero")]
    Sign,
    #[error("`coating_thickness` must be finite and >= 0")]
    CoatingThickness,
    #[error("`coating_tolerance` must be finite and >= 0")]
    CoatingTolerance,
    #[error("`coating_tolerance` ({tolerance}) cannot exceed `coating_thickness` ({thickness})")]
    CoatingToleranceTooWide { tolerance: f64, thickness: f64 },
    #[error("`coating_surfaces` must be <= {MAX_COATING_SURFACES}")]
    CoatingSurfaces,
    #[error("`sigma_level` must be in (0, {MAX_SIGMA}]")]
    SigmaLevel,
}

/// Why a stack as a whole is refused.
#[derive(Debug, Clone, PartialEq, Error)]
pub enum StackRefusal {
    #[error("`contributors` must contain at least 1 contributor")]
    NoRows,
    #[error("`contributors` accepts at most {MAX_ROWS} items")]
    TooManyRows,
    #[error("`min_clearance` must be finite")]
    MinClearance,
    #[error("`rss_sigma` must be in (0, {MAX_SIGMA}]")]
    RssSigma,
    #[error("`trials` must be between 1 and {MAX_TRIALS}")]
    Trials,
    #[error("stackup values overflowed finite double precision")]
    Overflow,
}

/// A checked row.
#[derive(Debug, Clone)]
pub struct Row {
    nominal: f64,
    plus: f64,
    minus: f64,
    sign: f64,
    dim_mid: f64,
    dim_half: f64,
    dim_sigma: f64,
    coat_shift: f64,
    coat_half: f64,
    coat_sigma: f64,
    distribution: ProcessKind,
}

impl Row {
    /// Checks a row's numbers. `nominal` is finite: whoever resolved it says so in its own words.
    pub fn new(nominal: f64, input: &RowInput) -> Result<Self, RowRefusal> {
        let (plus, minus) = match (input.tolerance, input.plus, input.minus) {
            (Some(_), Some(_), _) | (Some(_), _, Some(_)) => return Err(RowRefusal::ToleranceTwice),
            (Some(t), None, None) => {
                if !t.is_finite() || t < 0.0 {
                    return Err(RowRefusal::Tolerance);
                }
                (t, 0.0 - t)
            }
            (None, plus, minus) => {
                let (plus, minus) = (plus.unwrap_or(0.0), minus.unwrap_or(0.0));
                if !plus.is_finite() || !minus.is_finite() {
                    return Err(RowRefusal::Limits);
                }
                if minus > plus {
                    return Err(RowRefusal::LimitsCrossed { minus, plus });
                }
                (plus, minus)
            }
        };

        let sign = input.sign.unwrap_or(1.0);
        if !sign.is_finite() || sign == 0.0 {
            return Err(RowRefusal::Sign);
        }

        let thickness = input.coating_thickness.unwrap_or(0.0);
        if !thickness.is_finite() || thickness < 0.0 {
            return Err(RowRefusal::CoatingThickness);
        }
        let tolerance = input.coating_tolerance.unwrap_or(0.0);
        if !tolerance.is_finite() || tolerance < 0.0 {
            return Err(RowRefusal::CoatingTolerance);
        }
        if tolerance > thickness {
            return Err(RowRefusal::CoatingToleranceTooWide { tolerance, thickness });
        }
        let surfaces = match input.coating_surfaces {
            Some(n) if n > MAX_COATING_SURFACES => return Err(RowRefusal::CoatingSurfaces),
            Some(n) => n,
            None => u32::from(thickness > 0.0),
        };

        let distribution = input.distribution;
        let sigma_level = input.sigma_level.unwrap_or(DEFAULT_SIGMA);
        if !sigma_level.is_finite() || sigma_level <= 0.0 || sigma_level > MAX_SIGMA {
            return Err(RowRefusal::SigmaLevel);
        }

        let dim_mid = nominal + 0.5 * (plus + minus);
        let dim_half = 0.5 * (plus - minus);
        let dim_sigma = std_dev(distribution, dim_half, sigma_level);

        let coat_mag = f64::from(surfaces) * thickness;
        // `+ 0.0` turns a negative zero (no coating, or a zero dimension times a negative sign) into a plain zero.
        let coat_shift = match input.coating_effect {
            CoatingEffect::ReduceClearance => -sign.abs() * coat_mag,
            CoatingEffect::AddToDimension => sign * coat_mag,
        } + 0.0;
        let coat_half = sign.abs() * f64::from(surfaces) * tolerance;
        let coat_sigma = std_dev(distribution, coat_half, sigma_level);

        Ok(Self { nominal, plus, minus, sign, dim_mid, dim_half, dim_sigma, coat_shift, coat_half, coat_sigma, distribution })
    }

    fn effective_mean(&self) -> f64 {
        self.sign * self.dim_mid + self.coat_shift + 0.0
    }

    fn worst_case_half_band(&self) -> f64 {
        self.sign.abs() * self.dim_half + self.coat_half
    }

    fn variance(&self) -> f64 {
        let s_dim = self.sign * self.dim_sigma;
        s_dim * s_dim + self.coat_sigma * self.coat_sigma
    }
}

/// A band's standard deviation, `sigma_level` checked. A band past the largest double has none; it
/// counts as infinite here, so that [`evaluate`] refuses the stack once every row has been checked.
fn std_dev(kind: ProcessKind, half_band: f64, sigma_level: f64) -> f64 {
    kind.sigma(half_band, sigma_level).unwrap_or(f64::INFINITY)
}

/// Checks a stack's number of rows, before anyone resolves them.
pub fn check_row_count(rows: usize) -> Result<(), StackRefusal> {
    match rows {
        0 => Err(StackRefusal::NoRows),
        1..=MAX_ROWS => Ok(()),
        _ => Err(StackRefusal::TooManyRows),
    }
}

/// Checked settings of one stack.
#[derive(Debug, Clone)]
pub struct Settings {
    min_clearance: f64,
    rss_sigma: f64,
    trials: u64,
    seed: u64,
}

impl Settings {
    /// Checks the settings, with the defaults for those the request leaves out.
    pub fn new(min_clearance: Option<f64>, rss_sigma: Option<f64>, trials: Option<u64>, seed: Option<u64>) -> Result<Self, StackRefusal> {
        let min_clearance = min_clearance.unwrap_or(0.0);
        if !min_clearance.is_finite() {
            return Err(StackRefusal::MinClearance);
        }
        let rss_sigma = rss_sigma.unwrap_or(DEFAULT_SIGMA);
        if !rss_sigma.is_finite() || rss_sigma <= 0.0 || rss_sigma > MAX_SIGMA {
            return Err(StackRefusal::RssSigma);
        }
        let trials = trials.unwrap_or(DEFAULT_TRIALS);
        if trials == 0 || trials > MAX_TRIALS {
            return Err(StackRefusal::Trials);
        }
        Ok(Self { min_clearance, rss_sigma, trials, seed: seed.unwrap_or(DEFAULT_SEED) })
    }
}

/// Worst-case clearance.
#[derive(Debug, Clone, PartialEq)]
pub struct WorstCase {
    pub min: f64,
    pub max: f64,
    pub half_band: f64,
    pub binds: bool,
}

/// Root-sum-square clearance.
#[derive(Debug, Clone, PartialEq)]
pub struct Rss {
    pub mean: f64,
    pub std_dev: f64,
    pub sigma_multiplier: f64,
    pub min: f64,
    pub max: f64,
    pub p_bind_analytical: f64,
    pub binds: bool,
}

/// Simulated clearance.
#[derive(Debug, Clone, PartialEq)]
pub struct MonteCarlo {
    pub trials: u64,
    pub seed: u64,
    pub mean: f64,
    pub std_dev: f64,
    pub min: f64,
    pub max: f64,
    pub p01: f64,
    pub p05: f64,
    pub p50: f64,
    pub p95: f64,
    pub p99: f64,
    pub bind_count: u64,
    pub p_bind: f64,
}

/// What one row adds to the stack.
#[derive(Debug, Clone, PartialEq)]
pub struct RowShare {
    pub nominal: f64,
    pub plus: f64,
    pub minus: f64,
    pub sign: f64,
    pub effective_mean: f64,
    pub worst_case_half_band: f64,
    pub coating_shift: f64,
    pub std_dev: f64,
    pub variance_share_pct: f64,
    pub distribution: ProcessKind,
}

/// A stack's results; `rows` in the order given.
#[derive(Debug, Clone, PartialEq)]
pub struct Stack {
    pub nominal: f64,
    pub nominal_uncoated: f64,
    pub coating_shift_total: f64,
    pub min_clearance: f64,
    pub worst_case: WorstCase,
    pub rss: Rss,
    pub monte_carlo: MonteCarlo,
    pub rows: Vec<RowShare>,
}

/// Evaluates a stack of checked rows.
pub fn evaluate(rows: &[Row], settings: &Settings) -> Result<Stack, StackRefusal> {
    check_row_count(rows.len())?;
    let &Settings { min_clearance, rss_sigma, .. } = settings;

    let mut nominal_uncoated = 0.0;
    let mut coating_shift_total = 0.0;
    let mut mean = 0.0;
    let mut half_band = 0.0;
    let mut variance = 0.0;
    for row in rows {
        nominal_uncoated += row.sign * row.nominal;
        coating_shift_total += row.coat_shift;
        mean += row.effective_mean();
        half_band += row.worst_case_half_band();
        variance += row.variance();
    }
    let nominal = nominal_uncoated + coating_shift_total;
    if !(nominal.is_finite() && mean.is_finite() && half_band.is_finite() && variance.is_finite()) {
        return Err(StackRefusal::Overflow);
    }

    let worst_min = mean - half_band;
    let worst_case = WorstCase { min: worst_min, max: mean + half_band, half_band, binds: worst_min < min_clearance };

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

    let shares = rows
        .iter()
        .map(|row| {
            let var = row.variance();
            RowShare {
                nominal: row.nominal,
                plus: row.plus,
                minus: row.minus,
                sign: row.sign,
                effective_mean: row.effective_mean(),
                worst_case_half_band: row.worst_case_half_band(),
                coating_shift: row.coat_shift,
                std_dev: var.sqrt(),
                variance_share_pct: if variance > 0.0 { 100.0 * var / variance } else { 0.0 },
                distribution: row.distribution,
            }
        })
        .collect();

    Ok(Stack {
        nominal,
        nominal_uncoated,
        coating_shift_total,
        min_clearance,
        worst_case,
        rss,
        monte_carlo: simulate(rows, settings, mean),
        rows: shares,
    })
}

/// Samples the clearance about `mean`. A trial draws each row's dimension, then its coating.
fn simulate(rows: &[Row], settings: &Settings, mean: f64) -> MonteCarlo {
    let &Settings { min_clearance, trials, seed, .. } = settings;
    let mut rng = SplitMix64::new(seed);
    let mut samples = Vec::with_capacity(trials as usize);
    let mut bind_count: u64 = 0;
    for _ in 0..trials {
        let mut g = mean;
        for row in rows {
            let d_dim = rng.sample(row.distribution, row.dim_half, row.dim_sigma);
            let d_coat = rng.sample(row.distribution, row.coat_half, row.coat_sigma);
            g += row.sign * d_dim + d_coat;
        }
        if g < min_clearance {
            bind_count += 1;
        }
        samples.push(g);
    }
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
