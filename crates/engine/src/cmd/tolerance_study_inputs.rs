//! What a tolerance study's reply says to repeat the evaluation (#36587): the values used, the
//! configuration of the design, the version of the calculation and a checksum of its inputs.

use sha2::{Digest, Sha256};
use solidcraft_feature_tolerance::study::{Equation, Study};

use crate::schema::tolerance_study::{StudyConfiguration, StudyDefinition, StudyInputUsed};
use crate::{EngineError, Result, Session};

/// Raised when a change of the calculation gives other numbers for the same study.
pub(super) const CALCULATION_VERSION: u32 = 1;

/// The variables with the values used.
pub(super) fn used(definition: &StudyDefinition, study: &Study) -> Vec<StudyInputUsed> {
    let one = |(input, v): (&crate::schema::tolerance_study::StudyVariableInput, &solidcraft_feature_tolerance::study::Variable)| StudyInputUsed {
        variable: input.id.clone(),
        name: v.name.clone(),
        nominal: v.nominal,
        lower: v.limits.lower,
        upper: v.limits.upper,
    };
    definition.variables.iter().zip(&study.variables).map(one).collect()
}

/// The row of the configuration table `s`'s design is in, while it still matches it.
pub(super) fn configuration(s: &Session) -> Option<StudyConfiguration> {
    let row = s.doc.configs.active_row().filter(|_| s.doc.configuration_matches())?;
    Some(StudyConfiguration { id: row.id, name: row.name.clone() })
}

/// SHA-256 of all that decides the result: the calculation, and every number with the ids of its rows.
/// Names are left out: they change no number.
pub(super) fn checksum(definition: &StudyDefinition, study: &Study, targets: &[Option<f64>]) -> Result<String> {
    let internal = |why: String| EngineError::Internal("tolerance.study.evaluate".to_string(), why);
    let sizes: Vec<_> =
        definition.variables.iter().zip(&study.variables).map(|(input, v)| (&input.id, v.nominal, v.limits.lower, v.limits.upper)).collect();
    let measures = definition
        .measures
        .iter()
        .zip(&study.closing_dimensions)
        .zip(targets)
        .map(|((input, dimension), target)| {
            // A kind of equation that is added has to be part of the checksum too.
            let equation = match &dimension.equation {
                Equation::Linear(sum) => ("linear", sum.constant, sum.terms.iter().map(|t| (t.variable, t.coefficient)).collect::<Vec<_>>()),
                _ => return Err(internal("an equation without a checksum".to_string())),
            };
            Ok((&input.id, equation, dimension.requirement.map(|r| (r.min, r.max)), target))
        })
        .collect::<Result<Vec<_>>>()?;
    let text = serde_json::to_vec(&("worst_case", CALCULATION_VERSION, sizes, measures)).map_err(|e| internal(e.to_string()))?;
    Ok(Sha256::digest(text).iter().map(|byte| format!("{byte:02x}")).collect())
}
