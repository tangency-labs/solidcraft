//! Contracts and result types for the commands in `cmd/drawing_file.rs`: a drawing kept in a
//! drawing file (`.scdwg`) of its own beside the design it draws.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Open a drawing file on this design, the design it draws: the drawing opens, and saving the
/// design writes it back to its own file.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct OpenFileParams {
    /// The drawing file: a `.scdwg` path, at most 4096 bytes long.
    pub path: String,
}

/// What `drawing.open_file` returns, and `doc.open` with a drawing file as `drawing_file`.
#[derive(Debug, Serialize, JsonSchema)]
pub struct OpenFileResult {
    /// The drawing file.
    pub path: String,
    /// The drawing's id in the design, now the drawing open.
    pub drawing: String,
    /// The drawing's name.
    pub name: String,
    /// The design file it draws.
    pub design: String,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// Keep a drawing of this design in a drawing file of its own: write it there, and from then on
/// saving the design writes it to that file instead of into the design's own file.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct SaveFileParams {
    /// The drawing file to write: a `.scdwg` path, at most 4096 bytes long.
    pub path: String,
    /// The drawing, by id or name (`drawing.list`). Default: the drawing open.
    #[serde(default)]
    pub drawing: Option<String>,
    /// Replace the file the drawing is kept in already even though another program or computer
    /// changed it since it was opened or saved; without it that is refused.
    #[serde(default)]
    pub overwrite: Option<bool>,
}

/// What `drawing.save_file` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SaveFileResult {
    /// The drawing file written.
    pub path: String,
    /// How many bytes it holds.
    pub bytes: usize,
    /// The drawing's id.
    pub drawing: String,
    /// The design file it draws.
    pub design: String,
    /// The drawing was in the design's own file until now: that file keeps it until the design is
    /// saved again, which leaves it out.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub moved_out: bool,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
