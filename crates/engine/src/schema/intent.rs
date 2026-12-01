//! Contracts and result types for the commands in `cmd/intent.rs`: manufacturing intent
//! (#21070, RFC 0023).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::types::{Point3, StringList};

/// How the design is made.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ModeParam {
    /// No process chosen: no intent applies and exports are as they always were.
    None,
    /// Fused deposition printing: print bridges.
    Fdm,
    /// Machining.
    Cnc,
}

/// What an item does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum IntentStateParam {
    /// Applies where the kind's search finds it.
    Auto,
    /// Applies wherever the search finds the thing.
    On,
    /// Never applies.
    Off,
    /// The next state after the item's own: auto, off, on, auto.
    Toggle,
}

/// Choose the design's fabrication mode: none (the default), fdm or cnc. Saved in the design;
/// the items are kept for every mode. Nothing in the model changes.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct ModeSetParams {
    /// The mode.
    pub mode: ModeParam,
}

/// Set a mode's settings. FDM has a print direction and a layer height; give either or both,
/// what is left out stays.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct SettingsSetParams {
    /// The mode the settings are for. Default: the design's mode (required while it is none).
    #[serde(default)]
    pub mode: Option<ModeParam>,
    /// FDM: the direction the layers stack along (up when printing) as `[x, y, z]`, any
    /// non-zero length, in design coordinates. Default: unchanged (a new design uses +Z).
    #[serde(default)]
    pub direction: Option<Point3>,
    /// FDM: the layer height in mm, from 0.01 to 5. Default: unchanged (a new design uses 0.2).
    #[serde(default)]
    pub layer_height: Option<f64>,
}

/// List the design's intent for its mode (or the one named): everything the kinds find with
/// the user's choice for each, and the saved items whose thing is no longer found. Read-only.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct ListParams {
    /// Only this kind of item (`print_bridge`). Default: every kind.
    #[serde(default)]
    pub kind: Option<String>,
    /// Read the intent as this mode, whatever the design's mode is. Default: the design's.
    #[serde(default)]
    pub mode: Option<ModeParam>,
}

/// Find what the kinds' rules find now on the exact geometry, in the design's mode (or the one
/// named). Changes nothing. Read-only.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct DetectParams {
    /// The bodies to search: a name or a list of names. Default: every solid body.
    #[serde(default)]
    pub bodies: Option<StringList>,
    /// Only this kind of item (`print_bridge`). Default: every kind.
    #[serde(default)]
    pub kind: Option<String>,
    /// Read the intent as this mode, whatever the design's mode is. Default: the design's.
    #[serde(default)]
    pub mode: Option<ModeParam>,
}

/// A value an item carries for one mode.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct ValueParam {
    /// The mode the value is for.
    pub mode: ModeParam,
    /// A number (give one of `number`, `text`, `flag`; none forgets the value).
    #[serde(default)]
    pub number: Option<f64>,
    /// Text.
    #[serde(default)]
    pub text: Option<String>,
    /// A yes or no.
    #[serde(default)]
    pub flag: Option<bool>,
}

/// Switch one item: name the thing by its body and first face, or by a point on one of its
/// faces; say what it does, whether the view shows it, and give a value for a mode.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct SetParams {
    /// The body, by name.
    pub body: String,
    /// The kind of item. Default: the first kind that finds something there.
    #[serde(default)]
    pub kind: Option<String>,
    /// The item's first face, by persistent name (as `intent.detect` reports in `target`).
    #[serde(default)]
    pub face: Option<String>,
    /// Instead of `face`: a point on one of the item's faces or the edge between them, in mm.
    #[serde(default)]
    pub point: Option<Point3>,
    /// What the item does. Default: toggle.
    #[serde(default)]
    pub state: Option<IntentStateParam>,
    /// Whether the view draws the item (its eye), apart from what it does.
    #[serde(default)]
    pub visible: Option<bool>,
    /// A value for one mode, for kinds that take one.
    #[serde(default)]
    pub value: Option<ValueParam>,
    /// Read the intent as this mode, whatever the design's mode is. Default: the design's.
    #[serde(default)]
    pub mode: Option<ModeParam>,
}

/// The FDM settings.
#[derive(Debug, Serialize, JsonSchema)]
pub struct FdmOut {
    /// The print direction.
    pub direction: [f64; 3],
    /// The layer height in mm.
    pub layer_height: f64,
}

/// One item.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ItemOut {
    /// The kind (`print_bridge`).
    pub kind: String,
    /// The body as the model shows it.
    pub body: String,
    /// What the kind calls this one (print bridge: `step` or `roof`). Absent when the search no
    /// longer finds it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub variant: Option<String>,
    /// The faces by persistent name; the first is what the user's choice is held by.
    pub target: Vec<String>,
    /// The user's choice: auto, on or off.
    pub state: String,
    /// The view draws it.
    pub visible: bool,
    /// The search finds it now.
    pub detected: bool,
    /// An export applies it: found, and not off.
    pub active: bool,
    /// Where it is, in mm. Absent when not detected.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<[f64; 3]>,
    /// A size, in mm (a bridge's disc or hole radius).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub radius_mm: Option<f64>,
}

/// What `intent.detect` and `intent.list` return.
#[derive(Debug, Serialize, JsonSchema)]
pub struct IntentResult {
    /// The mode the intent was read for.
    pub mode: String,
    /// The FDM settings.
    pub fdm: FdmOut,
    /// The items.
    pub items: Vec<ItemOut>,
    /// How many of them an export applies.
    pub active: usize,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// What `intent.set` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SetResult {
    /// The item as it is now.
    pub item: ItemOut,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// What `intent.mode.set` and `intent.settings.set` return.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ModeResult {
    /// The design's mode.
    pub mode: String,
    /// The FDM settings.
    pub fdm: FdmOut,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::{DetectParams, ListParams, ModeSetParams, SetParams, SettingsSetParams};
    use crate::schema::input_schema_for;
    use crate::schema::tests::assert_keys;

    #[test]
    fn schemas_and_the_key_check_agree() {
        assert_keys(input_schema_for::<ModeSetParams>(), &["mode"]);
        assert_keys(input_schema_for::<SettingsSetParams>(), &["direction", "layer_height", "mode"]);
        assert_keys(input_schema_for::<ListParams>(), &["kind", "mode"]);
        assert_keys(input_schema_for::<DetectParams>(), &["bodies", "kind", "mode"]);
        assert_keys(input_schema_for::<SetParams>(), &["body", "face", "kind", "mode", "point", "state", "value", "visible"]);
    }
}
