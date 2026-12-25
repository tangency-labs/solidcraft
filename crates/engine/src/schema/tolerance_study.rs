//! Contract and reply types for `tolerance.study.evaluate` in `cmd/tolerance_study.rs` (#36586).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// What a variable's numbers are in.
#[derive(Debug, Clone, Copy, Default, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StudyUnit {
    /// A length in mm.
    #[default]
    Mm,
    /// An angle in degrees, for the turns of a `chain`. At most two whole turns either way.
    Deg,
}

/// One dimension of a part, with its limits.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StudyVariableInput {
    /// Unique name, by which equations and the reply refer to this variable (at most 200 characters).
    pub name: String,
    /// Nominal size in `unit`.
    pub nominal: f64,
    /// What this variable's numbers are in. Default: `mm`.
    #[serde(default)]
    pub unit: StudyUnit,
    /// Symmetric tolerance `±t` in `unit` (non-negative). Cannot be combined with `plus` or `minus`.
    #[serde(default)]
    #[schemars(range(min = 0.0))]
    pub tolerance: Option<f64>,
    /// Upper deviation in `unit`, with its sign. Default: 0. Must not be below `minus`.
    #[serde(default)]
    pub plus: Option<f64>,
    /// Lower deviation in `unit`, with its sign (`-0.05`). Default: 0.
    #[serde(default)]
    pub minus: Option<f64>,
}

/// One term of a linear equation.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StudyTermInput {
    /// The name of one of the study's variables, a length.
    pub variable: String,
    /// The factor the variable is taken with. Default: 1. Use -1 for a dimension that closes the
    /// gap. Must be finite and non-zero.
    #[serde(default)]
    pub coefficient: Option<f64>,
}

/// One step of a chain, in the frame the step before it leaves. The first starts at the origin.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum StudyLinkInput {
    /// Moves along an axis by a length.
    Shift {
        /// The name of one of the study's variables, a length.
        variable: String,
        /// The direction [x, y, z] in the current frame; its length does not matter. Default: [1, 0, 0].
        #[serde(default)]
        axis: Option<[f64; 3]>,
    },
    /// Turns the frame about an axis through the current point, right-handed.
    Turn {
        /// The name of one of the study's variables, an angle.
        variable: String,
        /// The axis [x, y, z] in the current frame; its length does not matter. Default: [0, 0, 1], a
        /// turn in the xy plane.
        #[serde(default)]
        axis: Option<[f64; 3]>,
    },
}

/// The length read at a chain's end.
#[derive(Debug, Clone, Copy, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum StudyMeasureInput {
    /// The end's distance from the chain's start.
    Distance {},
    /// The end's coordinate along a direction of the frame the chain starts in.
    Along {
        /// The direction [x, y, z]; its length does not matter.
        direction: [f64; 3],
    },
}

/// How variables make up a closing dimension.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum StudyEquationInput {
    /// The sum of the terms, each a variable times its coefficient.
    Linear {
        /// 1 to 256 terms. A variable named twice is one dimension: its coefficients add up.
        terms: Vec<StudyTermInput>,
    },
    /// A run of shifts and turns, in a plane or in space, and a length read at its end.
    Chain {
        /// 1 to 256 links over at most 64 variables. A variable named twice is one dimension.
        links: Vec<StudyLinkInput>,
        /// What is read at the end.
        measure: StudyMeasureInput,
    },
}

/// The values a closing dimension may take. Give `min`, `max` or both; reaching a limit meets it.
#[derive(Debug, Clone, Copy, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StudyRequirement {
    /// Smallest allowed value in mm. Default: no lower limit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min: Option<f64>,
    /// Largest allowed value in mm. Default: no upper limit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<f64>,
}

/// A dimension that results from others, such as a gap.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StudyClosingInput {
    /// Unique name of this closing dimension (at most 200 characters).
    pub name: String,
    /// How it is made up of the variables.
    pub equation: StudyEquationInput,
    /// What it must keep to. Default: nothing; it is then evaluated and not checked.
    #[serde(default)]
    pub requirement: Option<StudyRequirement>,
}

/// `tolerance.study.evaluate`: nominal value and worst case of closing dimensions, checked against
/// both limits of their requirements.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct ToleranceStudyParams {
    /// 1 to 256 input dimensions.
    pub variables: Vec<StudyVariableInput>,
    /// 1 to 64 dimensions to evaluate.
    pub closing_dimensions: Vec<StudyClosingInput>,
}

