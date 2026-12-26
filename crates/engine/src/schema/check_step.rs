//! Contract and result types for `file.check_step` (`cmd/check_step.rs`): what a STEP file, read
//! again on its own, holds up to.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::insert_step::FileChecks;

/// Read a STEP file again and say what in it can be checked again.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct CheckStepParams {
    /// The STEP file to check (.step or .stp).
    pub path: String,
}

/// What came of the whole file. A row that is `not_checked_yet` changes none of these: `text` names
/// it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StepCheckResult {
    /// The file reads, its edition is known, and the volume, area and centre of every part match
    /// the values the file states for them.
    CanBeCheckedAgain,
    /// Nothing was found wrong, but some of it could not be checked: a part without values, say, or
    /// the volume of a file without a solid.
    Incomplete,
    /// The file states no volume, area or centre for any of its parts, so there was nothing to
    /// compare them with. Never a match.
    NoCheckValues,
    /// The file did not read whole, or a part does not match what the file states for it.
    Failed,
}

/// What one row of the report is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StepCheckRowId {
    /// The file can be read, and every body in it comes in whole.
    Readable,
    /// The application protocol the file declares, and its edition, are known.
    Edition,
    /// Each part's volume against the file's value.
    Volume,
    /// Each part's surface area against the file's value.
    SurfaceArea,
    /// Each part's centre against the file's value.
    Centre,
    /// Every record is valid for the edition. Not checked yet.
    Records,
    /// The assembly structure and the placements. Not checked yet.
    Assemblies,
    /// Dimensions and tolerances. Not checked yet.
    Tolerances,
    /// The file against the open design. Not checked yet.
    Design,
}

/// What came of one row.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StepCheckStatus {
    /// Checked, and everything matched.
    Passed,
    /// Checked, and something is wrong or missing.
    Failed,
    /// Nothing is wrong with what was checked, but some of it could not be.
    Incomplete,
    /// The file states no such value for any part.
    NoCheckValues,
    /// There was nothing to check it on: the file could not be read, or no part of it is a solid.
    NotChecked,
    /// SolidCraft does not check this in any file yet.
    NotCheckedYet,
}

/// What `file.check_step` returns.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct StepFileCheck {
    /// The file checked.
    pub path: String,
    /// SHA-256 of the file's exact bytes, in lowercase hex: which file this report is about.
    pub content_sha256: String,
    /// The SolidCraft version that read it.
    pub version: String,
    /// The application protocol the file declares (`AP203`, `AP214` or `AP242`), when it is known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub protocol: Option<String>,
    /// The edition of AP242 it declares, 1 to 4, when it is known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edition: Option<u8>,
    pub result: StepCheckResult,
    /// The result in words, with what was not checked yet.
    pub text: String,
    /// One row for each thing a report is about, always all of them and in the same order.
    pub rows: Vec<StepCheckRow>,
    /// Every value the file states to check it with, and what came of it, as `file.insert_step`
    /// lists them. Absent when the file could not be read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checks: Option<FileChecks>,
    /// What the reader noticed.
    pub warnings: Vec<String>,
    /// Parameters the check did not know or could not read (with the check level at `warn`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// One row of the report.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct StepCheckRow {
    pub id: StepCheckRowId,
    pub status: StepCheckStatus,
    /// What was compared and what came of it, in words.
    pub text: String,
    /// What the volume, area and centre rows compared.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub values: Option<StepCheckValues>,
}

/// How a row's values compare with the parts read.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct StepCheckValues {
    /// The file's parts that can have such a value: with a solid of their own for a volume, with
    /// any body of their own for an area and a centre. A part placed more than once counts once.
    pub parts: usize,
    /// How many of them the file states one for.
    pub parts_with_value: usize,
    /// Values that match.
    pub matches: usize,
    /// Values that differ.
    pub differs: usize,
    /// Values that could not be compared; `checks.rows` has the reason of each.
    pub not_checked: usize,
    /// How far a value may be off and still match, in percent of the file's value, or of the
    /// part's size for a centre (the side of a cube of its volume, or of a square of its area).
    pub limit_percent: f64,
    /// The value that is furthest off, whether it still matches or not. Absent when none was
    /// compared.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub largest_deviation: Option<StepCheckDeviation>,
}

/// How far one value is off.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct StepCheckDeviation {
    /// The part, by the product names from the file's root to it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub path: Vec<String>,
    /// In percent, as `limit_percent`. Absent when the file states 0, which nothing is a percentage
    /// of.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub percent: Option<f64>,
    /// In mm³ (volume), mm² (area) or mm (the distance between the centres).
    pub deviation: f64,
    /// The largest deviation of this part that still matches, in the same unit.
    pub limit: f64,
}

#[cfg(test)]
#[path = "check_step_tests.rs"]
mod tests;
