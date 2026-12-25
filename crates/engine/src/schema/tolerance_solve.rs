//! Contract and reply types for `tolerance.study.solve` in `cmd/tolerance_solve.rs` (#36610).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::tolerance_study::{StudyClosingInput, StudyVariableInput};

/// The values a setting can take.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum SolveAvailable {
    /// These values, such as the shims in stock.
    List {
        /// 1 to 1000 values in mm.
        values: Vec<f64>,
    },
    /// `from`, `from + step` and so on, up to `to`: 1000 values at most.
    Steps {
        /// First value in mm.
        from: f64,
        /// Last value in mm. Tried only when a whole number of steps reaches it.
        to: f64,
        /// Distance between two values in mm, above 0.
        step: f64,
    },
}

/// What to find, and for which variable.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(tag = "find", rename_all = "snake_case", deny_unknown_fields)]
pub enum SolveInput {
    /// The one nominal value that serves every assembly. The variable's own tolerance counts
    /// around it; the `nominal` it has in the study does not count.
    Setting {
        /// The name of one of the study's variables.
        variable: String,
        /// The name of the closing dimension whose requirement counts. Default: the only one.
        #[serde(default)]
        closing_dimension: Option<String>,
        /// The values it can take. Default: any.
        #[serde(default)]
        available: Option<SolveAvailable>,
    },
    /// How far the variable must adjust when it is set anew in each assembly. Its own tolerance is
    /// the setting error; the `nominal` it has in the study does not count.
    Travel {
        /// The name of one of the study's variables.
        variable: String,
        /// The name of the closing dimension whose requirement counts. Default: the only one.
        #[serde(default)]
        closing_dimension: Option<String>,
    },
    /// The tolerance the variable may have at its `nominal`. The tolerance it has in the study does
    /// not count.
    Tolerance {
        /// The name of one of the study's variables.
        variable: String,
        /// The name of the closing dimension whose requirement counts. Default: the only one.
        #[serde(default)]
        closing_dimension: Option<String>,
    },
}

/// `tolerance.study.solve`: one variable of a study, worked out from the requirement of a closing
/// dimension in the worst case. Nothing is changed.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct ToleranceSolveParams {
    /// 1 to 256 input dimensions.
    pub variables: Vec<StudyVariableInput>,
    /// 1 to 64 closing dimensions. Only the one solved for plays a part, and it needs a requirement.
    pub closing_dimensions: Vec<StudyClosingInput>,
    /// The question.
    pub solve: SolveInput,
}

/// One available value.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SolveChoice {
    /// The value in mm.
    pub value: f64,
    /// Whether the closing dimension keeps to its requirement with it.
    pub works: bool,
    /// The closing dimension's smallest value with it, in mm.
    pub min: f64,
    /// The closing dimension's largest value with it, in mm.
    pub max: f64,
    /// How far it passes the requirement, in mm, on its worse side. Absent when it works.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub misses_by: Option<f64>,
}

/// The answer, by what was asked.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(tag = "find", rename_all = "snake_case")]
pub enum SolveAnswer {
    /// The values that work, available or not.
    Setting {
        /// Smallest value in mm. Absent when there is none or no lower end.
        #[serde(skip_serializing_if = "Option::is_none")]
        min: Option<f64>,
        /// Largest value in mm. Absent when there is none or no upper end.
        #[serde(skip_serializing_if = "Option::is_none")]
        max: Option<f64>,
        /// The value to take in mm: the middle one, the one at the limit when the other side is
        /// open, or the nearest choice to it. When none works, the one that misses least.
        best: f64,
        /// One entry an available value, in the order given. Empty when the request gave none.
        choices: Vec<SolveChoice>,
    },
    /// The shortest way that serves.
    Travel {
        /// Whether it must adjust at all. False when one fixed value serves every assembly.
        needed: bool,
        /// Smallest value it must reach, in mm. Absent when none is needed or none serves.
        #[serde(skip_serializing_if = "Option::is_none")]
        from: Option<f64>,
        /// Largest value it must reach, in mm. Absent when none is needed or none serves.
        #[serde(skip_serializing_if = "Option::is_none")]
        to: Option<f64>,
        /// From one to the other in mm; 0 when it need not adjust. Absent when none serves.
        #[serde(skip_serializing_if = "Option::is_none")]
        length: Option<f64>,
    },
    /// What the variable may deviate from its nominal value.
    Tolerance {
        /// The largest `±` tolerance in mm. Absent when none is possible.
        #[serde(skip_serializing_if = "Option::is_none")]
        symmetric: Option<f64>,
        /// The highest upper deviation in mm. Absent when none is possible or it is not limited.
        #[serde(skip_serializing_if = "Option::is_none")]
        plus: Option<f64>,
        /// The lowest lower deviation in mm, with its sign. Absent when none is possible or it is
        /// not limited.
        #[serde(skip_serializing_if = "Option::is_none")]
        minus: Option<f64>,
        /// Only when none is possible: whether another nominal value would leave some. False when
        /// the other variables alone are too wide.
        #[serde(skip_serializing_if = "Option::is_none")]
        fits_when_moved: Option<bool>,
    },
}

/// `tolerance.study.solve`'s reply.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ToleranceSolveReply {
    /// Whether the requirement can be met this way.
    pub possible: bool,
    /// When not: how far the best answer still passes the requirement, in mm, on its worse side.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub misses_by: Option<f64>,
    /// The variable solved for.
    pub variable: String,
    /// The closing dimension whose requirement counts.
    pub closing_dimension: String,
    /// The answer.
    pub answer: SolveAnswer,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
