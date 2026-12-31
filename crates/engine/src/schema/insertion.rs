//! Contract for a bounded search for straight assembly moves.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::types::Point3;

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InsertionParams {
    /// Preferred build order, 1 to 8 parts. Everything else is already installed.
    pub parts: Vec<Part>,
    /// Maximum number of slides to check, 1 to 128 (default 32).
    pub max_checks: Option<usize>,
    /// Width of the first contact bracket in mm, above zero and at most 1 (default 0.01).
    pub tolerance: Option<f64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Part {
    /// Full path of occurrence IDs, outermost first. Includes the entire rigid subtree.
    pub path: Vec<u64>,
    /// Alternative translations from staging to the current pose, world mm, in preference order.
    pub moves: Vec<Point3>,
    /// Keep this step and the sets before and after it fixed.
    #[serde(default)]
    pub locked: bool,
}

#[derive(Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Found,
    NoOrderFound,
    BudgetExhausted,
    Incomplete,
}

#[derive(Serialize, JsonSchema)]
pub struct Plan {
    pub status: Status,
    /// Indices into attempts, in verified installation order. Empty without a complete plan.
    pub steps: Vec<usize>,
    pub attempts: Vec<Attempt>,
    /// Bodies present before the first step, including hidden obstacles.
    pub fixed: Vec<String>,
    /// Unsupported bodies reached by one or more attempted moves.
    pub unsupported: Vec<String>,
    pub scope: String,
}

#[derive(Serialize, JsonSchema)]
pub struct Attempt {
    /// Previously installed parts, zero-based indices into the input.
    pub installed: Vec<usize>,
    pub path: Vec<u64>,
    pub translate: [f64; 3],
    pub requested_mm: f64,
    pub travel_mm: f64,
    /// First obstruction (moving body, installed body), if any.
    pub stopped_by: Option<(String, String)>,
    pub overlapping_at_start: Vec<(String, String)>,
    pub touching_at_start: Vec<(String, String)>,
    /// Pairs within reach that could not be checked.
    pub unchecked: Vec<(String, String)>,
    /// Why the attempt could not be verified. No travel is certified in that case.
    pub unchecked_reason: Option<String>,
}
