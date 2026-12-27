//! Contracts and result types for the commands in `cmd/where_used.rs`: `inspect.where_used` and
//! `assembly.propagate` (#24118).
//!
//! The handlers read their parameters from the raw JSON and refuse a wrong value with their own
//! message; the contracts here only describe the keys, so a missing key is the handler's to
//! refuse in Off mode and the check's ("is required") in Strict.

use schemars::JsonSchema;
use serde::Deserialize;

/// The most levels of parents `max_depth` may ask for.
pub const MAX_DEPTH: u32 = 256;
/// The levels of parents looked at when `max_depth` is left out.
pub const DEFAULT_DEPTH: u32 = 32;
/// The most `.sc` designs one scan reads; a folder with more is read up to this many and the
/// reply says it was cut short.
pub const MAX_DESIGNS: usize = 10_000;
/// The deepest folder below `root` a scan enters.
pub const MAX_FOLDER_DEPTH: usize = 32;
/// The most folders one scan enters.
pub const MAX_FOLDERS: usize = 20_000;
/// The most designs that could not be read a reply names (the others are only counted).
pub const MAX_UNREADABLE: usize = 50;

/// List the designs that link a design, directly or through other designs, by reading the link
/// information of every `.sc` design under a folder (no geometry is opened or evaluated). Nothing
/// is changed.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct WhereUsedParams {
    /// The design to look for, as a path (`.sc`). A relative path is read from the app's working
    /// folder.
    #[schemars(length(min = 1, max = 4095))]
    pub path: String,
    /// The folder scanned recursively for designs that link it, inside the folders the caller may
    /// read. Symbolic links are not followed. At most 10000 designs, 20000 folders, 32 folder
    /// levels and 100000 links in all are read.
    #[schemars(length(min = 1, max = 4095))]
    pub root: String,
    /// How many levels of parents to follow: 1 is the designs that link `path` themselves.
    /// Default 32.
    #[serde(default)]
    #[schemars(range(min = 1, max = 256))]
    pub max_depth: Option<u32>,
}

/// A design that links the one asked about, directly or through others.
#[derive(Debug, solidcraft_derive::SerializeJson, JsonSchema)]
pub struct WhereUsedParent {
    /// The design, as an absolute path.
    pub path: String,
    /// 1 when it links `path` itself, 2 when it links a design of depth 1, and so on, by the
    /// shortest chain.
    pub depth: u32,
    /// The designs, `path` or others in this list, that it links directly.
    pub uses: Vec<String>,
    /// It is in a cycle of links, or links a design that is: its place in `order` is not a real
    /// bottom-up one.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub cycle: bool,
}

/// A design under `root` that could not be read for its links.
#[derive(Debug, solidcraft_derive::SerializeJson, JsonSchema)]
pub struct UnreadableDesign {
    /// The design, as an absolute path.
    pub path: String,
    /// Why its links could not be read.
    pub error: String,
}

