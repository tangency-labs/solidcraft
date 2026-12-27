//! Contract and reply types for `inspect.check_body` in `cmd/check_body.rs` (#39289).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::types::StringList;

/// The length below which an edge is short when `tiny_mm` is left out, in mm.
pub const DEFAULT_TINY_MM: f64 = 0.05;
/// The largest `tiny_mm`, in mm: far past any real part.
pub const MAX_TINY_MM: f64 = 1.0e6;
/// The most findings listed for one body.
pub const MAX_FINDINGS: usize = 200;

/// Check whether bodies are sound: what the kernel's own check refuses, faces that cross, open
/// edges and very short edges. It repairs nothing and changes nothing.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct CheckBodyParams {
    /// The bodies to check, by name. Default (or an empty list): every body of the design, hidden
    /// ones too.
    #[serde(default)]
    pub bodies: Option<StringList>,
    /// An edge shorter than this is a `short_edge`, in mm: above 0, at most 1000000. Default: 0.05.
    #[serde(default)]
    pub tiny_mm: Option<f64>,
}

/// What a finding is. (No doc on the variants: they would make the schema a `oneOf` of constants
/// instead of a plain `enum`.)
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FindingKind {
    Invalid,
    Crossing,
    OpenEdge,
    CrowdedEdge,
    ShortEdge,
}

/// How much a finding matters: an `error` makes the body unsound, a `note` is worth knowing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Error,
    Note,
}

/// The answer over every body checked: `sound` (nothing found), `usable` (notes only) or `errors`
/// (at least one error).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    Sound,
    Usable,
    Errors,
}

/// One finding on a body.
#[derive(Debug, Serialize, JsonSchema)]
pub struct Finding {
    /// What it is: `invalid` (the kernel's check refuses the body), `crossing` (an edge runs
    /// through the inside of a face), `open_edge` (a face on one side only), `crowded_edge` (used
    /// more than twice) or `short_edge` (shorter than `tiny_mm`).
    pub kind: FindingKind,
    /// `error` or `note`. An open edge is an error on a body that should be closed and a note on a
    /// surface body.
    pub severity: Severity,
    /// The edge's index in the body, as `model.edges` lists it. Left out where no edge is named.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub edge: Option<usize>,
    /// The face's index in the body, as `model.faces` lists it. Left out where no face is named.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub face: Option<usize>,
    /// The edge's exact length in mm, for an open, crowded or short edge.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub length_mm: Option<f64>,
    /// Where it is, `[x, y, z]` in mm in the world: the middle of the edge, or the point where the
    /// faces cross. Left out for `invalid`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at: Option<[f64; 3]>,
    /// Why it is listed, in words.
    pub why: String,
}

/// What was found on one body.
#[derive(Debug, Serialize, JsonSchema)]
pub struct CheckedBody {
    /// The body, by name.
    pub body: String,
    /// Whether every edge has faces on both sides.
    pub closed: bool,
    /// How many errors it has.
    pub errors: usize,
    /// How many notes it has.
    pub notes: usize,
    /// The findings, errors first: at most 200.
    pub findings: Vec<Finding>,
    /// How many findings there are, when `findings` leaves some out.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub findings_total: Option<usize>,
}

/// A body, or a part of its check, that was not done.
#[derive(Debug, Serialize, JsonSchema)]
pub struct NotChecked {
    /// The body, by name.
    pub body: String,
    /// What was not checked, and why.
    pub why: String,
}

/// What `inspect.check_body` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct CheckBodyResult {
    /// `sound`, `usable` or `errors`; `null` when no error was found but the check is not complete:
    /// what was not checked is never called sound.
    pub verdict: Option<Verdict>,
    /// Whether every check ran on every body asked for.
    pub complete: bool,
    /// Each body looked at, in the design's order or the order asked for.
    pub bodies: Vec<CheckedBody>,
    /// What was not checked (left out when `complete`).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub not_checked: Vec<NotChecked>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
