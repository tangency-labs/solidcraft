//! Contract and reply type for `inspect.free_occurrences` (#24111), whose handler is
//! `free_occurrences` in `cmd/free_occurrences.rs`: the top-level occurrences that are not
//! grounded and still move (or have no joint at all), with their nearest neighbour and whether a
//! library fastener sits unseated, and apart from them the ones another occurrence places. It
//! changes nothing.

use schemars::JsonSchema;
use serde::Deserialize;

use super::motion::PartRef;

/// List the top-level occurrences that are not grounded and have degrees of freedom left (or no
/// joint at all), from the joint solve, with each one's nearest neighbour measured on the exact
/// bodies, and the library fasteners (standard parts) with no joint to the part they touch.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct FreeOccurrencesParams {
    /// Only these occurrences, each an id or a name (default or `null`: every top-level
    /// occurrence). A name that is no occurrence is refused.
    #[serde(default)]
    pub occurrences: Option<Vec<PartRef>>,
}

/// The nearest other occurrence, by the distance between the exact bodies.
#[derive(Debug, solidcraft_derive::SerializeJson, JsonSchema)]
pub struct NearestNeighbor {
    /// The top-level occurrence it belongs to (0: a body of the design itself).
    pub occurrence: u64,
    pub name: String,
    /// The distance between the two parts (mm); 0 when they touch or overlap.
    pub distance_mm: f64,
    /// Whether the two parts touch or overlap (distance 0).
    pub touching: bool,
}

/// One free occurrence.
#[derive(Debug, solidcraft_derive::SerializeJson, JsonSchema)]
pub struct FreeOccurrence {
    pub occurrence: u64,
    pub name: String,
    /// The degrees of freedom the joints leave it (6: free).
    pub dof: usize,
    /// How many joints (not suppressed) join it.
    pub joints: usize,
    /// The nearest other occurrence; `null` when it has no body or none could be measured.
    pub nearest_neighbor: Option<NearestNeighbor>,
    /// Whether it is a standard part from the library (a fastener, washer, nut, pin).
    pub is_fastener: bool,
    /// A fastener with no joint to a part it touches or to the part it is nearest to (or with no
    /// joint at all, when it has no neighbour). With nothing grounded the solver fixes the first
    /// joint's A side (dof 0), which is then not listed, as in `joint.list`.
    pub unseated_fastener: bool,
}

/// An occurrence the joints leave free but that another one places, so it moves only with it.
#[derive(Debug, solidcraft_derive::SerializeJson, JsonSchema)]
pub struct DrivenOccurrence {
    pub occurrence: u64,
    pub name: String,
    /// The occurrence it follows.
    pub follows: u64,
    pub follows_name: String,
    /// How it follows it: `mirror` (a mirror image kept following its source) or `pattern` (a
    /// component-pattern copy, placed from its seed).
    pub by: String,
}

/// The count of each finding.
#[derive(Debug, solidcraft_derive::SerializeJson, JsonSchema)]
pub struct FreeOccurrencesSummary {
    /// Occurrences listed.
    pub free: usize,
    /// Of those, the unseated fasteners.
    pub unseated_fasteners: usize,
}

/// What `inspect.free_occurrences` returns.
#[derive(Debug, solidcraft_derive::SerializeJson, JsonSchema)]
pub struct FreeOccurrencesResult {
    pub occurrences: Vec<FreeOccurrence>,
    pub summary: FreeOccurrencesSummary,
    /// Mesh bodies (not measured) plus pairs the distance check could not measure: non-zero means
    /// some `nearest_neighbor` may be missing or farther than the truth.
    pub unchecked_count: usize,
    /// The occurrences the joints leave free that another one places (a mirror image, a
    /// component-pattern copy): not in `occurrences`, not counted as free. Left out when empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub driven: Vec<DrivenOccurrence>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
