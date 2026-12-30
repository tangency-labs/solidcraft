//! Kept measurements (#39287): what was measured, not the number, so a value can never be out of
//! date. Each names its faces, edges or bodies the way a review markup does (the body, the feature
//! that made it, the lasting name and the point picked) and, in an assembly, which placement of
//! the body. `measurement.list` finds them in the model as it is now and measures them again.

use serde::{Deserialize, Serialize};

use crate::Document;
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
    /// Show the current reading in the model view even after closing Measure.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub show_callout: bool,
    /// Top left as fractions of the available travel in the view. None until dragged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub callout_position: Option<[f32; 2]>,
}

/// A body in the source design of a flat link, before the import assigns local names.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct MeasuredSource {
    pub maker: u64,
    pub body: String,
    pub path: Vec<u64>,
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
    /// The point picked on it (one inside it, where others of its name are beside it), in the body's
    /// own coordinates (mm), so it stays on the body when its component moves, and where its `maker`
    /// put the body: before a Move in place or a move to another component.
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
    /// The source body was suppressed when its component became a link. Until it returns,
    /// `maker` identifies the import and `path` the placement of that link.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub deferred: Option<MeasuredSource>,
    /// The body is gone and another body of the same feature was given its name since.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub gone: bool,
}

impl MeasuredItem {
    /// Bind a deferred pick to its unique local body. Import carries each source face under
    /// the same role as a linked canvas.
    pub fn resume_linked_body(&mut self, local: &str) {
        self.body = local.to_string();
        let linked = |name: &str| format!("F{}:{}", self.maker, crate::lineage::link_role(self.maker, name, 0));
        match self.kind.as_str() {
            "face" => self.name = linked(&self.name),
            "edge" => {
                let mut faces: Vec<_> = self.name.split('|').map(linked).collect();
                faces.sort_unstable();
                self.name = faces.join("|");
            }
            _ => {}
        }
        self.deferred = None;
    }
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

impl Document {
    /// Kept measurements follow their body through `renames`, made at once: the feature that made
    /// each body, its old name and its new one. A body of the same old name that another feature
    /// made (suppressed now, say) keeps its measurements under that name. One of a body that is
    /// gone stays gone when another body its feature made takes the name: found by that name it
    /// would give that body's value. A body Convert to Sheet Metal remade is the sheet's feature's:
    /// one measured before that keeps the name it had, and is found by the step.
    pub fn rename_measured_bodies(&mut self, renames: &[(u64, String, String)]) {
        if self.measurements.is_empty() || renames.is_empty() {
            return;
        }
        let mut measurements = std::mem::take(&mut self.measurements);
        for item in measurements.iter_mut().flat_map(|m| m.items.iter_mut()) {
            if item.deferred.is_some() {
                continue;
            }
            let its = |maker: &u64| item.maker == *maker || item.maker == 0;
            if let Some((.., new)) = renames.iter().find(|(maker, old, _)| *old == item.body && its(maker)) {
                item.body.clone_from(new);
            } else if renames.iter().any(|(maker, _, new)| *new == item.body && its(maker)) {
                item.gone = true;
            }
        }
        self.measurements = measurements;
    }
}

/// The bodies of feature `maker` whose names, stored in `before` place by place, are others in
/// `after`: its bodies built again found theirs taken. As [`Document::rename_measured_bodies`]
/// takes them. A name that only moved to another place is no rename.
pub fn renamed_in_place(maker: u64, before: &[String], after: &[String]) -> Vec<(u64, String, String)> {
    let moved = |(old, new): &(&String, &String)| old != new && !old.is_empty() && !new.is_empty() && !after.contains(old) && !before.contains(new);
    before.iter().zip(after).filter(moved).map(|(old, new)| (maker, old.clone(), new.clone())).collect()
}
