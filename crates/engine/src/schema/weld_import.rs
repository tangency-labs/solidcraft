//! The contract and reply of `weld.import_points` (#24180).
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use solidcraft_doc::ids::ObjectId;

/// Where a file's points lie on the parts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum WeldImportCoordinates {
    /// On the outer face of the top sheet, in the design's coordinates, in millimetres.
    TopFace,
    /// Between the top sheet and a sheet under it, in the design's coordinates, in millimetres. Every
    /// row names its `top_sheet`. The point is moved square through that sheet to its outer face.
    Interface,
}

/// What becomes of a row whose spot the design has already.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum WeldImportDuplicates {
    /// It is the row's error.
    #[default]
    Refuse,
    /// The row is left out and listed in `skipped`: its id is on a spot of the design, or a spot is
    /// at its place. The weld stays as it is.
    Skip,
    /// The weld with the row's id takes the file's point, sheets and diameter; its number, label and
    /// other settings stay. A row at the place of a spot with another id, or none, is an error.
    Update,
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
    /// What becomes of a row whose spot the design has already (default refuse).
    #[serde(default)]
    pub duplicates: Option<WeldImportDuplicates>,
    /// Import the rows that fit and report the rest (default false: one failing row imports nothing).
    #[serde(default)]
    pub partial: Option<bool>,
    /// The group of the Welds folder the new welds go in, by name: the one there is, else a new one.
    #[serde(default)]
    pub group: Option<String>,
    /// The system or data set the file's ids belong to. An id is there once per system; with none,
    /// once among the points without one. Never taken from the file or its path.
    #[serde(default)]
    pub system: Option<String>,
}

/// One row imported: the weld it became.
#[derive(Debug, Serialize, JsonSchema)]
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
    /// How far the point was moved to the top sheet's outer face, mm. Only with `coordinates: interface`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub moved: Option<f64>,
}

/// One row skipped because the design has its spot, with why it is the same one.
#[derive(Debug, Serialize, JsonSchema)]
pub struct WeldImportSkippedRow {
    /// The row in the file, the header being row 1.
    pub row: usize,
    /// The row's id.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub external_id: Option<String>,
    /// Shared document identity of the weld that has the spot.
    pub id: u64,
    /// That weld's visible number, W1, W2, etc.
    pub number: String,
    /// The label shown in place of the number, where the weld has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    pub reason: String,
}

/// One row whose weld the design had, and which took the row's point, sheets and diameter.
#[derive(Debug, Serialize, JsonSchema)]
pub struct WeldImportUpdated {
    #[serde(flatten)]
    pub point: WeldImportedPoint,
    /// The label shown in place of the number, where the weld has one. (A weld just imported has none.)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

/// One id of the design that the file has no row for.
#[derive(Debug, Serialize, JsonSchema)]
pub struct WeldImportMissing {
    pub external_id: String,
    /// Shared document identity of the weld with that id.
    pub id: u64,
    /// That weld's visible number, W1, W2, etc.
    pub number: String,
    /// The label shown in place of the number, where the weld has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

/// One row left out, with why.
#[derive(Debug, Serialize, JsonSchema)]
pub struct WeldImportFailedRow {
    /// The row in the file, the header being row 1.
    pub row: usize,
    /// The column the problem is in, when it is in one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub field: Option<String>,
    pub reason: String,
}

/// What an import did: one weld a row imported, and the rows a partial import left out.
#[derive(Debug, Serialize, JsonSchema)]
pub struct WeldPointsImported {
    pub imported: Vec<WeldImportedPoint>,
    /// The welds the design had that took their row's point, sheets and diameter, or had them
    /// already. Only with `duplicates: update`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub updated: Vec<WeldImportUpdated>,
    /// Rows whose spot the design had. Only with `duplicates: skip`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skipped: Vec<WeldImportSkippedRow>,
    /// Welds with an id of this `system` that is not in the file. They stay as they are. Only with
    /// `duplicates: skip` or `update`, for a file that has ids.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub missing: Vec<WeldImportMissing>,
    /// The group the new welds are in, when `group` was asked for and there are any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<u64>")]
    pub group: Option<ObjectId>,
    /// Rows left out. Empty unless `partial` was asked for.
    pub failed: Vec<WeldImportFailedRow>,
    /// Parameter diagnostics in warn mode.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
