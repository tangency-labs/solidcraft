//! Contract and reply types for `tolerance.study.solve` in `cmd/tolerance_solve.rs` (#36610).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::tolerance_study::{StudyDefinition, StudyRange, StudySides};

/// What to find for the variable.
#[derive(Debug, Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SolveFind {
    /// The one size that fits every assembly. The variable's own tolerance counts around it, its
    /// `nominal` does not count.
    Setting,
    /// How far it must adjust when each assembly is set by itself. Its own tolerance is the setting
    /// error, its `nominal` does not count.
    Travel,
    /// How much tolerance it can have when all others stay. Neither its tolerance nor its `nominal`
    /// counts.
    Tolerance,
}

/// `tolerance.study.solve`: one variable of a study, worked out from the requirement of a measure in
/// the worst case. Nothing is changed.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ToleranceSolveParams {
    /// The study, as for `tolerance.study.evaluate`. A variable's `adjust` says which sizes it can be
    /// given. Nothing is saved.
    pub definition: StudyDefinition,
    /// What to find.
    pub find: SolveFind,
    /// The id of the variable to solve for.
    pub variable: String,
    /// The id of the measure whose requirement counts; it needs a limit. The others play no part.
    /// Default: the only one.
    #[serde(default)]
    pub measure: Option<String>,
}

/// One available size, for one setting.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SolveSettingChoice {
    /// The size in mm.
    pub size: f64,
    /// Whether it fits every assembly.
    pub works: bool,
    /// The measure's worst case with it.
    pub worst_case: StudyRange,
    /// How far that passes the requirement, in mm, on its worse side. Absent when it works.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub misses_by: Option<f64>,
}

/// One available size, for a travel.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SolveTravelChoice {
    /// The size in mm.
    pub size: f64,
    /// Whether it fits at least one assembly.
    pub works: bool,
}

/// The answer, by what was asked.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(tag = "find", rename_all = "snake_case")]
pub enum SolveAnswer {
    /// One size for every assembly.
    Setting {
        /// The sizes that fit every assembly, available or not. Absent when none does.
        #[serde(skip_serializing_if = "Option::is_none")]
        sizes: Option<StudySides>,
        /// The size to take, in mm. Of single sizes: the one that works and is nearest to the middle
        /// of `sizes`, or to its only end. Of a travel without steps: the middle of what it shares
        /// with `sizes`. Absent when none works.
        #[serde(skip_serializing_if = "Option::is_none")]
        best: Option<f64>,
        /// When no size fits: the one in mm that passes both limits equally far, by half of `short_by`.
        #[serde(skip_serializing_if = "Option::is_none")]
        closest: Option<f64>,
        /// What a travel lacks at its low end, in mm. Absent without one or when no size fits.
        #[serde(skip_serializing_if = "Option::is_none")]
        missing_low: Option<f64>,
        /// What a travel lacks at its high end, in mm.
        #[serde(skip_serializing_if = "Option::is_none")]
        missing_high: Option<f64>,
        /// One entry an available size, in the order given. Empty when they are not single sizes.
        choices: Vec<SolveSettingChoice>,
    },
    /// An adjustment made on each assembly.
    Travel {
        /// The sizes any one of which fits every assembly, so that nothing has to adjust. Absent
        /// when there is none.
        #[serde(skip_serializing_if = "Option::is_none")]
        one_setting: Option<StudySides>,
        /// Low end of the shortest travel that is enough, in mm. Absent when one setting fits or
        /// no travel does.
        #[serde(skip_serializing_if = "Option::is_none")]
        from: Option<f64>,
        /// Its high end in mm.
        #[serde(skip_serializing_if = "Option::is_none")]
        to: Option<f64>,
        /// What the available sizes lack at the low end, in mm; 0 for nothing. Absent when any size
        /// is available or no travel is enough.
        #[serde(skip_serializing_if = "Option::is_none")]
        missing_low: Option<f64>,
        /// What they lack at the high end, in mm.
        #[serde(skip_serializing_if = "Option::is_none")]
        missing_high: Option<f64>,
        /// How far the nearest size is off, in mm, for the worst assembly that falls between two
        /// available sizes; 0 when each finds one.
        #[serde(skip_serializing_if = "Option::is_none")]
        missing_between: Option<f64>,
        /// One entry an available size, in the order given. Empty when they are not single sizes.
        choices: Vec<SolveTravelChoice>,
    },
    /// The tolerance that is left.
    Tolerance {
        /// The actual sizes the variable may have. Absent when there are none.
        #[serde(skip_serializing_if = "Option::is_none")]
        sizes: Option<StudySides>,
        /// The remaining width in mm. Absent when there is none or nothing limits it.
        #[serde(skip_serializing_if = "Option::is_none")]
        width: Option<f64>,
        /// The nominal size that uses the width best, in mm. Absent with `width`.
        #[serde(skip_serializing_if = "Option::is_none")]
        nominal: Option<f64>,
        /// The `±` tolerance at that nominal size: half the width, in mm.
        #[serde(skip_serializing_if = "Option::is_none")]
        tolerance: Option<f64>,
    },
}

/// A variable behind the answer.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SolveDeciding {
    /// Its id.
    pub variable: String,
    /// Its name.
    pub name: String,
    /// How far it moves the measure from one of its limits to the other, in mm.
    pub width: f64,
}

/// `tolerance.study.solve`'s reply.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ToleranceSolveReply {
    /// Whether the requirement can be met this way, with the sizes that are available.
    pub possible: bool,
    /// How much wider the worst case is than the requirement allows, in mm, whatever the size. For
    /// `travel` this is the setting error alone, for `tolerance` the other variables. Absent when
    /// it is not wider.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub short_by: Option<f64>,
    /// The id of the variable solved for.
    pub variable: String,
    /// Its name.
    pub name: String,
    /// The id of the measure whose requirement counts.
    pub measure: String,
    /// The answer.
    pub answer: SolveAnswer,
    /// The variables whose tolerances decide the answer, the widest first.
    pub decided_by: Vec<SolveDeciding>,
    /// The ids of the other variables of the equation that have an `adjust`. They stay at their
    /// nominal size.
    pub kept_at_nominal: Vec<String>,
}
