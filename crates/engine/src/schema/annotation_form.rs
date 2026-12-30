//! Whether a size limits the form of its feature: what `sketch.dimension_tolerance` takes, and what
//! `annotation.list`, `annotation.standard` and `document.units` say of it.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use solidcraft_sketch::SizeForm;

/// What a size's limits say of the form.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SizeFormWord {
    /// The size's limits hold the form too (the envelope requirement, ASME's Rule #1).
    Envelope,
    /// The size's limits hold the size alone (independency).
    Independent,
}

impl From<SizeForm> for SizeFormWord {
    fn from(form: SizeForm) -> Self {
        match form {
            SizeForm::Envelope => SizeFormWord::Envelope,
            SizeForm::Independent => SizeFormWord::Independent,
        }
    }
}

impl From<SizeFormWord> for SizeForm {
    fn from(word: SizeFormWord) -> Self {
        match word {
            SizeFormWord::Envelope => SizeForm::Envelope,
            SizeFormWord::Independent => SizeForm::Independent,
        }
    }
}

/// Who says it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FormSource {
    /// The dimension itself: another standard doesn't change it.
    Dimension,
    /// The standard its component reads in, and it changes with that.
    Standard,
}

/// Whether a size limits the form of its feature.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct SizeFormResult {
    pub form: SizeFormWord,
    pub source: FormSource,
    /// Why it isn't checked whether that holds for this feature.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unchecked: Option<String>,
}

/// A toleranced size that means something else in the other standard, with the same numbers.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct FormChange {
    pub plane: u64,
    /// The dimension's constraint id.
    pub dimension: String,
    /// Its value and tolerance, as `annotation.list` gives them.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// What its limits say of the form from then on.
    pub form: SizeFormWord,
    /// Why it isn't checked whether that holds for this feature.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unchecked: Option<String>,
}
