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
    #[error("give `min`, `max` or both")]
    Empty,
    #[error("`min` and `max` must be finite")]
    NotFinite,
    #[error("`min` ({min}) must be <= `max` ({max})")]
    Crossed { min: f64, max: f64 },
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
    /// The nominal value is past the limit too, so tighter tolerances alone cannot meet it.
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

/// A limit that is neither proved kept nor shown passed. It is not met.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Undecided {
    pub limit: Limit,
    pub required: f64,
    /// The worst value found on that side; it keeps the limit.
    pub found: f64,
    /// The value on that side that is proved not to be passed; it is past the limit.
    pub guaranteed: f64,
}

/// What a closing dimension does to one limit.
enum Judged {
    Kept,
    Passed(Violation),
    Open(Undecided),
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

    /// The limits `closing` passes, and those it is not known to keep or to pass. Reaching a limit
    /// meets it, also where rounding puts the computed value a hair past it: 30 ±0.2 less 29.6 ±0.2
    /// leaves 0 on paper and -1.4e-15 in doubles, which meets a minimum of 0.
    pub(super) fn judge(self, closing: &Closing) -> (Vec<Violation>, Vec<Undecided>) {
        let (mut violations, mut undecided) = (Vec::new(), Vec::new());
        for (limit, required) in [(Limit::Lower, self.min), (Limit::Upper, self.max)] {
            match required.map_or(Judged::Kept, |required| judge(closing, limit, required)) {
                Judged::Kept => {}
                Judged::Passed(violation) => violations.push(violation),
                Judged::Open(open) => undecided.push(open),
            }
        }
        (violations, undecided)
    }
}

fn judge(closing: &Closing, limit: Limit, required: f64) -> Judged {
    // How far `value` is past the limit; below 0 inside it.
    let past = |value: f64| match limit {
        Limit::Lower => required - value,
        Limit::Upper => value - required,
    };
    let rounding = closing.rounding + required.abs() * f64::EPSILON;
    let (proved, actual) = match limit {
        Limit::Lower => (closing.range.min, closing.found.min),
        Limit::Upper => (closing.range.max, closing.found.max),
    };
    if past(proved) <= rounding {
        return Judged::Kept;
    }
    let by = past(actual);
    // Written so that a value that is no number decides nothing.
    if !(by > rounding) {
        return Judged::Open(Undecided { limit, required, found: actual, guaranteed: proved });
    }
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
    Judged::Passed(Violation { limit, required, actual, by, nominal_outside: past(closing.nominal) > rounding, causes })
}