/// What `inspect.where_used` returns.
#[derive(Debug, solidcraft_derive::SerializeJson, JsonSchema)]
pub struct WhereUsedResult {
    /// The design asked about, as an absolute path.
    pub path: String,
    /// The folder scanned, as an absolute path.
    pub root: String,
    /// The designs that link it, nearest first (by depth, then path), each once however many
    /// chains lead to it.
    pub parents: Vec<WhereUsedParent>,
    /// The same designs, children before parents: updating them in this order brings each one up
    /// to date with the designs it links. Designs in a cycle come last.
    pub order: Vec<String>,
    /// How many designs were read.
    pub scanned: usize,
    /// A cap cut the scan short (designs, folders or folder levels): the list may be incomplete.
    pub truncated: bool,
    /// Designs that could not be read, at most 50 (`unreadable_count` is all of them).
    pub unreadable: Vec<UnreadableDesign>,
    /// How many designs could not be read.
    pub unreadable_count: usize,
    /// What the scan noticed: a cap reached, parents left out by `max_depth`.
    pub warnings: Vec<String>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// Bring every design above a changed design up to date, children before parents: each design
/// that links it, directly or not, is opened on its own (the open design is not touched), its
/// links updated as `component.update_links` does, and saved. With `dry_run` (the default) each
/// design is opened in memory and nothing is written to the designs: it reports what updating its
/// links would do (what changes, joints that stop solving, features that would fail), each design
/// read as it is on disk. A design above one that failed or was skipped is not updated.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct PropagateParams {
    /// The design that changed, as a path (`.sc`). A relative path is read from the app's working
    /// folder.
    #[schemars(length(min = 1, max = 4095))]
    pub path: String,
    /// The folder scanned recursively for the designs above it, as `inspect.where_used` reads
    /// it: inside the folders the caller may read and write.
    #[schemars(length(min = 1, max = 4095))]
    pub root: String,
    /// Open and evaluate every design, report what a real run would find, and write nothing to
    /// the designs. Each parent is evaluated against its children as they are on disk, not as
    /// the run would update them, so above the first level the `updated` lists can be shorter
    /// than a real run's. Default true: give false to update and save the designs.
    #[serde(default)]
    pub dry_run: Option<bool>,
    /// How many levels of parents to follow: 1 is the designs that link `path` themselves.
    /// Default 32.
    #[serde(default)]
    #[schemars(range(min = 1, max = 256))]
    pub max_depth: Option<u32>,
}

/// One design `assembly.propagate` plans or updates.
#[derive(Debug, solidcraft_derive::SerializeJson, JsonSchema)]
pub struct PropagateStep {
    /// The design, as an absolute path.
    pub path: String,
    /// Levels above the changed design (see `inspect.where_used`).
    pub depth: u32,
    /// `planned` (a dry run: `updated`, `unchanged` and `warnings` say what a real run would do),
    /// `updated` (a linked component's bodies changed and it was saved), `unchanged` (its links
    /// were already current), `failed` (see `error`) or `skipped` (it was not touched, see
    /// `error`: it is open elsewhere, or a design it links failed or was skipped).
    pub status: String,
    /// The linked components whose bodies changed, by name.
    pub updated: Vec<String>,
    /// The linked components read whose bodies did not change, by name.
    pub unchanged: Vec<String>,
    /// What updating the links noticed: joints that no longer solve, features that fail, a link
    /// that could not be read.
    pub warnings: Vec<String>,
    /// The design was written. An `unchanged` design is written only when updating its links
    /// still changed what it records of them.
    pub saved: bool,
    /// Why it failed or was skipped.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// What `assembly.propagate` returns.
#[derive(Debug, solidcraft_derive::SerializeJson, JsonSchema)]
pub struct PropagateResult {
    /// The design that changed, as an absolute path.
    pub path: String,
    /// The folder scanned, as an absolute path.
    pub root: String,
    /// Nothing was written.
    pub dry_run: bool,
    /// The designs above it, children before parents.
    pub steps: Vec<PropagateStep>,
    /// How many designs link it directly.
    pub direct: usize,
    /// How many link it only through others.
    pub transitive: usize,
    /// How many were saved.
    pub saved: usize,
    /// How many failed or were skipped.
    pub problems: usize,
    /// How many designs were read for their links.
    pub scanned: usize,
    /// A cap cut the scan short: the list may be incomplete.
    pub truncated: bool,
    /// Designs under `root` whose links could not be read, at most 50 (`unreadable_count` is all
    /// of them): one of them may link the changed design, so it may be missing from `steps`.
    /// Left out when there are none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unreadable: Vec<UnreadableDesign>,
    /// How many designs could not be read. Left out when 0.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub unreadable_count: usize,
    /// What the scan and the updates noticed.
    pub warnings: Vec<String>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

fn is_zero(n: &usize) -> bool {
    *n == 0
}
