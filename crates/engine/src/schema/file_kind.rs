//! Contracts and result types for `cmd/file_kind.rs`: `document.kind` (#22732).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Make the design a part, an assembly, a drawing or a hybrid design. A part holds no components; an
/// assembly makes no bodies of its own, only holds parts (linked designs, imported files,
/// standard parts, gears), their placements and joints, sketches and construction geometry. A drawing
/// holds only linked designs (Insert Design), their placements and its drawings. A
/// hybrid design holds anything, as every design did before kinds. Refused when the design
/// already holds something the new kind may not, naming it. One undo step; the same kind again
/// changes nothing.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct DocumentKindParams {
    /// `part`, `assembly`, `drawing` or `hybrid`.
    pub kind: String,
}

/// What `document.kind` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct DocumentKindResult {
    /// The design's kind now: `part`, `assembly`, `drawing` or `hybrid`.
    pub kind: String,
    /// The file name the design's kind gives it, without folder or extension: its name with the
    /// kind's tag (`bracket_prt`), or its name for a hybrid design.
    pub file_stem: String,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
