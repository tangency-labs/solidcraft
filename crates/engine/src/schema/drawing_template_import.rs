//! The contract of `drawing.template.import` (#3875).

use schemars::JsonSchema;
use serde::Deserialize;

/// Make a drawing template from another program's sheet format, saved as SVG.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct ImportParams {
    /// The SVG file to read, at most 4096 bytes long.
    pub file: String,
    /// The .scdwg template file to write (none with `dry_run`). A .json name, as templates had,
    /// gets the .scdwg file beside it with the same name.
    #[serde(default)]
    pub path: Option<String>,
    /// Answer what the template would hold without writing it.
    #[serde(default)]
    pub dry_run: bool,
}

/// What `drawing.template.import` returns.
#[derive(Debug, solidcraft_derive::SerializeJson, JsonSchema)]
pub struct ImportResult {
    /// The file written; none for a dry run.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// The .json path asked for, when the .scdwg file went beside it instead.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub renamed_from: Option<String>,
    /// The paper the template's sheet takes.
    pub sheet: ImportedSheet,
    /// How many curves the sketch of its sheet format has.
    pub curves: usize,
    /// How many notes its sheet format has, its fields among them.
    pub texts: usize,
    /// The texts the file marks as fields, and what each one reads.
    pub fields: Vec<ImportedField>,
    /// What the file holds that the template leaves out, by kind and count.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub skipped: Vec<SkippedCount>,
    pub dry_run: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// The paper an imported sheet takes.
#[derive(Debug, solidcraft_derive::SerializeJson, JsonSchema)]
pub struct ImportedSheet {
    /// Its width and height as it lies, in millimetres.
    pub size_mm: [f64; 2],
    /// The standard size it matches within 2 mm, such as `a3`; none for a size of its own.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub standard: Option<String>,
    /// `landscape` or `portrait`.
    pub orientation: String,
}

/// A text the file marks as a field.
#[derive(Debug, solidcraft_derive::SerializeJson, JsonSchema)]
pub struct ImportedField {
    pub name: String,
    /// The text the file shows for it.
    pub text: String,
    /// The built-in title block cell it reads the same as; none when it reads a property or keeps its text.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cell: Option<String>,
    /// The drawing property it reads, which starts as `text`; none when it reads as a cell does
    /// or keeps its text.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub property: Option<String>,
}

/// A kind of thing and how many there were.
#[derive(Debug, solidcraft_derive::SerializeJson, JsonSchema)]
pub struct SkippedCount {
    pub kind: String,
    pub count: usize,
}
