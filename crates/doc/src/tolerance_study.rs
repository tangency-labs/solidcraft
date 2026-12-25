//! Saved tolerance studies (#36587): named dimensions with their limits, the closing dimensions
//! they add up to and what those must keep to.
//!
//! A record says where each nominal value comes from ([`NominalSource`]): a number, a design
//! parameter by name or a drawing dimension by its ids. The value itself is never saved, so a study
//! never answers with an old one. The calculation is [`solidcraft_feature_tolerance::study`]'s;
//! [`ToleranceStudy::study`] turns a record into its types. Lengths are in mm.
//!
//! A file is untrusted: [`deserialize`] refuses a list that breaks [`ToleranceStudy::validate`].
//! In a file a newer build saved that leaves the whole list out, and saving puts it back as it was
//! ([`crate::newer_file`]).

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Deserializer, Serialize};
use solidcraft_feature_tolerance::study::equation::MAX_TERMS;
use solidcraft_feature_tolerance::study::{
    self, ClosingDimension, Equation, Limits, Linear, MAX_CLOSING_DIMENSIONS, MAX_NAME, MAX_VARIABLES, Requirement, Study, Term, Variable,
};

use crate::drawing_view::Pose;
use crate::ids::ObjectId;
use crate::{DocError, Document, Result};

/// Most studies a design holds.
pub const MAX_STUDIES: usize = 200;
/// Most cases of one study: each builds a copy of the design to be evaluated.
pub const MAX_CASES: usize = 32;
/// Every saved number is below this, as command parameters are.
pub const MAX_VALUE: f64 = 1e9;

/// One saved study.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ToleranceStudy {
    pub id: ObjectId,
    pub name: String,
    pub variables: Vec<StudyVariable>,
    pub closing_dimensions: Vec<StudyClosing>,
    /// The other states of the design the study is checked in, besides the design as it is.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cases: Vec<StudyCase>,
}

/// A state of the design: a row of its configuration table, a position of its joints, or both. The
/// design never changes for it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StudyCase {
    /// Unique in its study.
    pub name: String,
    /// The row's id, so that a rename keeps it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub configuration: Option<u64>,
    #[serde(default, skip_serializing_if = "is_designed")]
    pub pose: Pose,
}

fn is_designed(pose: &Pose) -> bool {
    *pose == Pose::Designed
}

/// One input dimension.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StudyVariable {
    /// Unique in its study: equations name it by this.
    pub name: String,
    pub nominal: NominalSource,
    /// The allowed deviations from nominal, each with its sign.
    pub lower: f64,
    pub upper: f64,
}

/// Where a nominal value comes from.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NominalSource {
    /// A length in mm.
    Value(f64),
    /// A design parameter by name; a rename of the parameter is followed.
    Parameter(String),
    DrawingDimension(DrawingDimensionSource),
}

/// A dimension of one of the design's drawings.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DrawingDimensionSource {
    #[serde(with = "crate::ids")]
    pub drawing: u64,
    #[serde(with = "crate::ids")]
    pub dimension: u64,
    /// The member of a chain, baseline or ordinate dimension, from 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub member: Option<usize>,
}

/// A dimension that results from others.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StudyClosing {
    /// Unique in its study.
    pub name: String,
    pub equation: StudyEquation,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requirement: Option<StudyRequirement>,
}

/// How variables make up a closing dimension.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum StudyEquation {
    Linear { terms: Vec<StudyTerm> },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StudyTerm {
    /// The variable's name.
    pub variable: String,
    pub coefficient: f64,
}

/// The values a closing dimension may take.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct StudyRequirement {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<f64>,
}

impl NominalSource {
    /// The parameter it reads, if it reads one.
    #[must_use]
    pub fn parameter(&self) -> Option<&str> {
        match self {
            Self::Parameter(name) => Some(name),
            Self::Value(_) | Self::DrawingDimension(_) => None,
        }
    }
}

fn invalid(why: impl Into<String>) -> DocError {
    DocError::Invalid(why.into())
}

