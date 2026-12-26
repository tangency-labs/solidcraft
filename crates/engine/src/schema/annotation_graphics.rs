//! Contracts and replies of `annotation.graphics.*` in `cmd/annotation_graphics.rs`, and the count
//! of drawn annotations `file.insert_step` and `doc.open` give with `pmi: true`.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// What `annotation.graphics.list` takes.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct GraphicsListParams {
    /// Only this Import feature's (default: every STEP import's).
    #[serde(default)]
    pub feature: Option<u64>,
}

/// What `annotation.graphics.visibility` takes.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct GraphicsVisibilityParams {
    /// Whether to show them.
    pub visible: bool,
    /// Only this Import feature's (default: every STEP import's).
    #[serde(default)]
    pub feature: Option<u64>,
    /// Only those one saved view of the file shows, by its name.
    #[serde(default)]
    pub view: Option<String>,
    /// Only these, by entity number, 1..10000.
    #[serde(default)]
    #[schemars(length(min = 1, max = 10000))]
    pub items: Option<Vec<u64>>,
}

/// What `annotation.graphics.visibility` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct GraphicsVisibilityResult {
    pub visible: bool,
    pub imports: Vec<ImportDrawings>,
    /// One line for each import whose drawings cannot be read, with why.
    pub not_read: Vec<String>,
}

/// How many drawings of one import are shown. Left out while its file is still being read.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ImportDrawings {
    /// The Import feature.
    pub feature: u64,
    /// Those shown now.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shown: Option<usize>,
    /// Those the view can show.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub of: Option<usize>,
    /// Those it cannot show: the file has several parts they could be on and does not say which.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub no_part: Option<usize>,
}

/// What `annotation.graphics.list` returns.
#[derive(Debug, Default, Serialize, JsonSchema)]
pub struct GraphicsListResult {
    pub drawings: Vec<Drawing>,
    pub counts: DrawingsCount,
    /// One line for each drawing left out and each view, link or plane that cannot be followed,
    /// with why.
    pub not_read: Vec<String>,
}

/// How many annotations a STEP file draws. None of them counts as a tolerance or a datum.
#[derive(Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DrawingsCount {
    /// Annotations drawn as lines and triangles.
    pub drawn: usize,
    /// Those of them the file holds no data for, such as a value: only the drawing says it.
    pub without_data: usize,
    /// Annotations the file gives a place for and no drawing.
    pub place_only: usize,
}

impl DrawingsCount {
    pub(crate) fn add(&mut self, drawn: bool, data: bool) {
        self.drawn += usize::from(drawn);
        self.without_data += usize::from(drawn && !data);
        self.place_only += usize::from(!drawn);
    }
}

/// One annotation a STEP file draws. Lengths are mm, in the axes of the part as its file has them.
#[derive(Debug, Serialize, JsonSchema)]
pub struct Drawing {
    /// The Import feature that keeps the file.
    pub feature: u64,
    /// Its entity number in the STEP file.
    pub item: u64,
    /// Its name in the file.
    pub name: String,
    /// The name of its geometric set, which writers give the kind (`flatness`, `datum`): a hint,
    /// not data. Empty when the file gives none.
    pub kind: String,
    /// The saved views that show it, by name.
    pub views: Vec<String>,
    /// The faces it points to.
    pub faces: Vec<DrawingFace>,
    /// The requirements it draws that the file also holds as data. Empty: it is only drawn.
    pub data: Vec<DrawingRecord>,
    /// The annotation plane the file puts it on. Some files draw it in front of or behind the plane:
    /// `drawn` says where its lines are.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plane: Option<Plane>,
    /// Its lines and triangles; left out when the file gives a place for it and no drawing.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub drawn: Option<Drawn>,
    /// Whether the view shows it.
    pub shown: bool,
}

/// A face of the file, and the face of the design that came from it.
#[derive(Debug, Serialize, JsonSchema)]
pub struct DrawingFace {
    /// Its entity number in the STEP file.
    pub record: u64,
    /// The body it is on now; left out when the design has no such face, as with a part the file
    /// gives as triangles.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
    /// Its name on that body.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub face: Option<String>,
}

/// A requirement the file holds as data.
#[derive(Debug, Serialize, JsonSchema)]
pub struct DrawingRecord {
    /// `datum`, `dimension` or `tolerance`.
    pub kind: String,
    /// Its entity number in the STEP file.
    pub record: u64,
}

/// The plane an annotation lies on.
#[derive(Debug, Serialize, JsonSchema)]
pub struct Plane {
    pub origin: [f64; 3],
    pub normal: [f64; 3],
    /// Its reading direction.
    pub x: [f64; 3],
}

/// The size of a drawing.
#[derive(Debug, Serialize, JsonSchema)]
pub struct Drawn {
    /// Points its lines and triangles run through; a circle has none.
    pub points: usize,
    /// The least coordinates of its box.
    pub min: [f64; 3],
    /// The greatest coordinates of its box.
    pub max: [f64; 3],
    /// Width along the reading direction and height square to it; left out without a plane.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size_mm: Option<[f64; 2]>,
}
