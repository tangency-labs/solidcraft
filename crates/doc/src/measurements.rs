//! Kept measurements (#39287): what was measured, not the number, so a value can never be out of
//! date. Each names its faces, edges or bodies the way a review markup does (the body, the feature
//! that made it, the lasting name and the point picked) and, in an assembly, which placement of
//! the body. `measurement.list` finds them in the model as it is now and measures them again.

use serde::{Deserialize, Serialize};

use crate::ids::ObjectId;

/// Most measurements a design keeps.
pub const MAX_MEASUREMENTS: usize = 1000;
/// Longest name a measurement may have (characters).
pub const MAX_MEASUREMENT_NAME_CHARS: usize = 128;

/// A measurement kept with the design. The words a newer version may add (`value`, an item's
/// `type`) are read as text, so a design that holds one still opens and keeps it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct KeptMeasurement {
    #[serde(deserialize_with = "crate::notes::read_numbered_note_id")]
    pub id: ObjectId,
    #[serde(default)]
    pub name: String,
    /// What is measured of the items: `distance`, `diameter` and so on (`measurement.add`).
    #[serde(default)]
    pub value: String,
    /// The one or two things measured, in the order they were picked.
    #[serde(default)]
    pub items: Vec<MeasuredItem>,
}

/// A face, an edge or a body a kept measurement measures.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MeasuredItem {
    /// `face`, `edge` or `body`.
    #[serde(rename = "type")]
    pub kind: String,
    /// The body in its own component, whatever its placements are called.
    pub body: String,
    /// The feature that made the body: finds it again after a rename.
    pub maker: u64,
    /// The lasting name of the face or edge (`model.faces`, `model.edges`); empty for a body.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub name: String,
    /// The point picked on it, in the body's own coordinates (mm), so it stays on the body when
    /// its component moves.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at: Option<[f64; 3]>,
    /// The configuration that was active when it was picked.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub config: Option<String>,
    /// The body's component when it was picked (0: the design's root).
    #[serde(skip_serializing_if = "is_root")]
    pub component: u64,
    /// Which placement of the component: occurrence ids from the top. Empty at the root.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub path: Vec<u64>,
    /// That placement's name then, to say what is gone once it is deleted.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub placed: String,
    /// The body is gone and another body of the same feature was given its name since.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub gone: bool,
}

fn is_root(component: &u64) -> bool {
    *component == 0
}

impl KeptMeasurement {
    /// Whether `name` can name a measurement: 1 to [`MAX_MEASUREMENT_NAME_CHARS`] characters, not
    /// blank, on one line.
    pub fn name_is_valid(name: &str) -> bool {
        !name.trim().is_empty() && name.chars().count() <= MAX_MEASUREMENT_NAME_CHARS && !name.chars().any(char::is_control)
    }
}