fn in_range(value: f64) -> bool {
    value.is_finite() && value.abs() < MAX_VALUE
}

impl ToleranceStudy {
    /// The study to evaluate, with `nominals` (mm) as its variables' values, in their order. A
    /// refusal names the row, counted from 0, and its name.
    pub fn study(&self, nominals: &[f64]) -> Result<Study> {
        if self.variables.len() > MAX_VARIABLES {
            return Err(invalid(study::StudyRefusal::TooManyVariables.to_string()));
        }
        if self.closing_dimensions.len() > MAX_CLOSING_DIMENSIONS {
            return Err(invalid(study::StudyRefusal::TooManyClosingDimensions.to_string()));
        }
        if nominals.len() != self.variables.len() {
            return Err(invalid("a study needs one nominal value a variable"));
        }
        let variables: Vec<Variable> =
            self.variables.iter().zip(nominals).map(|(v, n)| Variable::new(v.name.as_str(), *n, Limits { lower: v.lower, upper: v.upper })).collect();
        study::check_variables(&variables).map_err(|why| invalid(why.to_string()))?;
        let by_name: BTreeMap<&str, usize> = variables.iter().enumerate().map(|(i, v)| (v.name.as_str(), i)).collect();
        let closing_dimensions =
            self.closing_dimensions.iter().enumerate().map(|(i, closing)| closing.dimension(i, &by_name)).collect::<Result<Vec<_>>>()?;
        Ok(Study { variables, closing_dimensions })
    }

    /// The rules every saved study keeps: a name, counts and numbers within limits, unique row names,
    /// and equations that name the study's own variables. Whether its sources still exist is not
    /// among them: a study with a lost source stays, and says so when it is read.
    pub fn validate(&self) -> Result<()> {
        check_name(&self.name)?;
        check_cases(&self.cases)?;
        for (i, v) in self.variables.iter().take(MAX_VARIABLES).enumerate() {
            let refused = |why: &str| invalid(format!("{}: {why}", study::row("variables", i, &v.name)));
            match &v.nominal {
                NominalSource::Value(value) if !in_range(*value) => return Err(refused("`nominal` must be finite and below 1e9")),
                NominalSource::Parameter(name) if name.trim().is_empty() || name.chars().nth(MAX_NAME).is_some() => {
                    return Err(refused("`parameter` must be a parameter's name"));
                }
                _ => {}
            }
            if !in_range(v.lower) || !in_range(v.upper) {
                return Err(refused("the limits must be finite and below 1e9"));
            }
        }
        for (i, closing) in self.closing_dimensions.iter().take(MAX_CLOSING_DIMENSIONS).enumerate() {
            let refused = |why: String| invalid(format!("{}: {why}", study::row("closing_dimensions", i, &closing.name)));
            let StudyEquation::Linear { terms } = &closing.equation;
            if let Some(t) = terms.iter().take(MAX_TERMS).position(|t| !in_range(t.coefficient)) {
                return Err(refused(format!("terms[{t}]: `coefficient` must be finite and below 1e9")));
            }
            if closing.requirement.is_some_and(|r| [r.min, r.max].into_iter().flatten().any(|v| !in_range(v))) {
                return Err(refused("`requirement`: the limits must be finite and below 1e9".into()));
            }
        }
        // Evaluated with 0 for every value that is not known here: the remaining rules do not
        // depend on the nominal values, and the ranges above keep every sum finite.
        let nominals: Vec<f64> = self.variables.iter().map(|v| if let NominalSource::Value(value) = v.nominal { value } else { 0.0 }).collect();
        study::evaluate(&self.study(&nominals)?).map(|_| ()).map_err(|why| invalid(why.to_string()))
    }
}

