//! Saved tolerance studies (#36587): variables with their limits, the measures (closing dimensions)
//! they add up to and what those must keep to.
//!
//! A record is the definition `tolerance.study.evaluate` takes (#36586), as its author gave it. Every
//! length is an expression: a value with its unit (`-0.3 mm`), a design parameter or a formula. A
//! number without a unit is in mm, whatever unit the design is in. What an expression or a drawing
//! dimension comes to is never saved, and no result is: a study never answers with an old value.
//!
//! Rows have ids that are permanent and the study's own: equations name variables by them, so a row is
//! renamed or moved without touching an equation. The study's id is the design's.
//!
//! A file is untrusted: [`deserialize`] refuses a list that breaks [`ToleranceStudy::validate`].
//! In a file a newer build saved that leaves the whole list out, and saving puts it back as it was
//! ([`crate::newer_file`]).

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Deserializer, Serialize};
use solidcraft_feature_tolerance::study::equation::MAX_TERMS;
use solidcraft_feature_tolerance::study::{MAX_CLOSING_DIMENSIONS, MAX_NAME, MAX_VARIABLES, StudyRefusal, measure, row, shown};

use crate::ids::ObjectId;
use crate::{DocError, Document, Result, expr};

/// Most studies a design holds.
pub const MAX_STUDIES: usize = 200;
/// Longest expression, in bytes.
pub const MAX_EXPRESSION: usize = 4096;

/// One saved study.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ToleranceStudy {
    pub id: ObjectId,
    pub name: String,
    pub variables: Vec<StudyVariable>,
    pub measures: Vec<StudyMeasure>,
}

/// One physical size that differs from build to build.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StudyVariable {
    pub id: String,
    /// Unique in its study. None: the id is its name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub nominal: NominalSource,
    pub limits: StudyLimits,
}

/// Where a nominal size comes from.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NominalSource {
    /// A length expression.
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

/// Two length expressions, the lower one first.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LengthPair {
    pub lower: String,
    pub upper: String,
}

/// What the drawing allows.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StudyLimits {
    /// Deviations from the nominal size, each with its sign.
    Deviations(LengthPair),
    /// The smallest and the largest size.
    Sizes(LengthPair),
    /// The size does not vary.
    Exact,
}

/// A dimension that results from the variables.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StudyMeasure {
    pub id: String,
    /// Unique among its study's measures. None: the id is its name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub equation: StudyEquation,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requirement: Option<StudyRequirement>,
    /// A label for a round fit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reading: Option<StudyReading>,
}

/// `constant` plus the sum of the `linear` rows.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StudyEquation {
    pub linear: Vec<StudyTerm>,
    /// A length expression.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub constant: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StudyTerm {
    /// The variable's id.
    pub variable: String,
    pub factor: f64,
}

/// The values a measure may take and the one aimed at, each a length expression. A side left out is
/// open.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct StudyRequirement {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lower: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upper: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
}

/// Whether a round fit is read across its diameter or its radius.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StudyReading {
    Diametral,
    Radial,
}

fn invalid(why: impl Into<String>) -> DocError {
    DocError::Invalid(why.into())
}

/// `result` with the row it is about.
fn at<T>(result: Result<T>, place: &str) -> Result<T> {
    result.map_err(|e| invalid(format!("{place}: {}", if let DocError::Invalid(why) = e { why } else { e.to_string() })))
}

fn check_text(text: &str) -> Result<()> {
    if text.trim().is_empty() || text.len() > MAX_EXPRESSION {
        return Err(invalid(format!("a length is an expression of 1 to {MAX_EXPRESSION} bytes, such as `30 mm`")));
    }
    Ok(())
}

/// An id or a name: 1 to [`MAX_NAME`] characters, not all blank.
fn check_word(what: &str, text: &str) -> Result<()> {
    if text.trim().is_empty() || text.chars().nth(MAX_NAME).is_some() {
        return Err(invalid(format!("`{what}` must have 1 to {MAX_NAME} characters")));
    }
    Ok(())
}

/// The ids and names a list has so far.
#[derive(Default)]
struct Taken<'a> {
    ids: BTreeSet<&'a str>,
    names: BTreeSet<&'a str>,
}

impl<'a> Taken<'a> {
    fn take(&mut self, id: &'a str, name: &'a str) -> Result<()> {
        check_word("id", id)?;
        check_word("name", name)?;
        if !self.ids.insert(id) {
            return Err(invalid(format!("another one has the id `{id}`")));
        }
        if self.names.insert(name) { Ok(()) } else { Err(invalid("another one has the same name")) }
    }
}

impl StudyVariable {
    /// What messages and replies call it.
    #[must_use]
    pub fn shown_name(&self) -> &str {
        self.name.as_deref().unwrap_or(&self.id).trim()
    }
}

impl StudyMeasure {
    /// What messages and replies call it.
    #[must_use]
    pub fn shown_name(&self) -> &str {
        self.name.as_deref().unwrap_or(&self.id).trim()
    }

    /// Its length expressions.
    #[must_use]
    pub fn texts(&self) -> Vec<&str> {
        let r = self.requirement.as_ref();
        [&self.equation.constant]
            .into_iter()
            .chain(r.into_iter().flat_map(|r| [&r.lower, &r.upper, &r.target]))
            .flatten()
            .map(String::as_str)
            .collect()
    }