/// Where a dimension is in its limits.
#[derive(Debug, Clone, Copy, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StudyVariableLimit {
    /// Nominal plus `minus`.
    Lower,
    /// Nominal plus `plus`.
    Upper,
    /// Between its limits, where a turn has its extreme.
    Inside,
}

/// A limit of a requirement.
#[derive(Debug, Clone, Copy, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StudyRequirementLimit {
    /// The requirement's `min`.
    Min,
    /// The requirement's `max`.
    Max,
}

/// What one variable adds to a closing dimension.
#[derive(Debug, Serialize, JsonSchema)]
pub struct StudyContribution {
    /// The variable's name.
    pub variable: String,
    /// How far the closing dimension moves for each mm of the variable, at nominal. In mm per radian for an angle.
    pub sensitivity: f64,
    /// How far the variable moves it from nominal to its minimum, in mm. In a `chain`: what the variable
    /// does alone, so these need not add up to the whole way.
    pub to_min: f64,
    /// The same towards its maximum.
    pub to_max: f64,
    /// The variable's size where the closing dimension is at its minimum, in the variable's unit.
    pub at_min: f64,
    /// The variable's size where the closing dimension is at its maximum, in the variable's unit.
    pub at_max: f64,
}

/// One variable behind a violated limit.
#[derive(Debug, Serialize, JsonSchema)]
pub struct StudyCause {
    /// The variable's name.
    pub variable: String,
    /// Where in its own limits the variable is in this worst case.
    pub at: StudyVariableLimit,
    /// The variable's size there, in its unit.
    pub size: f64,
    /// How far it moves the closing dimension from nominal, in mm, with its sign.
    pub shift: f64,
}

/// A limit of the requirement that the worst case passes.
#[derive(Debug, Serialize, JsonSchema)]
pub struct StudyViolation {
    /// Which limit.
    pub limit: StudyRequirementLimit,
    /// The limit's value in mm.
    pub required: f64,
    /// The worst value on that side in mm that is known to be reached.
    pub actual: f64,
    /// How far `actual` is past `required`, in mm, above 0.
    pub by: f64,
    /// Whether the nominal value is past the limit too, so that tighter tolerances alone cannot
    /// meet it.
    pub nominal_outside: bool,
    /// The variables whose tolerance moves the closing dimension towards this limit, the largest
    /// move first. Empty when only the nominal value is wrong.
    pub causes: Vec<StudyCause>,
}

/// A limit of the requirement that is neither proved kept nor shown passed. It counts as not met.
#[derive(Debug, Serialize, JsonSchema)]
pub struct StudyUndecided {
    /// Which limit.
    pub limit: StudyRequirementLimit,
    /// The limit's value in mm.
    pub required: f64,
    /// The worst value on that side in mm that is known to be reached. It keeps the limit.
    pub reached: f64,
    /// The value on that side in mm that is proved not to be passed. It is past the limit.
    pub proved: f64,
}

/// Values a closing dimension is known to reach.
#[derive(Debug, Serialize, JsonSchema)]
pub struct StudyReached {
    /// The smallest, in mm.
    pub min: f64,
    /// The largest, in mm.
    pub max: f64,
}

/// One evaluated closing dimension.
#[derive(Debug, Serialize, JsonSchema)]
pub struct StudyClosingReport {
    /// Its name.
    pub name: String,
    /// Its value in mm with every variable at nominal.
    pub nominal: f64,
    /// Its smallest value in mm with every variable within its limits. Proved: no variables go below it.
    pub min: f64,
    /// Its largest value in mm with every variable within its limits. Proved: no variables go above it.
    pub max: f64,
    /// Present when `min` and `max` are only bounds, because the search of a `chain` ended early: the
    /// worst case lies between these values and those.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reached: Option<StudyReached>,
    /// The requirement it was checked against. Absent when the request gave none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub requirement: Option<StudyRequirement>,
    /// Whether the worst case is proved to keep to the requirement. Absent without one. False with an
    /// empty `violations` means that a limit is `undecided`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub satisfied: Option<bool>,
    /// The violated limits, `min` before `max`.
    pub violations: Vec<StudyViolation>,
    /// The limits neither proved kept nor shown passed, `min` before `max`.
    pub undecided: Vec<StudyUndecided>,
    /// What each variable of the equation adds, in the equation's order.
    pub contributions: Vec<StudyContribution>,
}

/// `tolerance.study.evaluate`'s reply.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ToleranceStudyReply {
    /// Whether every requirement of the request is proved met. True when there is none.
    pub satisfied: bool,
    /// The closing dimensions in the request's order.
    pub closing_dimensions: Vec<StudyClosingReport>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
