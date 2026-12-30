//! Contract of `solid.tab_slot` (`cmd/tab_slot.rs`).

use schemars::{JsonSchema, Schema};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::features::FeatureResult;
use super::types::{DogboneSideParam, FeatureCommon, LengthExpr, NumberExpr, Point3, TabSlotReliefParam, feature_common};

/// A plate: a body by name, or the body and a point that chooses between several contact planes
/// of a pair.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum PlateParam {
    /// The body's name.
    Body(String),
    /// The body, and a point near the contact plane to use.
    Picked {
        body: String,
        #[serde(default)]
        near: Option<Point3>,
        /// The plate's key, a whole number from 1 that names its tabs or slots and is kept on an
        /// edit. Default: the next free key.
        #[serde(default)]
        #[schemars(with = "Option<u32>", range(min = 1))]
        key: Option<Value>,
    },
}

/// Each side needs its plates by name, by upstream feature, or both: the handler refuses a call
/// with neither, so the contract says so before the call.
fn plates_or_plate_features(schema: &mut Schema) {
    schema.insert(
        "allOf".into(),
        json!([
            {"anyOf": [{"required": ["tab_plates"]}, {"required": ["tab_plate_features"]}]},
            {"anyOf": [{"required": ["slot_plates"]}, {"required": ["slot_plate_features"]}]}
        ]),
    );
}

/// Tabs on the tab plates' edges where they meet the slot plates, and matching slots cut through
/// the slot plates, for laser-cut or routed boxes and frames. Every tab plate is tried against
/// every slot plate; a pair that cannot be cut is skipped and named in the reply. A sheet metal or
/// mesh body is refused as a pick. A plate that is sheet metal when the feature is built (an earlier
/// feature made it so) has its pairs skipped as waiting for the sheet metal route, not built yet
/// (`sheet_route_not_built`); one that is a mesh body then has its pairs skipped as `not_solid`.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = plates_or_plate_features)]
pub struct TabSlotParams {
    /// The plates that get tabs, 1 to 64, each once and not a slot plate. May be omitted when
    /// `tab_plate_features` is given.
    #[serde(default)]
    pub tab_plates: Vec<PlateParam>,
    /// Upstream features whose live created bodies are resolved as tab plates alongside
    /// `tab_plates`, tracked across rebuilds as their body counts change.
    #[serde(default)]
    pub tab_plate_features: Option<super::types::FeatureRefList>,
    /// The plates that get slots, 1 to 64, each once. May be omitted when `slot_plate_features`
    /// is given.
    #[serde(default)]
    pub slot_plates: Vec<PlateParam>,
    /// Upstream features whose live created bodies are resolved as slot plates alongside
    /// `slot_plates`, tracked across rebuilds as their body counts change.
    #[serde(default)]
    pub slot_plate_features: Option<super::types::FeatureRefList>,
    /// Tabs per stretch, a whole number 1 to 100. Not with `spacing`. Default: as many as fit.
    #[serde(default)]
    pub count: Option<NumberExpr>,
    /// Center to center between tabs, more than 0. Not with `count`.
    #[serde(default)]
    pub spacing: Option<LengthExpr>,
    /// A tab's width, more than 0. Default: three times the tab plate's thickness.
    #[serde(default)]
    pub tab_width: Option<LengthExpr>,
    /// From a stretch's end to the nearest tab, 0 or more. Default: the tab width.
    #[serde(default)]
    pub end_distance: Option<LengthExpr>,
    /// The room at each end of a tab in its slot, along the edge, 0 or more. Default: 0.1 mm.
    #[serde(default)]
    pub clearance: Option<LengthExpr>,
    /// The room each side of a tab's faces in its slot, across the tab plate's thickness, 0 or
    /// more. Default: the clearance.
    #[serde(default)]
    pub thickness_clearance: Option<LengthExpr>,
    /// How far a tab stands out past the slot plate's far face. Default: 0.
    #[serde(default)]
    pub protrusion: Option<LengthExpr>,
    /// Seed of the tab width variation, a whole number from 0. The same seed gives the same
    /// widths. Default: 1000.
    #[serde(default)]
    pub seed: Option<NumberExpr>,
    /// Vary each tab's width by up to this much either way, 0 or more. Default: 0 (off). A tab is
    /// never under a tenth of the tab width and the layout keeps its end distances and spaces;
    /// the slots follow the tabs, so both plates carry the same layout.
    #[serde(default)]
    pub width_jitter: Option<LengthExpr>,
    /// Chamfer the two outer corners of each tab's free end by this much, so the tabs enter the
    /// slots easily. Default: 0 (off). The slot is not chamfered. Refused at half the tab width
    /// or more, and at the tab's length or more.
    #[serde(default)]
    pub tip_chamfer: Option<LengthExpr>,
    /// The router relief at the joint's inside corners: the slots' four corners and, with
    /// `relief_tab_roots`, each tab's two roots on the tab plate. Default: none (a laser joint).
    #[serde(default)]
    pub relief: Option<TabSlotReliefParam>,
    /// The router bit's diameter, more than 0: each relief is a round of this size. Needed with a
    /// `relief`, refused without one. A slot the bit is wider than is left out (`bit_too_wide`),
    /// as is one whose corner reliefs meet along a wall (`reliefs_meet`).
    #[serde(default)]
    pub bit_diameter: Option<LengthExpr>,
    /// T-bone relief only: which wall at each corner a relief bites. Default: longer.
    #[serde(default)]
    pub relief_side: Option<DogboneSideParam>,
    /// Also relieve each tab's two roots on the tab plate. Only with a `relief`. Default: true.
    #[serde(default)]
    pub relief_tab_roots: Option<bool>,
    /// The lowest key a new plate may get. The feature stores it, and Edit Feature sends it back,
    /// so an edit never hands out a removed plate's key again. Default: 1.
    #[serde(default)]
    #[schemars(with = "Option<u32>")]
    pub next_plate_key: Option<Value>,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: FeatureCommon,
}

