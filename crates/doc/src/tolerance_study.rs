//! Saved tolerance studies (#36587): variables with their limits, the measures (closing dimensions)
//! they add up to and what those must keep to.
//!
//! - **Ids.** Every row has an id that is permanent: equations refer to it, so a row is renamed or
//!   moved without touching them. Row ids are the study's own, a study's id is the design's.
//! - **Values.** A length is saved as text with its unit (`-0.3 mm`), so a change of the design's units
//!   changes no study. A nominal size is an expression, which may read parameters, or a drawing
//!   dimension ([`NominalSource`]). What a source gives is never saved: a study never answers with an
//!   old value.
//!
//! The calculation is [`solidcraft_feature_tolerance::study`]'s; [`ToleranceStudy::study`] turns a
//! record into its types, in mm.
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
use crate::expr::{self, Kind};
use crate::ids::ObjectId;
use crate::{DocError, Document, Result};

/// Most studies a design holds.
pub const MAX_STUDIES: usize = 200;
/// Most cases of one study.
pub const MAX_CASES: usize = 64;
/// Every saved length and factor is below this, as command parameters are.
pub const MAX_VALUE: f64 = 1e9;
/// Longest saved expression, in bytes.
pub const MAX_EXPRESSION: usize = 4096;
/// Longest row id, in characters.
pub const MAX_ID: usize = 64;

/// One saved study.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ToleranceStudy {
    pub id: ObjectId,
    pub name: String,
    pub variables: Vec<StudyVariable>,
    pub measures: Vec<StudyMeasure>,
    /// The study itself is the base case; each of these saves what differs from it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cases: Vec<StudyCase>,
}

/// A study in another state of the design, with other sizes, or both. What it does not name follows
/// the study. The design never changes for it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StudyCase {
    pub id: String,
    /// Unique among its study's cases.
    pub name: String,
    /// A row of the design's configuration table, by its id, so that a rename keeps it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub configuration: Option<u64>,
    #[serde(default, skip_serializing_if = "is_designed")]
    pub pose: Pose,
    /// At most one a variable.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub changes: Vec<CaseChange>,
}

/// What a case has instead of a variable's own values.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CaseChange {
    /// The variable's id.
    pub variable: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nominal: Option<NominalSource>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limits: Option<StudyLimits>,
}

fn is_designed(pose: &Pose) -> bool {
    *pose == Pose::Designed
}

/// One physical size that differs from build to build.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StudyVariable {
    pub id: String,
    /// Unique in its study.
    pub name: String,
    pub nominal: NominalSource,
    pub limits: StudyLimits,
}

/// Where a nominal size comes from.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NominalSource {
    /// A length: a typed value with its unit, a parameter, or a formula. A rename of a parameter is
    /// followed.
    Expression(String),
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

/// What the drawing allows.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StudyLimits {
    /// A size that does not vary.
    Exact,
    /// Deviations from the nominal size, each with its sign and unit.
    Deviations { lower: String, upper: String },
}

/// A dimension that results from the variables.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StudyMeasure {
    pub id: String,
    /// Unique among its study's measures.
    pub name: String,
    pub equation: StudyEquation,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requirement: Option<StudyRequirement>,
}

/// How variables make up a measure.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StudyEquation {
    /// The sum of the terms.
    Linear(Vec<StudyTerm>),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StudyTerm {
    /// The variable's id.
    pub variable: String,
    pub factor: f64,
}

/// The values a measure may take, each a length with its unit. A side left out is open.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StudyRequirement {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lower: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upper: Option<String>,
}

fn invalid(why: impl Into<String>) -> DocError {
    DocError::Invalid(why.into())
}

fn in_range(value: f64) -> bool {
    value.is_finite() && value.abs() < MAX_VALUE
}

/// A length in mm as a study saves it. The same number is read back.
#[must_use]
pub fn length_text(mm: f64) -> String {
    // `+ 0.0`: never `-0 mm`.
    format!("{} mm", mm + 0.0)
}

