//! The contract and reply of `weld.import_points` (#24180).
use schemars::JsonSchema;
use serde::Deserialize;

/// Where a file's points lie on the parts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum WeldImportCoordinates {
    /// On the outer face of the top sheet, in the design's coordinates, in millimetres.
    TopFace,
}

/// Import resistance spot-weld points from CSV text or a CSV file.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct WeldImportPointsParams {
    /// The CSV itself. Give this or `path`.
    #[serde(default)]
    pub text: Option<String>,
    /// The CSV file to read. Give this or `text`.
    #[serde(default)]
    pub path: Option<String>,
    /// Where the file's points lie. Required: a file's convention is never guessed.
    pub coordinates: WeldImportCoordinates,
    /// Two spots on the same sheets this near or nearer are one spot twice, mm (default 0.05).
    #[serde(default)]
    pub duplicate_distance: Option<f64>,
    /// Import the rows that fit and report the rest (default false: one failing row imports nothing).
    #[serde(default)]
    pub partial: Option<bool>,
    /// The system or data set the file's ids belong to. An id is there once per system; with none,
    /// once among the points without one. Never taken from the file or its path.
    #[serde(default)]
    pub system: Option<String>,
}

/// One row imported: the weld it became.
#[derive(Debug, solidcraft_derive::SerializeJson, JsonSchema)]
pub struct WeldImportedPoint {
    /// The row in the file, the header being row 1.
    pub row: usize,
    /// The row's id, as saved on the spot's point.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub external_id: Option<String>,
    /// Shared document identity of the new weld.
    pub id: u64,
    /// Visible weld number, W1, W2, etc.
    pub number: String,
}

/// One row left out, with why.
#[derive(Debug, solidcraft_derive::SerializeJson, JsonSchema)]
pub struct WeldImportFailedRow {
    /// The row in the file, the header being row 1.
    pub row: usize,
    /// The column the problem is in, when it is in one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub field: Option<String>,
    pub reason: String,
}

/// What an import did: one weld a row imported, and the rows a partial import left out.
#[derive(Debug, solidcraft_derive::SerializeJson, JsonSchema)]
pub struct WeldPointsImported {
    pub imported: Vec<WeldImportedPoint>,
    /// Rows left out. Empty unless `partial` was asked for.
    pub failed: Vec<WeldImportFailedRow>,
    /// Parameter diagnostics in warn mode.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