    fn check(&self, variables: &BTreeSet<&str>) -> Result<()> {
        match self.equation.linear.len() {
            0 => return Err(invalid("the equation must have at least 1 row")),
            1..=MAX_TERMS => {}
            _ => return Err(invalid(format!("the equation accepts at most {MAX_TERMS} rows"))),
        }
        for (i, term) in self.equation.linear.iter().enumerate() {
            let place = format!("row {}", i.saturating_add(1));
            if !variables.contains(term.variable.as_str()) {
                return Err(invalid(format!("{place}: variable `{}` is not defined in this study", shown(&term.variable))));
            }
            if !term.factor.is_finite() || term.factor == 0.0 {
                return Err(invalid(format!("{place}: the factor must be finite and non-zero")));
            }
        }
        if self.requirement.as_ref().is_some_and(|r| *r == StudyRequirement::default()) {
            return Err(invalid("`requirement`: give a lower limit, an upper limit or both"));
        }
        self.texts().into_iter().try_for_each(check_text)
    }
}

impl NominalSource {
    /// Its length expression, if it is one.
    #[must_use]
    pub fn text(&self) -> Option<&str> {
        match self {
            Self::Expression(text) => Some(text),
            Self::DrawingDimension(_) => None,
        }
    }
}

impl StudyLimits {
    /// Its length expressions.
    #[must_use]
    pub fn texts(&self) -> Vec<&str> {
        match self {
            Self::Deviations(pair) | Self::Sizes(pair) => vec![&pair.lower, &pair.upper],
            Self::Exact => Vec::new(),
        }
    }

    fn texts_mut(&mut self) -> Vec<&mut String> {
        match self {
            Self::Deviations(pair) | Self::Sizes(pair) => vec![&mut pair.lower, &mut pair.upper],
            Self::Exact => Vec::new(),
        }
    }
}

impl ToleranceStudy {
    /// The rules every saved study keeps: counts and text lengths within limits, ids and names once,
    /// and equations over the study's own variables. What its expressions and drawing dimensions come
    /// to is not among them: a study with a lost source stays, and says so when it is read.
    pub fn validate(&self) -> Result<()> {
        check_name(&self.name)?;
        match self.variables.len() {
            0 => return Err(invalid(StudyRefusal::NoVariables.to_string())),
            1..=MAX_VARIABLES => {}
            _ => return Err(invalid(StudyRefusal::TooManyVariables.to_string())),
        }
        match self.measures.len() {
            0 => return Err(invalid(StudyRefusal::NoClosingDimensions.to_string())),
            1..=MAX_CLOSING_DIMENSIONS => {}
            _ => return Err(invalid(StudyRefusal::TooManyClosingDimensions.to_string())),
        }
        let mut taken = Taken::default();
        for (i, v) in self.variables.iter().enumerate() {
            let texts = || v.nominal.text().into_iter().chain(v.limits.texts());
            at(taken.take(&v.id, v.shown_name()).and_then(|()| texts().try_for_each(check_text)), &row(i, v.shown_name()))?;
        }
        let (variables, mut taken) = (taken.ids, Taken::default());
        for (i, m) in self.measures.iter().enumerate() {
            at(taken.take(&m.id, m.shown_name()).and_then(|()| m.check(&variables)), &measure(i, m.shown_name()))?;
        }
        Ok(())
    }

    /// Its length expressions, each with the name of the row that holds it.
    #[must_use]
    pub fn texts(&self) -> Vec<(String, &str)> {
        let mut texts = Vec::new();
        for v in &self.variables {
            texts.extend(v.nominal.text().into_iter().chain(v.limits.texts()).map(|text| (v.shown_name().to_owned(), text)));
        }
        for m in &self.measures {
            texts.extend(m.texts().into_iter().map(|text| (m.shown_name().to_owned(), text)));
        }
        texts
    }

    /// The same expressions, to rewrite.
    pub(crate) fn texts_mut(&mut self) -> Vec<&mut String> {
        let mut texts = Vec::new();
        for v in &mut self.variables {
            if let NominalSource::Expression(text) = &mut v.nominal {
                texts.push(text);
            }
            texts.extend(v.limits.texts_mut());
        }
        for m in &mut self.measures {
            texts.extend(&mut m.equation.constant);
            if let Some(StudyRequirement { lower, upper, target }) = &mut m.requirement {
                texts.extend([lower, upper, target].into_iter().flatten());
            }
        }
        texts
    }

    /// The rows whose expressions read parameter `name`, each once.
    pub(crate) fn readers(&self, name: &str) -> Vec<String> {
        let mut rows: Vec<String> = Vec::new();
        for (row, text) in self.texts() {
            if !rows.contains(&row) && expr::references(text).iter().any(|r| r == name) {
                rows.push(row);
            }
        }
        rows
    }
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
    let mut ids = BTreeMap::new();
    for (i, study) in studies.iter().enumerate() {
        study.validate().map_err(|e| D::Error::custom(format!("tolerance_studies[{i}]: {e}")))?;
        if study.id == ObjectId::NIL || ids.insert(study.id, i).is_some() {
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

    /// The parameter names saved studies read. The names SolidCraft makes (`d5`) skip them, also when the
    /// parameter is gone with its feature: a new dimension that took the name would otherwise become the
    /// study's without anybody saying so. A parameter named so by hand is read by the study again.
    pub(crate) fn tolerance_study_parameters(&self) -> impl Iterator<Item = String> + '_ {
        self.tolerance_studies.iter().flat_map(ToleranceStudy::texts).flat_map(|(_, text)| expr::references(text))
    }
}

#[cfg(test)]
#[path = "tolerance_study_tests.rs"]
mod tests;