/// The mm of a saved length: a number with its unit, which reads no parameter.
pub fn length_mm(text: &str) -> Result<f64> {
    let shown = || study::shown(text);
    if text.len() > MAX_EXPRESSION {
        return Err(invalid(format!("a length has at most {MAX_EXPRESSION} bytes")));
    }
    let value = expr::eval_with_units_given(text, &|name| Err(DocError::Expr(format!("`{name}` is not a number"))))
        .filter(|v| v.kind() == Some(Kind::Length))
        .ok_or_else(|| invalid(format!("`{}` must be a length with its unit, such as `0.3 mm`", shown())))?;
    if in_range(value.v) { Ok(value.v) } else { Err(invalid(format!("`{}` must be finite and below 1e9 mm", shown()))) }
}

impl NominalSource {
    /// The names of the parameters it reads.
    #[must_use]
    pub fn parameters(&self) -> Vec<String> {
        match self {
            Self::Expression(text) => expr::references(text),
            Self::DrawingDimension(_) => Vec::new(),
        }
    }

    /// Whether it is a typed value: it reads nothing of the design.
    #[must_use]
    pub fn is_typed(&self) -> bool {
        matches!(self, Self::Expression(_)) && self.parameters().is_empty()
    }

    fn check(&self) -> Result<()> {
        match self {
            Self::Expression(text) if text.trim().is_empty() => Err(invalid("`nominal` must not be empty")),
            Self::Expression(text) if text.len() > MAX_EXPRESSION => Err(invalid(format!("an expression has at most {MAX_EXPRESSION} bytes"))),
            Self::Expression(_) | Self::DrawingDimension(_) => Ok(()),
        }
    }
}

impl StudyLimits {
    /// Limits given in mm.
    #[must_use]
    pub fn from_mm(limits: Limits) -> Self {
        if limits.lower == 0.0 && limits.upper == 0.0 {
            return Self::Exact;
        }
        Self::Deviations { lower: length_text(limits.lower), upper: length_text(limits.upper) }
    }

    pub fn mm(&self) -> Result<Limits> {
        match self {
            Self::Exact => Ok(Limits::default()),
            Self::Deviations { lower, upper } => Ok(Limits { lower: length_mm(lower)?, upper: length_mm(upper)? }),
        }
    }
}

impl StudyRequirement {
    #[must_use]
    pub fn from_mm(requirement: Requirement) -> Self {
        Self { lower: requirement.min.map(length_text), upper: requirement.max.map(length_text) }
    }

    pub fn mm(&self) -> Result<Requirement> {
        let read = |side: &Option<String>| side.as_deref().map(length_mm).transpose();
        Ok(Requirement { min: read(&self.lower)?, max: read(&self.upper)? })
    }
}

/// `result` with the row it is about.
fn in_row<T>(result: Result<T>, list: &str, index: usize, name: &str) -> Result<T> {
    result.map_err(|e| {
        let why = if let DocError::Invalid(why) = e { why } else { e.to_string() };
        invalid(format!("{}: {why}", study::row(list, index, name)))
    })
}

impl ToleranceStudy {
    /// The study to evaluate, with `nominals` (mm) as its variables' sizes, in their order. A
    /// refusal names the row, counted from 0, and its name.
    pub fn study(&self, nominals: &[f64]) -> Result<Study> {
        if self.variables.len() > MAX_VARIABLES {
            return Err(invalid(study::StudyRefusal::TooManyVariables.to_string()));
        }
        if self.measures.len() > MAX_CLOSING_DIMENSIONS {
            return Err(invalid(study::StudyRefusal::TooManyClosingDimensions.to_string()));
        }
        if nominals.len() != self.variables.len() {
            return Err(invalid("a study needs one nominal size a variable"));
        }
        let variables = self
            .variables
            .iter()
            .zip(nominals)
            .enumerate()
            .map(|(i, (v, nominal))| Ok(Variable::new(v.name.as_str(), *nominal, in_row(v.limits.mm(), "variables", i, &v.name)?)))
            .collect::<Result<Vec<_>>>()?;
        study::check_variables(&variables).map_err(|why| invalid(why.to_string()))?;
        let by_id: BTreeMap<&str, usize> = self.variables.iter().enumerate().map(|(i, v)| (v.id.as_str(), i)).collect();
        let closing_dimensions = self
            .measures
            .iter()
            .enumerate()
            .map(|(i, m)| in_row(m.dimension(&by_id), "closing_dimensions", i, &m.name))
            .collect::<Result<Vec<_>>>()?;
        Ok(Study { variables, closing_dimensions })
    }

