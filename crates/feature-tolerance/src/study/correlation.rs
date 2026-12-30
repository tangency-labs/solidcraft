//! One group with measured Pearson correlations. The table covers whole process spreads,
//! so adding a named shared effect as well could count the same variation twice.

use std::collections::{BTreeMap, BTreeSet};

use cad_geom::correlation::{Correlation, CorrelationRefused};
use cad_geom::process_spread::ProcessKind;

use super::simulation::draw_number;
use super::{ClosingRefusal, MAX_VARIABLES, Study, StudyRefusal};

/// The rows and columns both follow `variables`, which are indices in the study.
#[derive(Debug, Clone, PartialEq)]
pub struct CorrelationTable {
    pub variables: Vec<usize>,
    pub matrix: Vec<Vec<f64>>,
}

/// One term of the variance in mm². A pair appears once with both cross terms and its sign.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VarianceTerm {
    pub variable: usize,
    pub other: Option<usize>,
    pub contribution: f64,
}

/// The member list, factor rows and pair indices all follow draw-number order.
pub(super) struct Group {
    pub members: Vec<usize>,
    pub factor: Correlation,
    /// Study variables with a nonzero off-diagonal entry. An independent row
    /// keeps its own spread even when the other rows cancel within rounding.
    pub paired: BTreeSet<usize>,
    pairs: Vec<(usize, usize, f64)>,
}

impl Group {
    pub fn check(table: &CorrelationTable, study: &Study) -> Result<Self, StudyRefusal> {
        let refuse = StudyRefusal::Correlation;
        if !study.shared_effects.is_empty() {
            return Err(refuse("choose either a correlation table or `shared_effects` for this study".into()));
        }
        let n = table.variables.len();
        if !(2..=MAX_VARIABLES).contains(&n) || table.matrix.len() != n {
            return Err(refuse(format!("give 2 to {MAX_VARIABLES} variables and one matrix row per variable")));
        }
        let mut order = Vec::with_capacity(n);
        let mut seen = BTreeSet::new();
        let mut paired = BTreeSet::new();
        for (i, (&index, row)) in table.variables.iter().zip(&table.matrix).enumerate() {
            let at = i + 1;
            let Some(v) = study.variables.get(index) else {
                return Err(refuse(format!("row {at}: unknown variable")));
            };
            if !seen.insert(index) {
                return Err(refuse(format!("row {at}: `{}` appears twice", v.name)));
            }
            if !v.spread().is_ok_and(|s| s.is_some_and(|s| s.kind == ProcessKind::Normal && s.sigma > 0.0)) {
                return Err(refuse(format!("row {at}: `{}` needs a normal process with positive spread", v.name)));
            }
            if row.len() != n {
                return Err(refuse(format!("row {at}: expected {n} entries")));
            }
            for (j, &r) in row.iter().enumerate() {
                let why = if !(-1.0..=1.0).contains(&r) {
                    "must be a finite number from -1 to 1"
                } else if i == j && r != 1.0 {
                    "the diagonal must be 1"
                } else if j < i && table.matrix.get(j).and_then(|row| row.get(i)) != Some(&r) {
                    "the matrix must be symmetric"
                } else {
                    continue;
                };
                return Err(refuse(format!("row {at}, column {}: {why}", j + 1)));
            }
            if row.iter().enumerate().any(|(j, &r)| i != j && r != 0.0) {
                paired.insert(index);
            }
            // The command gives each variable a column derived from its id unless explicitly set.
            order.push((v.draw_number.unwrap_or_else(|| draw_number(&v.name)), i, index));
        }
        order.sort_unstable();
        let mut pairs = Vec::new();
        for (a, &(_, i, _)) in order.iter().enumerate() {
            for (b, &(_, j, _)) in order.iter().enumerate().take(a) {
                let Some(&r) = table.matrix.get(i).and_then(|row| row.get(j)) else {
                    return Err(refuse("expected a square matrix".into()));
                };
                if r != 0.0 {
                    pairs.push((b, a, r));
                }
            }
        }
        let factor = Correlation::new(n, &pairs).map_err(|why| match why {
            CorrelationRefused::Impossible(i) if let Some((_, row, _)) = order.get(i) => {
                refuse(format!("row {}: these correlations cannot hold together (matrix is not positive semidefinite)", row + 1))
            }
            why => refuse(why.to_string()),
        })?;
        let members = order.into_iter().map(|(_, _, index)| index).collect();
        Ok(Self { members, factor, paired, pairs })
    }

    /// The factor gives the total even when positive and negative terms cancel.
    /// The signed breakdown is for reporting only. Variables outside the group are independent.
    pub fn project(&self, inputs: &[(usize, f64)], rounding: f64) -> Result<(f64, Vec<VarianceTerm>), ClosingRefusal> {
        let weighted: BTreeMap<_, _> = inputs.iter().copied().filter(|(index, _)| self.paired.contains(index)).collect();
        let spreads: Vec<_> = self.members.iter().map(|index| weighted.get(index).copied().unwrap_or(0.0)).collect();
        let sigma = self.factor.sum_sigma(&spreads).map_err(|_| ClosingRefusal::Overflow)?;
        // Each factor row has unit length, so the sum of the members' absolute errors bounds
        // the error in the projected vector. Only a singular table can cancel nonzero weights.
        let cancels = self.factor.sources() < self.members.len() && sigma <= rounding && spreads.iter().filter(|&&s| s != 0.0).count() > 1;
        let sigma = if cancels { 0.0 } else { sigma };
        let mut terms: Vec<_> = inputs.iter().map(|&(variable, s)| VarianceTerm { variable, other: None, contribution: s * s }).collect();
        for &(i, j, r) in &self.pairs {
            let (Some(&a), Some(&b)) = (self.members.get(i), self.members.get(j)) else {
                return Err(ClosingRefusal::Overflow);
            };
            if let (Some(x), Some(y)) = (weighted.get(&a), weighted.get(&b)) {
                terms.push(VarianceTerm { variable: a, other: Some(b), contribution: 2.0 * r * x * y });
            }
        }
        if terms.iter().any(|term| !term.contribution.is_finite()) {
            return Err(ClosingRefusal::Overflow);
        }
        Ok((sigma, terms))
    }
}
