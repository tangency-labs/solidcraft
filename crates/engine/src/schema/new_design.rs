//! Contracts and result types for the commands in `cmd/file.rs` that start a design: `file.new`
//! (#13305).
//!
//! The handler reads its parameters from the raw JSON, so the key here reads as the handler reads
//! it. `file.new` refuses nothing: a `name` that is not text is read as left out, so the
//! handler has no message of its own for the check to keep.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Start a new, empty design and make it the current one. Without `new_tab` it replaces the
/// design that is open (save it first: this does not ask). A name you give is kept by Save As.
/// Not an undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct NewDesignParams {
    /// The design's name. Default: "Untitled". A name other than "Untitled" (and not blank) is
    /// the user's own, so Save As offers it as the file name.
    #[serde(default)]
    pub name: Option<String>,
    /// true opens the new design in a tab of its own, after the active one, and shows it: the
    /// design that was open stays open, as it was, and every command after this one acts on the
    /// new design. It always opens a tab, even when the active design is empty. Only a window with
    /// design tabs has them: the command line and headless servers refuse it. Default: false.
    #[serde(default)]
    pub new_tab: Option<bool>,
    /// What the design is: `part`, `assembly`, `drawing` or `hybrid` (#22732). A part holds no components;
    /// an assembly makes no bodies of its own; a drawing holds only linked designs and its drawings;
    /// a hybrid design holds anything. Save As offers the
    /// name with the kind's tag (`bracket_prt`). Default: hybrid.
    #[serde(default)]
    pub kind: Option<String>,
}

/// What `file.new` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct NewDesignResult {
    /// The new design's name: the `name` given, else "Untitled".
    pub name: String,
    /// With `new_tab`: the new design's id, as `document.list` and `document.revision` give it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub document_id: Option<String>,
    /// With `kind`: the kind the design is, `part`, `assembly`, `drawing` or `hybrid`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

#[cfg(test)]
#[path = "new_design_tests.rs"]
mod tests;
