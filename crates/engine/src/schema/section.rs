//! Section clipping contract. Explicit planes use numerical millimetre coordinates.
use super::{AxisDir, LengthExpr, Point3, StringList, present};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Which placed bodies the plane cuts. Names refer to individual bodies in the world state.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Scope {
    All,
    Include(Vec<String>),
    Exclude(Vec<String>),
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum Plane {
    Name(String),
    Id(u64),
    Explicit { origin: Option<Point3>, normal: AxisDir },
}
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct SectionParams {
    /// Follow the named construction plane (true), or place the given world cut relative to this support.
    /// Requires a saved section. Omit to keep the cut fixed.
    pub follow: Option<SectionReference>,
    /// World X direction of the cut and pivot before storing them relative to the reference.
    pub x_direction: Option<AxisDir>,
    pub pivot: Option<Point3>,
    /// XY/XZ/YZ, construction name/id, or {origin?,normal}. Defaults to the support frame with an explicit reference.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Plane")]
    pub plane: Option<Plane>,
    /// Omit to keep the current choice on replace, or cut all bodies for a new plane.
    pub scope: Option<Scope>,
    /// Cut to a box: hide everything outside it. It is made of three slices, one square to each
    /// world axis, so it uses all 6 planes and stands alone.
    #[serde(rename = "box")]
    pub to_box: Option<SectionBoxParams>,
    /// Signed distance against the original plane normal (positive cuts more away), in design units or an expression.
    pub offset: Option<LengthExpr>,
    /// World coordinate on a named plane's normal axis; mutually exclusive with offset.
    pub at: Option<LengthExpr>,
    pub flip: Option<bool>,
    /// Keep only a slab this thick about the plane, hiding both sides (0: just the cut), in
    /// design units or an expression; without it the normal side alone is hidden.
    pub slice: Option<LengthExpr>,
    pub hatch: Option<bool>,
    pub clear: Option<bool>,
    /// Add the plane to the section instead of replacing it (at most 6 planes).
    pub add: Option<bool>,
    /// Move this plane (by id) to `plane`, keeping the others.
    pub replace: Option<u64>,
    /// Take this plane (by id) out of the section.
    pub remove: Option<u64>,
    /// Hide planes (by id): they stay in the section and cut nothing.
    pub hide: Option<PlaneIds>,
    /// Show hidden planes (by id) again.
    pub show: Option<PlaneIds>,
    /// The Analysis folder's eye: false hides the planes on show until true brings them back.
    pub folder: Option<bool>,
    /// Keep the plane made or moved as a saved section of this name (one plane, on show),
    /// replacing a saved section of that name, in the same undo step.
    pub save: Option<String>,
    /// With `save`: the id of the plane of that saved section which the plane made or moved takes
    /// the place of; the saved section's other planes stay in it. Left out: that one plane alone.
    pub save_plane: Option<u64>,
}
/// The box to cut to: `around` parts with `space` between, or from `min` to `max`.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct SectionBoxParams {
    /// The parts to put it around: world bodies, or components (with everything inside them), by
    /// name. Default: every visible body.
    pub around: Option<StringList>,
    /// How far the box stands off the parts on every side, 0 or more, in design units or an
    /// expression (default 5 mm).
    pub space: Option<LengthExpr>,
    /// The box's lowest corner [x, y, z], in the world (mm); give it with `max`, without `around`
    /// and `space`.
    pub min: Option<Point3>,
    /// The box's highest corner [x, y, z], in the world (mm).
    pub max: Option<Point3>,
}
/// A one-time pick. A face or edge index is converted to persistent topology on save.
#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(untagged, deny_unknown_fields)]
pub enum SectionReference {
    Named(bool),
    Construction {
        feature: u64,
        #[serde(default)]
        path: Vec<u64>,
    },
    Face {
        body: String,
        face: usize,
    },
    Edge {
        body: String,
        edge: usize,
    },
    Saved {
        saved: u64,
        plane: u64,
    },
}

