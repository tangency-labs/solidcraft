//! Contracts and result types for the commands in `cmd/intent.rs`: manufacturing intent
//! (#21070, RFC 0023).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::types::{Point3, StringList, present};

/// The process of a setup.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ModeParam {
    /// No process chosen: no intent applies.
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

/// Add a setup: a way the design is made. The first one added becomes the active setup.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct SetupAddParams {
    /// What the person calls it (unique in the design).
    pub name: String,
    /// The process: none, fdm or cnc.
    pub process: ModeParam,
    /// A body (by name) the setup is for. Default: the whole design.
    #[serde(default)]
    pub body: Option<String>,
    /// FDM: the direction the layers stack along (up when printing) as `[x, y, z]`, any
    /// non-zero length, in design coordinates. Default +Z.
    #[serde(default)]
    pub direction: Option<Point3>,
    /// FDM: the layer height in mm, from 0.01 to 5. Default 0.2.
    #[serde(default)]
    pub layer_height: Option<f64>,
    /// FDM: the nozzle's line width in mm, from 0.05 to 5. Default 0.45.
    #[serde(default)]
    pub line_width: Option<f64>,
    /// FDM: the thinnest wall the print may keep, in mm (0 to 100; 0 is off). Default 0.8.
    #[serde(default)]
    pub min_wall: Option<f64>,
    /// Make it the active setup. Default: only when no setup is active.
    #[serde(default)]
    pub activate: Option<bool>,
}

/// Change a setup. Give what changes; what is left out stays.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct SetupSetParams {
    /// The setup, by id or name. Default: the active one.
    #[serde(default)]
    pub setup: Option<String>,
    /// A new name.
    #[serde(default)]
    pub name: Option<String>,
    /// A new process.
    #[serde(default)]
    pub process: Option<ModeParam>,
    /// A body (by name) the setup is for; an empty text makes it the whole design.
    #[serde(default)]
    pub body: Option<String>,
    /// FDM: the print direction `[x, y, z]`.
    #[serde(default)]
    pub direction: Option<Point3>,
    /// FDM: the layer height in mm, from 0.01 to 5.
    #[serde(default)]
    pub layer_height: Option<f64>,
    /// FDM: the line width in mm, from 0.05 to 5.
    #[serde(default)]
    pub line_width: Option<f64>,
    /// FDM: the thinnest wall in mm (0 to 100; 0 is off).
    #[serde(default)]
    pub min_wall: Option<f64>,
}

/// Move a counterbore's printing bridge from the hole to manufacturing intent. Only an older
/// design's counterbore has one (a new hole cannot set it).
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct MoveFromHoleParams {
    /// The hole feature, by id or name.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "super::edit::FeatureRef")]
    pub feature: Option<super::edit::FeatureRef>,
}

/// What `intent.move_from_hole` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct MoveFromHoleResult {
    /// The hole feature's id.
    pub feature: u64,
    /// The layer thickness the hole's flag had, in mm.
    pub layer_mm: f64,
    /// The FDM setup the print bridges are in (now the active setup).
    pub setup: SetupOut,
    /// The print bridges now on, one for each hole of the feature.
    pub items: Vec<ItemOut>,
    /// The window's view now shows manufacturing intent (as `intent.show` with `visible: true`
    /// does), so what moved is drawn; the design itself has no such setting.
    pub shows_intent: bool,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// Remove a setup. The items stay: they belong to the design.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct SetupRemoveParams {
    /// The setup, by id or name.
    pub setup: String,
}

/// Make a setup the active one: the view shows its intent. Without `setup` none is active.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct SetupActivateParams {
    /// The setup, by id or name. Default: none (no intent shows).
    #[serde(default)]
    pub setup: Option<String>,
}

/// The file format of an export from a setup.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SetupFormat {
    /// Binary STL.
    Stl,
    /// ASCII STL.
    Stla,
    /// 3MF.
    #[serde(rename = "3mf")]
    ThreeMf,
    /// STEP (AP214).
    Step,
}

/// Write the design prepared for a setup: the nominal bodies with that setup's intent applied on
/// the file's own copy (print bridges for an FDM setup), in any of STL, 3MF and STEP. The design
/// and the model never change. An item the kernel would not keep valid, or that would thin a
/// wall below the profile's minimum, is left out alone and reported. A lost item (its face
/// is gone) stops the export unless `export_anyway`.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct SetupExportParams {
    /// The setup, by id or name. Default: the active one.
    #[serde(default)]
    pub setup: Option<String>,
    /// The file to write.
    pub path: String,
    /// The format. Default: from the path's extension (`.stl`, `.3mf`, `.step`, `.stp`).
    #[serde(default)]
    pub format: Option<SetupFormat>,
    /// Write the file although some items are lost (they are left out and named in the reply).
    #[serde(default)]
    pub export_anyway: Option<bool>,
    /// The bodies to write (names). Default: every body the setup covers.
    #[serde(default)]
    pub bodies: Option<StringList>,
}

/// List the intent of the active setup (or the one named): everything the kinds find with the
/// user's choice for each, and the saved items whose thing is no longer found. Read-only.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct ListParams {
    /// Only this kind of item (`print_bridge`). Default: every kind.
    #[serde(default)]
    pub kind: Option<String>,
    /// Read the intent as this setup (id or name). Default: the active one.
    #[serde(default)]
    pub setup: Option<String>,
}