    /// The rules every saved study keeps: a name, counts and numbers within limits, unique ids and
    /// names, and equations over the study's own variables. Whether its sources still exist is not
    /// among them: a study with a lost source stays, and says so when it is read.
    pub fn validate(&self) -> Result<()> {
        check_name(&self.name)?;
        let mut ids = BTreeSet::new();
        for (i, v) in self.variables.iter().take(MAX_VARIABLES).enumerate() {
            in_row(check_id(&v.id, &mut ids).and_then(|()| v.nominal.check()), "variables", i, &v.name)?;
        }
        for (i, m) in self.measures.iter().take(MAX_CLOSING_DIMENSIONS).enumerate() {
            in_row(check_id(&m.id, &mut ids), "closing_dimensions", i, &m.name)?;
        }
        if self.cases.len() > MAX_CASES {
            return Err(invalid(format!("`cases` accepts at most {MAX_CASES} items")));
        }
        let mut names = BTreeMap::new();
        for (i, case) in self.cases.iter().enumerate() {
            in_row(check_id(&case.id, &mut ids).and_then(|()| self.check_case(case)), "cases", i, &case.name)?;
            if let Some(first) = names.insert(case.name.as_str(), i) {
                return in_row(Err(invalid(format!("cases[{first}] has the same name"))), "cases", i, &case.name);
            }
        }
        self.check_numbers()
    }

    /// Evaluates with 0 for every nominal size: the rules it checks do not depend on them, and the
    /// caps on numbers keep every sum finite.
    fn check_numbers(&self) -> Result<()> {
        study::evaluate(&self.study(&vec![0.0; self.variables.len()])?).map(|_| ()).map_err(|why| invalid(why.to_string()))
    }

    /// The rules of a case. Whether the design still has its row and joints is not among them.
    fn check_case(&self, case: &StudyCase) -> Result<()> {
        if case.name.trim().is_empty() || case.name.chars().nth(MAX_NAME).is_some() {
            return Err(invalid(format!("`name` must have 1 to {MAX_NAME} characters")));
        }
        crate::drawing::view::check_pose(&case.pose)?;
        let mut changed = BTreeSet::new();
        for (i, change) in case.changes.iter().take(MAX_VARIABLES + 1).enumerate() {
            let shown = study::shown(&change.variable);
            if !self.variables.iter().any(|v| v.id == change.variable) {
                return Err(invalid(format!("changes[{i}]: the study has no variable `{shown}`")));
            }
            if !changed.insert(change.variable.as_str()) {
                return Err(invalid(format!("changes[{i}]: variable `{shown}` is changed twice")));
            }
            if change.nominal.is_none() && change.limits.is_none() {
                return Err(invalid(format!("changes[{i}]: give variable `{shown}` a nominal size, limits or both")));
            }
            change.nominal.as_ref().map_or(Ok(()), NominalSource::check)?;
        }
        self.in_case(case).check_numbers()
    }

    /// The study with the values `case` puts in place of its own, and no cases.
    #[must_use]
    pub fn in_case(&self, case: &StudyCase) -> Self {
        let mut variables = self.variables.clone();
        for change in &case.changes {
            let Some(v) = variables.iter_mut().find(|v| v.id == change.variable) else { continue };
            if let Some(nominal) = &change.nominal {
                v.nominal = nominal.clone();
            }
            if let Some(limits) = &change.limits {
                v.limits = limits.clone();
            }
        }
        Self { id: self.id, name: self.name.clone(), variables, measures: self.measures.clone(), cases: Vec::new() }
    }