/// A stretch or tab of a cut plate joint that was not made.
#[derive(Debug, Serialize, JsonSchema)]
pub struct TabSlotLeftOutResult {
    /// The reason id (`too_short`, `spacing_too_small`, `at_edge`, `over_hole`, `bit_too_wide`,
    /// `reliefs_meet`, ...).
    pub reason: String,
    /// Why, in words.
    pub detail: String,
}

/// A plate joint that was cut.
#[derive(Debug, Serialize, JsonSchema)]
pub struct TabSlotJointResult {
    pub tab_plate: String,
    pub slot_plate: String,
    /// The tabs it made.
    pub tabs: usize,
    pub left_out: Vec<TabSlotLeftOutResult>,
}

/// A plate pair that met but was not cut.
#[derive(Debug, Serialize, JsonSchema)]
pub struct TabSlotSkipResult {
    pub tab_plate: String,
    pub slot_plate: String,
    /// The reason id (`swapped`, `sheet_metal`, `plate_missing`, ...).
    pub reason: String,
    /// Why, in words.
    pub detail: String,
    pub left_out: Vec<TabSlotLeftOutResult>,
}

/// A plate's tool faces over the made joints.
#[derive(Debug, Serialize, JsonSchema)]
pub struct TabSlotToolFaces {
    pub body: String,
    pub faces: usize,
}

/// What `solid.tab_slot` returns: the feature, and what its evaluation cut.
#[derive(Debug, Serialize, JsonSchema)]
pub struct TabSlotResult {
    #[serde(flatten)]
    pub feature: FeatureResult,
    /// The plate joints cut, in the order they were cut.
    pub plate_joints: Vec<TabSlotJointResult>,
    /// The plate pairs that met but were not cut.
    pub skipped: Vec<TabSlotSkipResult>,
    /// Tabs made.
    pub tabs: usize,
    /// Slots cut (one per tab).
    pub slots: usize,
    /// Each plate's tool faces.
    pub tool_faces: Vec<TabSlotToolFaces>,
}