impl StudyClosing {
    fn dimension(&self, index: usize, by_name: &BTreeMap<&str, usize>) -> Result<ClosingDimension> {
        let StudyEquation::Linear { terms } = &self.equation;
        let refused = |why: String| invalid(format!("{}: {why}", study::row("closing_dimensions", index, &self.name)));
        if terms.len() > MAX_TERMS {
            return Err(refused(format!("`terms` accepts at most {MAX_TERMS} items")));
        }
        let mut found = Vec::with_capacity(terms.len());
        for (i, term) in terms.iter().enumerate() {
            let &variable = by_name
                .get(term.variable.as_str())
                .ok_or_else(|| refused(format!("terms[{i}]: the study has no variable `{}`", study::shown(&term.variable))))?;
            found.push(Term { variable, coefficient: term.coefficient });
        }
        Ok(ClosingDimension {
            name: self.name.clone(),
            equation: Equation::Linear(Linear { terms: found }),
            requirement: self.requirement.map(|r| Requirement { min: r.min, max: r.max }),
        })
    }
}

/// The rules a study's cases keep. Whether the design still has their rows and joints is not among them.
pub fn check_cases(cases: &[StudyCase]) -> Result<()> {
    if cases.len() > MAX_CASES {
        return Err(invalid(format!("`cases` accepts at most {MAX_CASES} items")));
    }
    let mut seen = BTreeMap::new();
    for (i, case) in cases.iter().enumerate() {
        let refused = |why: String| invalid(format!("{}: {why}", study::row("cases", i, &case.name)));
        if case.name.trim().is_empty() || case.name.chars().nth(MAX_NAME).is_some() {
            return Err(refused(format!("`name` must have 1 to {MAX_NAME} characters")));
        }
        if let Some(first) = seen.insert(case.name.as_str(), i) {
            return Err(refused(format!("cases[{first}] has the same name")));
        }
        if case.configuration.is_none() && case.pose == Pose::Designed {
            return Err(refused("give `configuration`, `pose` or both".into()));
        }
        crate::drawing::view::check_pose(&case.pose).map_err(|e| match e {
            DocError::Invalid(why) => refused(why),
            other => refused(other.to_string()),
        })?;
    }
    Ok(())
}

/// A study's name: 1 to [`MAX_NAME`] characters, without control characters.
pub fn check_name(name: &str) -> Result<()> {
    if name.trim().is_empty() || name.chars().nth(MAX_NAME).is_some() || name.chars().any(char::is_control) {
        return Err(invalid(format!("a study's name is 1 to {MAX_NAME} characters, without control characters")));
    }
    Ok(())
}

/// Reads a design's studies and keeps their rules: a file that breaks them is refused, as one with
/// broken annotations is.
pub(crate) fn deserialize<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<Vec<ToleranceStudy>, D::Error> {
    use serde::de::Error;
    let studies = Vec::<ToleranceStudy>::deserialize(d)?;
    if studies.len() > MAX_STUDIES {
        return Err(D::Error::custom(format!("a design holds at most {MAX_STUDIES} tolerance studies")));
    }
    let mut ids = BTreeSet::new();
    for (i, study) in studies.iter().enumerate() {
        study.validate().map_err(|e| D::Error::custom(format!("tolerance_studies[{i}]: {e}")))?;
        if study.id == ObjectId::NIL || !ids.insert(study.id) {
            return Err(D::Error::custom(format!("tolerance_studies[{i}]: its id is used twice or is 0")));
        }
    }
    Ok(studies)
}

impl Document {
    /// Only tolerance studies changed, and perhaps [`Document::next_id`], which a new one takes its id
    /// from: a study reads the design and changes nothing in it, so there is nothing to evaluate. The
    /// same whole-Document proof as [`Document::differs_only_in_render`].
    pub fn differs_only_in_tolerance_studies(&self, previous: &Document) -> bool {
        self.tolerance_studies != previous.tolerance_studies && self.same_apart_from(previous, &[crate::DesignPart::ToleranceStudies])
    }

    /// The saved study `id`.
    pub fn tolerance_study(&self, id: ObjectId) -> Option<&ToleranceStudy> {
        self.tolerance_studies.iter().find(|s| s.id == id)
    }
}

#[cfg(test)]
#[path = "tolerance_study_tests.rs"]
mod tests;