/// One plane's id or a list of them.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum PlaneIds {
    One(u64),
    Many(Vec<u64>),
}
#[derive(Serialize, JsonSchema)]
pub struct Section {
    pub id: u64,
    pub origin: [f64; 3],
    pub normal: [f64; 3],
    pub hatch: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub axis: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at: Option<f64>,
    /// A slice's thickness.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub slice: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<Scope>")]
    pub scope: Option<solidcraft_doc::saved_sections::SectionScope>,
}
#[derive(Serialize, JsonSchema)]
pub struct SectionResult {
    pub section: Option<Section>,
    /// Every plane of the section, by id.
    pub planes: Vec<SectionPlaneState>,
    /// The box the section cuts to, when its planes are the three slices of one.
    #[serde(rename = "box", skip_serializing_if = "Option::is_none")]
    pub to_box: Option<SectionBox>,
    /// While the Analysis folder is hidden: the ids that come back with it.
    pub folder: Option<Vec<u64>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
/// A box a section cuts to, in the world (mm).
#[derive(Serialize, JsonSchema)]
pub struct SectionBox {
    /// Its lowest corner.
    pub min: [f64; 3],
    /// Its highest corner.
    pub max: [f64; 3],
    /// Its size along X, Y and Z.
    pub size: [f64; 3],
    /// The bodies it was put around, when `around` named some.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub around: Vec<String>,
    /// Why nothing shows, when no visible body reaches into the box.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}
#[derive(Serialize, JsonSchema)]
pub struct SectionPlaneState {
    /// Attached planes always report whether this is only their last known location.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stale: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reference: Option<String>,
    pub id: u64,
    pub origin: [f64; 3],
    pub normal: [f64; 3],
    pub hidden: bool,
    /// A slice's thickness.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub slice: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<Scope>")]
    pub scope: Option<solidcraft_doc::saved_sections::SectionScope>,
}

/// Keep the Section Analysis on show as a named one of the design (`inspect.section.save`). One
/// undo step. A saved section of the same name is replaced.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct SectionSaveParams {
    /// The name, 1 to 128 characters once surrounding spaces are cut.
    pub name: String,
    /// Keep only this plane of the section (by id), as one on show, instead of the whole section.
    pub plane: Option<u64>,
}

/// Show a saved section (`inspect.section.show`): in place of the one on show, or with `add`
/// beside the planes on show.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct SectionShowParams {
    /// The saved section, by name.
    pub section: String,
    /// Add instead of replacing. Coincident fixed cuts share a slot. An attached cut shares
    /// a slot only with the same saved plane, since different supports can move apart.
    /// Each distinct cut counts towards the limit, even when the planes coincide.
    pub add: Option<bool>,
}

/// A saved section by name (`inspect.section.delete`).
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct SectionNamedParams {
    /// The saved section, by name.
    pub section: String,
}

/// Rename a saved section (`inspect.section.rename`). One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct SectionRenameParams {
    /// The saved section to rename, by name.
    pub section: String,
    /// The new name, 1 to 128 characters once surrounding spaces are cut; no other saved
    /// section may have it.
    pub name: String,
}

/// `inspect.section.list` takes no parameters.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct SectionListParams {}

