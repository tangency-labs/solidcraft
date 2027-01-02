//! Contract of `file.export_parts` (`cmd/export_parts.rs`): one STEP file per part of an assembly.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::component_link::ComponentRef;

/// One STEP file for each part the bill of materials counts, in the part's own coordinates.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct ExportPartsParams {
    /// Where the files go; made when it is missing.
    pub folder: String,
    /// The file name without extension (default `{part_number}_rev{revision}`): `{component}`, `{design}`
    /// and the part properties in braces stand for their values.
    #[serde(default)]
    pub name: Option<String>,
    /// Only these components, by id or name (default: every part).
    #[serde(default)]
    pub components: Option<Vec<ComponentRef>>,
    /// Replace files that are already there (default false: refused, nothing written).
    #[serde(default)]
    pub overwrite: Option<bool>,
    /// Write nothing and list what would be written (default false).
    #[serde(default)]
    pub dry_run: Option<bool>,
}

/// A part and its file.
#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct PartFile {
    /// The component, by id.
    pub component: u64,
    pub name: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub part_number: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub revision: String,
    /// How many the bill of materials counts.
    pub quantity: u64,
    pub path: String,
    /// The size of the file written; none in a dry run.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bytes: Option<usize>,
}

/// A component without a file, and why.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SkippedPart {
    /// The component, by id (0: the design itself).
    pub component: u64,
    pub name: String,
    pub reason: String,
}

/// What `file.export_parts` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ExportPartsResult {
    pub folder: String,
    /// Nothing was written.
    pub dry_run: bool,
    pub files: Vec<PartFile>,
    pub skipped: Vec<SkippedPart>,
    /// In a dry run: why the export would be refused.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub problems: Vec<String>,
    /// What a file leaves out or changes, each after its component's name.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
