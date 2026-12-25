//! `sketch.from_section`: a sketch of what a section cuts.
use super::section::Plane;
use super::{StringList, present};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// A new sketch on a section's plane with the cut of the bodies in it (`sketch.from_section`).
/// One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct SketchFromSectionParams {
    /// The plane of the section to sketch, by its id, shown or hidden (default: the only plane on
    /// show). A slice is sketched on the plane it is about.
    pub section: Option<u64>,
    /// The plane instead of a section's: XY/XZ/YZ, construction name/id, or {origin?,normal}.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Plane")]
    pub plane: Option<Plane>,
    /// The world bodies to cut, hidden or not (default: every visible solid body).
    pub bodies: Option<StringList>,
    /// The sketch's name.
    pub name: Option<String>,
}

/// What `sketch.from_section` returns.
#[derive(Serialize, JsonSchema)]
pub struct SectionSketch {
    /// The new sketch, finished.
    pub sketch: u64,
    pub name: String,
    /// The bodies whose cut it holds and follows.
    pub bodies: Vec<String>,
    /// The links that keep its curves on the bodies, as `sketch.intersect` gives them.
    pub links: Vec<String>,
    /// The bodies left out, with why: also one whose cut is the same as another's, which the
    /// sketch follows instead. A visible body the plane misses is not one of them.
    pub skipped: Vec<SectionSketchSkipped>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// A body `sketch.from_section` left out.
#[derive(Serialize, JsonSchema)]
pub struct SectionSketchSkipped {
    pub body: String,
    pub reason: String,
}