/// What `inspect.section.save` and `inspect.section.rename` return.
#[derive(Serialize, JsonSchema)]
pub struct SectionSaved {
    /// The name the section is kept under.
    pub section: String,
    /// How many planes it holds, hidden ones included.
    pub planes: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// What `inspect.section.show` returns.
#[derive(Serialize, JsonSchema)]
pub struct SectionShown {
    /// The saved section now on show.
    pub section: String,
    /// Every plane of the section by id, hidden ones included.
    pub planes: Vec<SectionPlaneState>,
    /// The box the section cuts to, when its planes are the three slices of one.
    #[serde(rename = "box", skip_serializing_if = "Option::is_none")]
    pub to_box: Option<SectionBox>,
    /// Whether the cut faces are hatched.
    pub hatch: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// What `inspect.section.delete` returns.
#[derive(Serialize, JsonSchema)]
pub struct SectionDeleted {
    /// The name of the saved section that is gone.
    pub deleted: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// One saved section, as `inspect.section.list` gives it.
#[derive(Serialize, JsonSchema)]
pub struct SectionEntry {
    pub id: u64,
    pub name: String,
    pub planes: Vec<SectionPlaneState>,
    /// The box it cuts to, when its planes are the three slices of one.
    #[serde(rename = "box", skip_serializing_if = "Option::is_none")]
    pub to_box: Option<SectionBox>,
    pub hatch: bool,
}

/// What `inspect.section.list` returns.
#[derive(Serialize, JsonSchema)]
pub struct SectionListResult {
    /// The design's saved sections, in the order they were made.
    pub sections: Vec<SectionEntry>,
    /// The saved section the planes on show are exactly those of, if any.
    pub shown: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// Measure where a plane cuts the bodies (`inspect.section.measure`), without showing a section.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct SectionMeasureParams {
    /// XY/XZ/YZ, construction name/id, or {origin?,normal}.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Plane")]
    pub plane: Option<Plane>,
    /// Signed distance against the plane's normal, in design units or an expression.
    pub offset: Option<LengthExpr>,
    /// World coordinate on a named plane's normal axis; mutually exclusive with offset.
    pub at: Option<LengthExpr>,
    /// The world bodies to measure, hidden or not (default: the visible bodies the plane cuts).
    pub bodies: Option<StringList>,
}

/// What `inspect.section.measure` returns.
#[derive(Serialize, JsonSchema)]
pub struct SectionMeasured {
    /// A point on the plane.
    pub origin: [f64; 3],
    /// The plane's unit normal.
    pub normal: [f64; 3],
    /// The direction of the X axis the second moments are about: along the world's X as seen on the
    /// plane, or its Y on a plane square to X.
    pub x_axis: [f64; 3],
    /// The direction of the Y axis: a quarter turn to the left of X, seen from the side the normal
    /// points to.
    pub y_axis: [f64; 3],
    /// The area of the cut over every body measured.
    pub area_mm2: f64,
    /// The bodies measured.
    pub bodies: Vec<SectionBody>,
    /// The bodies left out of `area_mm2`, with why.
    pub unmeasured: Vec<SectionUnmeasured>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// One body's section.
#[derive(Serialize, JsonSchema)]
pub struct SectionBody {
    pub body: String,
    /// The area of its regions, their holes taken away.
    pub area_mm2: f64,
    /// The length of every loop of its regions, outer loops and holes.
    pub perimeter_mm: f64,
    /// How many separate regions the section has.
    pub region_count: usize,
    /// The centre of area of its regions together, in the world (mm); left out without a region.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub centroid: Option<[f64; 3]>,
    /// The second moments of area of its regions together, about axes through `centroid`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub second_moments: Option<SecondMoments>,
    pub regions: Vec<SectionRegion>,
}

/// One separate region of a body's section.
#[derive(Serialize, JsonSchema)]
pub struct SectionRegion {
    /// Its area, its holes taken away.
    pub area_mm2: f64,
    /// The length of its outer loop and its holes.
    pub perimeter_mm: f64,
    /// Its centre of area, in the world (mm).
    pub centroid: [f64; 3],
    /// How many holes it has.
    pub holes: usize,
    /// Its second moments of area, about axes through its own centroid.
    pub second_moments: SecondMoments,
}

/// Second moments of area about a centroid, along the reply's `x_axis` and `y_axis`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, JsonSchema)]
pub struct SecondMoments {
    /// ∫ y² dA (mm⁴): bending about the X axis.
    pub ixx_mm4: f64,
    /// ∫ x² dA (mm⁴): bending about the Y axis.
    pub iyy_mm4: f64,
    /// ∫ x·y dA (mm⁴).
    pub ixy_mm4: f64,
}

/// A body `inspect.section.measure` could not measure.
#[derive(Serialize, JsonSchema)]
pub struct SectionUnmeasured {
    pub body: String,
    pub reason: String,
}