/// Find what the kinds' rules find now on the exact geometry, for the active setup (or the one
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
    /// Read the intent as this setup (id or name). Default: the active one.
    #[serde(default)]
    pub setup: Option<String>,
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
    /// Read the intent as this setup (id or name). Default: the active one.
    #[serde(default)]
    pub setup: Option<String>,
}

/// One setup.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SetupOut {
    /// Its id (`setup-1`).
    pub id: String,
    /// Its name.
    pub name: String,
    /// The process: none, fdm or cnc.
    pub process: String,
    /// The body it is for; absent: the whole design.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
    /// FDM: the print direction.
    pub direction: [f64; 3],
    /// FDM: the layer height in mm.
    pub layer_height: f64,
    /// FDM: the nozzle's line width in mm.
    pub line_width: f64,
    /// FDM: the thinnest wall in mm (0: not checked).
    pub min_wall: f64,
    /// It is the active setup.
    pub active: bool,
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
    /// How the item stands, computed from the final model: `ok`, `lost` (a named pick no longer
    /// resolves; re-pick to fix) or `no_longer_fits` (it applies but its result would be invalid
    /// or too thin). Separate from `state`, the user's choice.
    pub status: String,
    /// Why, for `lost` and `no_longer_fits`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// For `no_longer_fits`: the size in mm that does fit, when the kind can say (a bridge's
    /// layer room, the minimum wall's limit).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fits_mm: Option<f64>,
    /// Where it is, in mm. Absent when not detected.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<[f64; 3]>,
    /// A size, in mm (a bridge's disc or hole radius).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub radius_mm: Option<f64>,
    /// The kind's style for it, as `value.text` takes it (print bridge: `floor` or
    /// `criss_cross`, the saved choice or the default for its hole). Absent when not detected
    /// or the kind has no styles.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<String>,
}

/// What `intent.detect` and `intent.list` return.
#[derive(Debug, Serialize, JsonSchema)]
pub struct IntentResult {
    /// The setup the intent was read for (its id); absent when there is none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub setup: Option<String>,
    /// Its process (`none` when there is no setup).
    pub process: String,
    /// Every setup of the design.
    pub setups: Vec<SetupOut>,
    /// The items.
    pub items: Vec<ItemOut>,
    /// How many of them an export from the setup applies.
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

/// What the `intent.setup.*` commands that change setups return.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SetupResult {
    /// The setup that was added or changed, or removed; absent after `intent.setup.activate`
    /// with none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub setup: Option<SetupOut>,
    /// Every setup of the design now.
    pub setups: Vec<SetupOut>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// An item an export from a setup left out.
#[derive(Debug, Serialize, JsonSchema)]
pub struct LeftOut {
    /// The kind (`print_bridge`).
    pub kind: String,
    /// The body as the model shows it.
    pub body: String,
    /// The item's faces by persistent name.
    pub target: Vec<String>,
    /// Why: the body would not stay valid, a wall would be too thin, or the item no longer fits.
    pub reason: String,
}

/// What `intent.setup.export` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SetupExportResult {
    /// The file written.
    pub path: String,
    /// Its size in bytes.
    pub bytes: usize,
    /// The setup it was prepared for (its id).
    pub setup: String,
    /// The items that were applied.
    pub applied: usize,
    /// Items left out one by one (refused by the kernel's validity check or the minimum wall).
    pub skipped: Vec<LeftOut>,
    /// Lost items left out (they stop the export with an error unless `export_anyway`).
    pub lost: Vec<LeftOut>,
    /// What else the export has to say.
    pub warnings: Vec<String>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::{DetectParams, ListParams, SetParams, SetupActivateParams, SetupAddParams, SetupExportParams, SetupRemoveParams, SetupSetParams};
    use crate::schema::input_schema_for;
    use crate::schema::tests::assert_keys;

    #[test]
    fn schemas_and_the_key_check_agree() {
        assert_keys(
            input_schema_for::<SetupAddParams>(),
            &["activate", "body", "direction", "layer_height", "line_width", "min_wall", "name", "process"],
        );
        assert_keys(
            input_schema_for::<SetupSetParams>(),
            &["body", "direction", "layer_height", "line_width", "min_wall", "name", "process", "setup"],
        );
        assert_keys(input_schema_for::<super::MoveFromHoleParams>(), &["feature"]);
        assert_keys(input_schema_for::<SetupRemoveParams>(), &["setup"]);
        assert_keys(input_schema_for::<SetupActivateParams>(), &["setup"]);
        assert_keys(input_schema_for::<SetupExportParams>(), &["bodies", "export_anyway", "format", "path", "setup"]);
        assert_keys(input_schema_for::<ListParams>(), &["kind", "setup"]);
        assert_keys(input_schema_for::<DetectParams>(), &["bodies", "kind", "setup"]);
        assert_keys(input_schema_for::<SetParams>(), &["body", "face", "kind", "point", "setup", "state", "value", "visible"]);
    }
}

/// `intent.show`: show or hide the manufacturing intent in the view. A view setting the window
/// keeps: not saved with the design, not an undo step, and it never opens a dialog.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ShowParams {
    /// True shows the active setup's intent over the model, false hides it; omitted toggles it.
    #[serde(default, deserialize_with = "super::types::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "bool")]
    pub visible: Option<bool>,
}

/// What `intent.show` returns: the request echoed. The window applies it to its view and the
/// design is not changed.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ShowResult {
    /// The requested state; absent when the call asked to toggle it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub visible: Option<bool>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// `intent.setups`: the design's manufacturing setups. It takes nothing; the app's Setups button
/// opens Document Settings, Manufacturing, and a programmatic call never opens a window.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetupsParams {}
