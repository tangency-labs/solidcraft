//! Contracts and result types for the commands in `cmd/print_bridges.rs` (#21070).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::types::{Point3, StringList};

/// What a hole's print bridge does: follow the search, or the user's say.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum BridgeStateParam {
    /// A floor where the search finds one.
    Auto,
    /// A floor, whenever the search finds the hole.
    On,
    /// No floor.
    Off,
    /// The next state after the hole's own: auto, on, off, auto.
    Toggle,
}

/// What kind of overhang a bridge floors.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum BridgeKindOut {
    /// A downward step with a smaller hole continuing upward (a counterbore printed upside down).
    Step,
    /// The round roof of a horizontal hole.
    Roof,
}

/// Find the holes that would print unsupported along the design's print direction: the planar
/// steps facing down with a smaller hole continuing upward, and the round roofs of horizontal
/// holes, each with the state the user gave it (`intent.print_bridges.set`) and where its
/// one-layer floor goes. Exact geometry; changes nothing. Read-only.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct DetectParams {
    /// The bodies to search: a name or a list of names. Default: every solid body.
    #[serde(default)]
    pub bodies: Option<StringList>,
}

/// List every saved bridge choice and every hole found, with the print direction and layer
/// height. A choice whose hole is no longer found (its face is gone, or it no longer needs a
/// floor) is listed with `detected: false`. Read-only.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct ListParams {}

/// Switch one hole's print bridge. Name the hole by its body and wall face, or by a point on
/// its wall, on the step face it opens onto, or on the circle where they meet.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct SetParams {
    /// The body, by name.
    pub body: String,
    /// The hole's wall face, by its persistent name (as `intent.print_bridges.detect` reports).
    #[serde(default)]
    pub wall: Option<String>,
    /// Instead of `wall`: a point on the hole's wall, its step face or the edge between them,
    /// in mm.
    #[serde(default)]
    pub point: Option<Point3>,
    /// What to do with the hole. Default: toggle.
    #[serde(default)]
    pub state: Option<BridgeStateParam>,
}

/// Set the print direction and the layer height the design's print bridges use. Give either or
/// both; what is left out stays.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct SettingsParams {
    /// The direction the layers stack along (up when printing) as `[x, y, z]`, any non-zero
    /// length, in design coordinates. Default: unchanged (a new design uses +Z).
    #[serde(default)]
    pub direction: Option<Point3>,
    /// The layer height in mm, from 0.01 to 5. Default: unchanged (a new design uses 0.2).
    #[serde(default)]
    pub layer_height: Option<f64>,
}

/// One hole.
#[derive(Debug, Serialize, JsonSchema)]
pub struct BridgeOut {
    /// The body as the model shows it.
    pub body: String,
    /// What it is. Absent when the search no longer finds the hole.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<BridgeKindOut>,
    /// The step face's persistent name; absent for a horizontal hole.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub face: String,
    /// The hole wall's persistent name: what the user's choice is held by.
    pub wall: String,
    /// The user's choice: auto, on or off.
    pub state: String,
    /// The search finds the hole now.
    pub detected: bool,
    /// An export adds a floor here.
    pub active: bool,
    /// Where the floor is centred, in mm. Absent when not detected.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<[f64; 3]>,
    /// The floor's radius (a step's disc, or the roof hole's radius), in mm.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub radius_mm: Option<f64>,
}

/// What `intent.print_bridges.detect` and `intent.print_bridges.list` return.
#[derive(Debug, Serialize, JsonSchema)]
pub struct BridgesResult {
    /// The print direction (unit).
    pub direction: [f64; 3],
    /// The layer height in mm.
    pub layer_height: f64,
    /// The holes.
    pub bridges: Vec<BridgeOut>,
    /// How many of them get a floor in an export.
    pub active: usize,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// What `intent.print_bridges.set` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SetResult {
    /// The hole as it is now.
    pub bridge: BridgeOut,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// What `intent.print_settings.set` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SettingsResult {
    /// The print direction (unit).
    pub direction: [f64; 3],
    /// The layer height in mm.
    pub layer_height: f64,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::{DetectParams, ListParams, SetParams, SettingsParams};
    use crate::schema::input_schema_for;
    use crate::schema::tests::assert_keys;

    #[test]
    fn schemas_and_the_key_check_agree() {
        assert_keys(input_schema_for::<DetectParams>(), &["bodies"]);
        assert_keys(input_schema_for::<ListParams>(), &[]);
        assert_keys(input_schema_for::<SetParams>(), &["body", "point", "state", "wall"]);
        assert_keys(input_schema_for::<SettingsParams>(), &["direction", "layer_height"]);
    }
}
