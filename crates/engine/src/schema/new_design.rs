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
    /// true opens the new design in a tab of its own behind the one shown (with or without
    /// `new_tab`): the shown design, its tab and its camera stay as they are, and commands after
    /// this one still act on the shown design unless they name the new one with `document`. The
    /// reply adds `background: true`. Only a window with design tabs has them: the command line
    /// and headless servers refuse it. Default: false.
    #[serde(default)]
    pub background: Option<bool>,
}

/// What `file.new` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct NewDesignResult {
    /// The new design's name: the `name` given, else "Untitled".
    pub name: String,
    /// With `new_tab` or `background`: the new design's id, as `document.list` and
    /// `document.revision` give it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub document_id: Option<String>,
    /// With `background`: true, the design opened behind the one shown.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub background: bool,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
