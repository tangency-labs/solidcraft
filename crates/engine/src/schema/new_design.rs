//! Contracts and result types for the commands in `cmd/file.rs` that start a design: `file.new`
//! (#13305).
//!
//! The handler reads its parameters from the raw JSON, so the key here reads as the handler reads
//! it. `file.new` refuses nothing: a `name` that is not text is read as left out, so the
//! handler has no message of its own for the check to keep.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Start a new, empty design and make it the current one. It replaces the design that is open. In
/// the desktop window one with unsaved changes stays open instead, and the new design gets a tab of
/// its own; the command line and headless servers hold one design, so there those changes are lost
/// (save it first: this does not ask). A name you give is kept by Save As.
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

/// A design a command left open with its unsaved changes, and started another one beside.
#[derive(Debug, Serialize, JsonSchema)]
pub struct KeptOpen {
    /// Its id, as `document.list` gives it: `document.activate` shows it.
    pub document_id: String,
    /// Its name, as its tab shows it.
    pub name: String,
}

/// What `file.new` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct NewDesignResult {
    /// The new design's name: the `name` given, else "Untitled".
    pub name: String,
    /// The new design's id, as `document.list` and `document.revision` give it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub document_id: Option<String>,
    /// With `background`: true, the design opened behind the one shown.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub background: bool,
    /// The design left open in its own tab because it has unsaved changes, where the new one
    /// would have replaced it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kept_open: Option<KeptOpen>,
    /// Where there are no tabs: that the design replaced had unsaved changes, which are gone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
