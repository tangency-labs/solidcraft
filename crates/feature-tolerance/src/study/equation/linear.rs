//! A closing dimension that is a sum: a fixed length and `coefficient x variable`, added up.

use cad_geom::linear_range::{self, Input, linear_range};

use super::{EquationKind, Unbuilt};
use crate::study::{Closing, ClosingRefusal, Influence, Limit, Range, Variable};

/// Most terms of one equation.
pub const MAX_TERMS: usize = 256;

/// One term of the sum.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Term {
    /// The variable's index in the study.
    pub variable: usize,
    /// +1 for a dimension that opens the gap, -1 for one that closes it, or another factor.
    pub coefficient: f64,
}

/// `constant` plus the sum of the terms. A variable in several terms is one dimension of one part, so its
/// coefficients add up before its limits apply.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Linear {
    pub terms: Vec<Term>,
    /// A fixed length in mm that varies with nothing.
    pub constant: f64,
}

impl EquationKind for Linear {
    fn closing(&self, variables: &[Variable]) -> Result<Closing, ClosingRefusal> {
        match self.terms.len() {
            0 => return Err(ClosingRefusal::NoTerms),
            1..=MAX_TERMS => {}
            _ => return Err(ClosingRefusal::TooManyTerms),
        }
        if !self.constant.is_finite() {
            return Err(ClosingRefusal::Constant);
        }
        for (term, t) in self.terms.iter().enumerate() {
            if t.variable >= variables.len() {
                return Err(ClosingRefusal::NoSuchVariable { term });
            }
            if !t.coefficient.is_finite() || t.coefficient == 0.0 {
                return Err(ClosingRefusal::Coefficient { term });
            }
        }
        let inputs: Vec<Input> = variables.iter().map(|v| Input { nominal: v.nominal, lower: v.limits.lower, upper: v.limits.upper }).collect();
        let terms: Vec<linear_range::Term> =
            self.terms.iter().map(|t| linear_range::Term { input: t.variable, coefficient: t.coefficient }).collect();
        let range = linear_range(self.constant, &inputs, &terms).ok_or(ClosingRefusal::Overflow)?;
        Ok(Closing {
            nominal: range.nominal,
            range: Range { min: range.min, max: range.max },
            rounding: range.rounding,
            influences: range
                .shares
                .iter()
                .map(|share| Influence {
                    variable: share.input,
                    sensitivity: share.coefficient,
                    sensitivity_rounding: share.rounding,
                    min_at: if share.coefficient < 0.0 { Limit::Upper } else { Limit::Lower },
                    to_min: share.to_min,
                    to_max: share.to_max,
                })
                .collect(),
        })
    }
    /// A sum always has a value, so parts always go together: a gap below 0 is a requirement's to
    /// judge.
    fn value(&self, closing: &Closing, sizes: &[f64]) -> Result<f64, Unbuilt> {
        // A variable that cancels has no part in the sum, whatever its size.
        let mut moving = closing.influences.iter().filter(|i| i.sensitivity != 0.0);
        let sum = moving.try_fold(self.constant, |sum, i| Some(sum + i.sensitivity * sizes.get(i.variable)?));
        sum.filter(|value| value.is_finite()).ok_or(Unbuilt::Unsolved)
    }

    fn steps(&self) -> usize {
        self.terms.len()
    }
}
