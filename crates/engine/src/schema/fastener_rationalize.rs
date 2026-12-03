//! Contract and reply types for `inspect.fastener_rationalize` in `cmd/fastener_rationalize.rs`
//! (#24115).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// `inspect.fastener_rationalize`: the library fasteners of the assembly by SKU, and the rare
/// ones that a longer screw of the common SKU can replace.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct FastenerRationalizeParams {
    /// A SKU with this many fasteners or fewer is rare, a candidate to fold into another (a
    /// whole number from 0, default 2).
    #[serde(default)]
    #[schemars(range(min = 0, max = 100000))]
    pub max_orphan_count: Option<u64>,
    /// The most the common SKU's length may exceed the rare one's, in mm (0 to 1000, default 5).
    #[serde(default)]
    #[schemars(range(min = 0.0, max = 1000.0))]
    pub max_extension_mm: Option<f64>,
}

/// `inspect.fastener_rationalize`'s reply.
#[derive(Debug, Serialize, JsonSchema)]
pub struct FastenerRationalize {
    /// How many library fasteners with a length (screws, bolts, set screws, pins) are placed.
    pub total_fasteners: usize,
    /// How many different SKUs they make.
    pub unique_skus: usize,
    /// Each SKU with its count, by family, size, length and thread.
    pub skus: Vec<Sku>,
    /// The rare SKUs a common one can replace, one per rare SKU.
    pub consolidation_candidates: Vec<Candidate>,
    /// How many SKUs would go if every candidate with `safe_verified` true were taken.
    pub potential_sku_reduction: usize,
}

/// One SKU: a family, size, length and thread.
#[derive(Debug, Serialize, JsonSchema)]
pub struct Sku {
    /// The part family, as `parts.library` names it.
    pub family: String,
    /// The size (`M6`).
    pub size: String,
    /// The length, in mm.
    pub length: f64,
    /// How the thread is made: `cosmetic` or `modeled`.
    pub thread: String,
    /// How many occurrences it has.
    pub count: usize,
    /// Their ids.
    pub occurrences: Vec<u64>,
}

/// A rare SKU folded into a common one of the same family, size and thread, longer by a little.
#[derive(Debug, Serialize, JsonSchema)]
pub struct Candidate {
    /// The rare SKU, as `family size x length`.
    pub from_sku: String,
    /// The common SKU that replaces it.
    pub to_sku: String,
    /// The occurrences that would change, by id.
    pub affected_occurrences: Vec<u64>,
    /// How much longer the common SKU is, in mm.
    pub delta_length_mm: f64,
    /// Why this one, and what was checked.
    pub reason: String,
    /// Every affected screw was found in a hole and the longer one fits it: it stops short of a
    /// blind hole's floor, or its extra length lies in free space.
    pub safe_verified: bool,
}

#[cfg(test)]
#[path = "fastener_rationalize_tests.rs"]
mod tests;
