//! What a closing dimension must keep to, and which variables break it.

use thiserror::Error;

use super::{Closing, Limit, Place};

/// The lowest and the highest value a closing dimension may take. Either may be left open.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Requirement {
    pub min: Option<f64>,
    pub max: Option<f64>,
}

/// Why a requirement is refused.
#[derive(Debug, Clone, Copy, PartialEq, Error)]
pub enum RequirementRefusal {
    #[error("give a lower limit, an upper limit or both")]
    Empty,
    #[error("the limits must be finite")]
    NotFinite,
    #[error("the lower limit ({min}) must be <= the upper limit ({max})")]
    Crossed { min: f64, max: f64 },
}

/// How the worst case stands to one limit of a requirement.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Met,
    /// The worst case reaches the limit, which meets it. Also where only rounding could tell on
    /// which side of the limit it is.
    AtLimit,
    Violated,
    /// The guaranteed worst case is past the limit, but no real sizes were found to pass it. Not met.
    Undecided,
}

/// One limit of a requirement against the worst case on its side.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Check {
    pub limit: Limit,
    pub required: f64,
    /// The worst value on that side: the guaranteed one, or when violated the one that was found.
    pub actual: f64,
    /// How far `actual` keeps inside `required`: below 0 when violated or undecided, 0 at the limit.
    pub margin: f64,
    pub status: Status,
}

/// A limit of the requirement that the worst case passes.
#[derive(Debug, Clone, PartialEq)]
pub struct Violation {
    pub limit: Limit,
    pub required: f64,
    /// The worst value found on that side.
    pub actual: f64,
    /// How far `actual` is past `required`, above 0.
    pub by: f64,
    /// The nominal value is past the limit too. Where every variable's limits enclose its nominal
    /// size, tighter tolerances alone cannot meet it.
    pub nominal_outside: bool,
    /// The variables whose tolerance moves the closing dimension towards this limit, the largest
    /// move first. Empty when no tolerance does and only the nominal value is wrong.
    pub causes: Vec<Cause>,
}

/// One variable behind a violated limit.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cause {
    /// The variable's index in the study.
    pub variable: usize,
    /// As the closing dimension's [`Influence`](super::Influence) has it.
    pub sensitivity: Option<f64>,
    /// Where the variable is in this worst case.
    pub at: Place,
    /// How far it moves the closing dimension from nominal, with its sign.
    pub shift: f64,
}

impl Requirement {
    pub(super) fn check(self) -> Result<(), RequirementRefusal> {
        if self.min.is_none() && self.max.is_none() {
            return Err(RequirementRefusal::Empty);
        }
        if [self.min, self.max].into_iter().flatten().any(|v| !v.is_finite()) {
            return Err(RequirementRefusal::NotFinite);
        }
        match (self.min, self.max) {
            (Some(min), Some(max)) if min > max => Err(RequirementRefusal::Crossed { min, max }),
            _ => Ok(()),
        }
    }

    /// The limits this requirement has, the lower one first, against `closing`'s worst case.
    /// Reaching a limit meets it, also where rounding puts the computed value a hair past it:
    /// 30 ±0.2 less 29.6 ±0.2 leaves 0 on paper and -1.4e-15 in doubles, which meets a minimum of 0.
    #[must_use]
    pub fn checks(self, closing: &Closing) -> Vec<Check> {
        let lower = self.min.map(|required| check(closing, Limit::Lower, required));
        let upper = self.max.map(|required| check(closing, Limit::Upper, required));
        lower.into_iter().chain(upper).collect()
    }

    /// Whether the worst case is further from a limit than a double holds.
    pub(super) fn overflows(self, closing: &Closing) -> bool {
        self.checks(closing).iter().any(|c| !c.margin.is_finite())
    }

    pub(super) fn violations(self, closing: &Closing) -> Vec<Violation> {
        self.checks(closing).iter().filter(|c| c.status == Status::Violated).map(|c| violation(closing, c)).collect()
    }
}

/// How far `value` keeps inside the limit; below 0 past it.
fn margin(limit: Limit, required: f64, value: f64) -> f64 {
    match limit {
        Limit::Lower => value - required,
        Limit::Upper => required - value,
    }
}

/// What rounding may have moved in a comparison with `required`.
fn rounding(closing: &Closing, required: f64) -> f64 {
    closing.rounding + required.abs() * f64::EPSILON
}

fn check(closing: &Closing, limit: Limit, required: f64) -> Check {
    let (guaranteed, found) = match limit {
        Limit::Lower => (closing.range.min, closing.found.min),
        Limit::Upper => (closing.range.max, closing.found.max),
    };
    let rounding = rounding(closing, required);
    let (inside, inside_found) = (margin(limit, required, guaranteed), margin(limit, required, found));
    let (actual, margin, status) = if inside > rounding {
        (guaranteed, inside, Status::Met)
    } else if inside >= -rounding {
        (guaranteed, 0.0, Status::AtLimit)
    } else if inside_found < -rounding {
        (found, inside_found, Status::Violated)
    } else {
        (guaranteed, inside, Status::Undecided)
    };
    Check { limit, required, actual, margin, status }
}

fn violation(closing: &Closing, check: &Check) -> Violation {
    let &Check { limit, required, actual, .. } = check;
    let mut causes: Vec<Cause> = closing
        .influences
        .iter()
        .filter_map(|influence| {
            let (at, shift, towards) = match limit {
                Limit::Lower => (influence.min_at, influence.to_min, -influence.to_min),
                Limit::Upper => (influence.max_at, influence.to_max, influence.to_max),
            };
            (towards > 0.0).then_some(Cause { variable: influence.variable, sensitivity: influence.sensitivity, at, shift })
        })
        .collect();
    causes.sort_by(|a, b| b.shift.abs().total_cmp(&a.shift.abs()));
    let nominal_outside = margin(limit, required, closing.nominal) < -rounding(closing, required);
    Violation { limit, required, actual, by: -check.margin, nominal_outside, causes }
}
