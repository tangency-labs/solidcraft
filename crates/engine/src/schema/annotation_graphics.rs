//! Contract and reply of `annotation.graphics.list` in `cmd/annotation_graphics.rs`, and the count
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