    /// Every nominal source it reads, each with the row that holds it as messages call it.
    pub fn sources(&self) -> impl Iterator<Item = (String, &NominalSource)> {
        let name = |id: &str| self.variables.iter().find(|v| v.id == id).map_or_else(|| id.to_string(), |v| v.name.clone());
        let changed = move |case: &'_ StudyCase, id: &str| format!("{}, case {}", name(id), case.name);
        self.variables.iter().map(|v| (v.name.clone(), &v.nominal)).chain(
            self.cases
                .iter()
                .flat_map(move |c| c.changes.iter().map(move |change| (c, change)))
                .filter_map(move |(c, change)| Some((changed(c, &change.variable), change.nominal.as_ref()?))),
        )
    }

    /// The same sources, to rewrite.
    pub(crate) fn sources_mut(&mut self) -> impl Iterator<Item = &mut NominalSource> {
        let changed = self.cases.iter_mut().flat_map(|c| &mut c.changes).filter_map(|change| change.nominal.as_mut());
        self.variables.iter_mut().map(|v| &mut v.nominal).chain(changed)
    }

    /// The ids its rows have.
    pub fn row_ids(&self) -> impl Iterator<Item = &str> {
        self.variables
            .iter()
            .map(|v| v.id.as_str())
            .chain(self.measures.iter().map(|m| m.id.as_str()))
            .chain(self.cases.iter().map(|c| c.id.as_str()))
    }
}

impl StudyMeasure {
    fn dimension(&self, by_id: &BTreeMap<&str, usize>) -> Result<ClosingDimension> {
        let StudyEquation::Linear(terms) = &self.equation;
        if terms.len() > MAX_TERMS {
            return Err(invalid(format!("`terms` accepts at most {MAX_TERMS} items")));
        }
        let mut found = Vec::with_capacity(terms.len());
        for (i, term) in terms.iter().enumerate() {
            let &variable = by_id
                .get(term.variable.as_str())
                .ok_or_else(|| invalid(format!("terms[{i}]: the study has no variable `{}`", study::shown(&term.variable))))?;
            if !in_range(term.factor) {
                return Err(invalid(format!("terms[{i}]: `coefficient` must be finite and below 1e9")));
            }
            found.push(Term { variable, coefficient: term.factor });
        }
        Ok(ClosingDimension {
            name: self.name.clone(),
            equation: Equation::Linear(Linear { terms: found }),
            requirement: match &self.requirement {
                Some(r) => Some(
                    r.mm().map_err(|e| invalid(format!("`requirement`: {}", if let DocError::Invalid(why) = e { why } else { e.to_string() })))?,
                ),
                None => None,
            },
        })
    }
}

/// A row's id: 1 to [`MAX_ID`] letters, digits, `_` and `-`, once in its study.
fn check_id<'a>(id: &'a str, ids: &mut BTreeSet<&'a str>) -> Result<()> {
    if id.is_empty() || id.len() > MAX_ID || !id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-') {
        return Err(invalid(format!("`id` must have 1 to {MAX_ID} letters, digits, `_` or `-`")));
    }
    if ids.insert(id) { Ok(()) } else { Err(invalid(format!("the id `{id}` is used twice in the study"))) }
}

/// An id for a new row called `name`, readable where the name allows it, that `taken` does not hold.
#[must_use]
pub fn row_id(name: &str, taken: &BTreeSet<String>) -> String {
    let words: Vec<String> = name.split(|c: char| !c.is_ascii_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_ascii_lowercase).collect();
    let mut base: String = words.join("_").chars().take(MAX_ID / 2).collect();
    if base.is_empty() {
        base = "row".into();
    }
    if !taken.contains(&base) {
        return base;
    }
    // One candidate more than there are ids, so one of them is free.
    (2..taken.len() + 3).map(|n| format!("{base}_{n}")).find(|id| !taken.contains(id)).unwrap_or(base)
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

    /// The parameter names saved studies read. A name stays reserved while a study reads it, also
    /// when its parameter is gone with its feature: a new dimension that took the name `d5` would
    /// otherwise become the study's without anybody saying so.
    pub(crate) fn tolerance_study_parameters(&self) -> impl Iterator<Item = String> + '_ {
        self.tolerance_studies.iter().flat_map(ToleranceStudy::sources).flat_map(|(_, source)| source.parameters())
    }
}

#[cfg(test)]
#[path = "tolerance_study_tests.rs"]
mod tests;
