//! A one-dimensional tolerance stack: a chain of mating features (pins and bores, slots and tabs,
//! stacked plates) with tolerances and optional coating buildup.
//!
//! What a stack may consist of, and what counts where the request leaves a number out. The maths
//! (worst case, root-sum-square, Monte Carlo) is [`cad_geom::tolerance_stack`]'s.

use cad_geom::process_spread::ProcessKind;
use cad_geom::tolerance_stack::{self, Coating, Dimension};
pub use cad_geom::tolerance_stack::{CoatingEffect, MonteCarlo, RowShare, Rss, Stack, WorstCase};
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
pub struct Row(tolerance_stack::Row);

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

        let sigma_level = input.sigma_level.unwrap_or(DEFAULT_SIGMA);
        if !sigma_level.is_finite() || sigma_level <= 0.0 || sigma_level > MAX_SIGMA {
            return Err(RowRefusal::SigmaLevel);
        }

        let coating = Coating { thickness, tolerance, surfaces, effect: input.coating_effect };
        Ok(Self(Dimension { nominal, plus, minus, sign, coating, distribution: input.distribution, sigma_level }.into()))
    }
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
pub struct Settings(tolerance_stack::Settings);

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
        Ok(Self(tolerance_stack::Settings { min_clearance, rss_sigma, trials, seed: seed.unwrap_or(DEFAULT_SEED) }))
    }
}

/// Evaluates a stack of checked rows.
pub fn evaluate(rows: &[Row], settings: &Settings) -> Result<Stack, StackRefusal> {
    check_row_count(rows.len())?;
    let rows: Vec<_> = rows.iter().map(|row| row.0).collect();
    tolerance_stack::evaluate(&rows, &settings.0).ok_or(StackRefusal::Overflow)
}
