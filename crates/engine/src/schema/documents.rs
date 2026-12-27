//! Contracts and result types for the commands that list the open designs, show one of them,
//! and close one (`document.list`, `document.activate`, `document.close`).
//!
//! The engine holds one design, so these describe what a command line or headless server answers
//! (its one design). The desktop window answers them for every design tab it has open.

use schemars::JsonSchema;
use serde::Deserialize;

/// List the designs that are open, in tab order. Reads only.
#[derive(Debug, Default, Deserialize, solidcraft_derive::SerializeJson, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DocumentListParams {}

/// One open design in `document.list`.
#[derive(Debug, solidcraft_derive::SerializeJson, JsonSchema)]
pub struct OpenDocument {
    /// The design's id, the one `document.revision` gives. Kept while the design stays open,
    /// through saves and renames; another for each design started or opened.
    pub document_id: String,
    /// The design's name, as its tab shows it.
    pub name: String,
    /// The file the design is saved in, or null while it has none.
    pub path: Option<String>,
    /// Whether this is the design every other command acts on.
    pub active: bool,
    /// Whether the design has changes that are not saved.
    pub dirty: bool,
}

/// What `document.list` returns.
#[derive(Debug, solidcraft_derive::SerializeJson, JsonSchema)]
pub struct DocumentListResult {
    /// The open designs, in tab order.
    pub documents: Vec<OpenDocument>,
    /// The `document_id` of the design every other command acts on now.
    pub active_document_id: String,
    /// The `document_id` of the design the window shows, when it is not the active one: the
    /// caller's commands run in a background tab (an Assistant turn working behind the shown
    /// tab). Left out otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shown_document_id: Option<String>,
    /// Whether the window's File / Start page covers the designs, so the active design is not on
    /// screen whatever the view commands do; `document.activate` with its id shows it (#24254).
    /// Always false on the command line and headless servers, which have no window.
    pub start_page: bool,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// Show an open design in its tab and make it the one every other command acts on. In the
/// window this also closes the File / Start page when it covers the designs (#24254).
#[derive(Debug, Deserialize, solidcraft_derive::SerializeJson, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DocumentActivateParams {
    /// The design's id, as `document.list` or `file.new` with `new_tab` gives it.
    pub document_id: String,
}

/// What `document.activate` returns: the design now shown.
#[derive(Debug, solidcraft_derive::SerializeJson, JsonSchema)]
pub struct DocumentActivateResult {
    /// The design now active.
    pub document_id: String,
    /// Its name.
    pub name: String,
    /// The file it is saved in, or null while it has none.
    pub path: Option<String>,
    /// True when the window did not bring the design to the front: the in-app Assistant, with
    /// Follow tabs opened by the Assistant off, goes on with it in its background tab, where
    /// commands that need the design on screen are refused. Left out when the design is shown.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub background: bool,
    /// With `background`: why the design is not shown and what that means for the next commands.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// Close the active design tab. Unsaved changes are refused unless `discard` is `true`.
#[derive(Debug, Default, Deserialize, solidcraft_derive::SerializeJson, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DocumentCloseParams {
    /// Optional guard: the expected `document_id` of the active design (from `document.list` or
    /// `document.revision`). Refused if another design is active.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub document_id: Option<String>,
    /// Optional `document_id` of another open design to make active after closing. When omitted,
    /// closing the active tab returns to the most recently active remaining tab (falling back to
    /// a neighbour).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub then_activate: Option<String>,
    /// `true` closes the design even with unsaved changes and throws them away: they cannot be
    /// recovered (for example an edited read-only design, or an import never saved). The window's
    /// Assistant asks the user first. Default `false`: a design with unsaved changes is refused.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub discard: Option<bool>,
}

/// What `document.close` returns: the closed design's id, the design now active, and how many tabs remain.
#[derive(Debug, solidcraft_derive::SerializeJson, JsonSchema)]
pub struct DocumentCloseResult {
    /// The `document_id` of the design that was closed.
    pub closed_document_id: String,
    /// The `document_id` of the design now active.
    pub document_id: String,
    /// The `document_id` of the design now active (matching `document.list`).
    pub active_document_id: String,
    /// How many design tabs remain open.
    pub documents: usize,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
