//! Contracts and result types for the commands in `cmd/edit.rs`.

use std::borrow::Cow;

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value, json};
use solidcraft_doc::ids::ObjectId;

use super::check::{located, whole};
use super::parameters::WarnedFeature;
use super::types::{not_blank_pattern, present};
use crate::PickMode;

/// Assistant visibility is UI-owned and takes no parameters.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct AssistantParams {}

/// Headless sessions refuse Assistant display requests and produce no result.
#[derive(Debug, Serialize, JsonSchema)]
pub struct AssistantResult {}

/// Reset the connected app's saved application bar. No design or parameters are needed.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct AppBarResetParams {}

/// Validate access to the app-owned editor. Only an interactive start toggles its tray.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct AppBarCustomizeParams {}

#[derive(Debug, Serialize, JsonSchema)]
pub struct AppBarCustomizeResult {
    pub available: bool,
}

/// Validated reset request; the connected app applies it to its toolbar preferences.
#[derive(Debug, Serialize, JsonSchema)]
pub struct AppBarResetResult {
    pub reset: bool,
}

/// Command search is UI-owned and takes no parameters.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct PaletteParams {}

/// Headless sessions refuse to open command search and produce no result.
#[derive(Debug, Serialize, JsonSchema)]
pub struct PaletteResult {}

/// `ui.toggle_visibility` takes nothing: it acts on the app's selection.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct ToggleVisibilityParams {}

/// Never produced: headless calls are refused, and the app acts on its own selection.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ToggleVisibilityResult {}

/// `ui.dialog_ok` takes nothing: it runs OK in the app's open dialog.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct DialogOkParams {}

/// Never produced: headless calls are refused, and the app runs OK in its own dialog.
#[derive(Debug, Serialize, JsonSchema)]
pub struct DialogOkResult {}

/// `ui.dialog_pop_out` takes nothing: it moves the app's open dialog into its own window, or back.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct DialogPopOutParams {}

/// Never produced: headless calls are refused, and the app moves its own dialog.
#[derive(Debug, Serialize, JsonSchema)]
pub struct DialogPopOutResult {}

/// `ui.dialog_apply` takes nothing: it runs Apply in the app's open dialog.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct DialogApplyParams {}

/// Never produced: headless calls are refused, and the app runs Apply in its own dialog.
#[derive(Debug, Serialize, JsonSchema)]
pub struct DialogApplyResult {}

/// `edit.repeat` takes no parameters: it starts the last tool with its defaults.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct RepeatParams {}

/// What `edit.repeat` returns: nothing. Called through the engine it is always refused, since
/// only the app has a tool to start.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RepeatResult {}

/// Display-only timeline playback requests. The connected UI owns the animation clock.
#[derive(Debug, Default, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PlaybackAction {
    #[default]
    Toggle,
    Play,
    Stop,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct TimelinePlayParams {
    /// Omit to toggle; explicit play/stop requests are idempotent.
    #[serde(default)]
    pub action: PlaybackAction,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct TimelinePlayResult {
    /// Validated display request. A connected UI applies it; a headless engine has no clock.
    pub action: PlaybackAction,
}

/// `edit.undo` takes no parameters: it takes back the last step of the undo history.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct UndoParams {}

/// What `edit.undo` returns. With nothing to undo it is refused.
#[derive(Debug, Serialize, JsonSchema)]
pub struct UndoResult {
    /// The name of the step taken back, as the undo history labels it.
    pub undone: String,
    /// How many commands this one step took back, when it grouped more than one (an agent chat
    /// message's changes, grouped when the message ended or the tab changed; Move/Copy).
    /// `edit.redo` puts them all back.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub undone_steps: Option<usize>,
    /// The features that fail now and did not fail before this step.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub failing: Vec<FailingFeature>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// `edit.redo` takes no parameters: it does again the last step undone.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct RedoParams {}

/// What `edit.redo` returns. With nothing to redo it is refused.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RedoResult {
    /// The name of the step done again, as the undo history labels it.
    pub redone: String,
    /// How many commands this one step did again, when it grouped more than one (an agent chat
    /// message's changes, grouped when the message ended or the tab changed; Move/Copy).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub redone_steps: Option<usize>,
    /// The features that fail now and did not fail before this step.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub failing: Vec<FailingFeature>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// `edit.checkpoint`: remembers the design, the active sketch and the undo history, to go back
/// to with `edit.restore_checkpoint`. Ordinary user checkpoints keep the last 16 (oldest dropped
/// first); `internal: true` takes a temporary internal checkpoint that does not count toward or
/// evict the 16 user slots. `held: true` is for a tool that goes back to it itself: no other
/// checkpoint pushes it out, and it pushes out none.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct CheckpointParams {
    /// True to take an internal temporary checkpoint that does not count toward or evict the
    /// user's 16 milestone slots. Default: false.
    #[serde(default)]
    pub internal: Option<bool>,
    /// True to take the checkpoint a tool itself goes back to while it runs: an internal one that
    /// takes no place of the others, ordinary or internal, and that none of them pushes out. Drop
    /// it at the end (`edit.restore_checkpoint` with `forget`): the last 16 held are kept. Default:
    /// false.
    #[serde(default)]
    pub held: Option<bool>,
}

/// What `edit.checkpoint` and `edit.restore_checkpoint` return.
#[derive(Debug, Serialize, JsonSchema)]
pub struct CheckpointResult {
    /// The checkpoint's id.
    pub checkpoint: u64,
    /// `edit.checkpoint` with `held` only: true, as the checkpoint is held.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub held: Option<bool>,
    /// `edit.restore_checkpoint` only: true when the design went back to it, false when it was
    /// dropped (`forget`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub restored: Option<bool>,
    /// True when restoring reattaches or removes a transient Form editor.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub form_restored: Option<bool>,
    /// The id of the design gone back to, when another one had taken its place since the checkpoint
    /// (a new design, a revert).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub document_id: Option<String>,
    /// With `forget`: the recovery copies the steps since discarded that are still there, each with why.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub recovery_kept: Vec<String>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// A checkpoint's id, as `edit.checkpoint` returns it: a whole number of at least 0.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CheckpointId(pub u64);

impl<'de> Deserialize<'de> for CheckpointId {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Value::deserialize(d)?.as_u64().map(CheckpointId).ok_or_else(|| D::Error::custom("must be an id from edit.checkpoint"))
    }
}

impl JsonSchema for CheckpointId {
    fn schema_name() -> Cow<'static, str> {
        "CheckpointId".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({"description": "A checkpoint's id, from edit.checkpoint.", "type": "integer", "minimum": 0})
    }
}

/// Go back to a checkpoint, undo history included; or, with `forget`, drop it without going
/// back. Going back uses it up and every later checkpoint with it: take a new one to go back
/// again, or give `keep`. Forgetting drops only this one.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct RestoreCheckpointParams {
    /// The checkpoint, by the id `edit.checkpoint` returned.
    pub checkpoint: CheckpointId,
    /// True to drop the checkpoint without going back; later checkpoints stay. Default: false.
    #[serde(default)]
    pub forget: Option<bool>,
    /// True to keep the checkpoint and the later ones when going back, so each can be restored
    /// again (build one alternative, go back, build another, restore the better one). Not with
    /// `forget`. Default: false.
    #[serde(default)]
    pub keep: Option<bool>,
    /// If given, refuse the restore (without modifying the design) unless the active design's
    /// current `document.revision` equals this value. Not with `forget`.
    #[serde(default)]
    pub expected_revision: Option<u64>,
}

// The timeline editing commands (#12547): `timeline.compute_all`, `delete`, `rename`,
// `rollback`, `roll_to`, `dependents`, `suppress`, `edit` and `inspect`.
//
// The handlers read their parameters from the raw JSON, so each key here reads as its handler
// reads it and fails with the handler's message. Whether a feature, a folder or a name exists
// stays the handler's to check. A key the handler refuses when it is left out is optional in the
// type and required in the schema, so that the handler's message, not the check's "is
// required", is what a caller sees.

/// Adds `key` to the schema's `required` list: for a key the type has optional so that the
/// handler, not the check, refuses it when it's left out.
fn require(schema: &mut Schema, key: &str) {
    super::motion::require(schema, key);
}

/// Several keys of which the handler needs at least one: the schema lists each alone as enough.
fn require_any(schema: &mut Schema, keys: &[&str]) {
    let branches: Vec<Value> = keys.iter().map(|k| json!({"required": [k]})).collect();
    schema.insert("anyOf".into(), Value::Array(branches));
}

fn feature_and_name_required(schema: &mut Schema) {
    require(schema, "feature");
    require(schema, "name");
}

fn feature_and_set_required(schema: &mut Schema) {
    require(schema, "feature");
    require(schema, "set");
}

fn delete_needs_a_target(schema: &mut Schema) {
    require_any(schema, &["feature", "features", "groups"]);
}

fn dependents_needs_a_target(schema: &mut Schema) {
    require_any(schema, &["feature", "features"]);
}

fn suppress_needs_a_target(schema: &mut Schema) {
    require_any(schema, &["feature", "features", "groups"]);
}

/// `group`, `feature` or `features`; `features` only alone.
fn inspect_needs_a_target(schema: &mut Schema) {
    require_any(schema, &["group", "feature", "features"]);
    schema.insert("not".into(), json!({"anyOf": [{"required": ["features", "feature"]}, {"required": ["features", "group"]}]}));
}

/// The most features, or folders, a list may hold, as the handlers read it.
const MAX_LIST: usize = 10_000;

const FEATURE_MESSAGE: &str = "`feature` must be an id or name";

/// A feature by its id (a whole number) or its name, as `feature_id` reads it. A number that is
/// no id is the handler's to refuse ("no feature `1.5`").
#[derive(Clone, Debug, PartialEq)]
pub struct FeatureRef(pub Value);

impl<'de> Deserialize<'de> for FeatureRef {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match Value::deserialize(d)? {
            v @ (Value::Number(_) | Value::String(_)) => Ok(FeatureRef(v)),
            _ => Err(D::Error::custom(whole(FEATURE_MESSAGE))),
        }
    }
}

impl JsonSchema for FeatureRef {
    fn schema_name() -> Cow<'static, str> {
        "FeatureRef".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({"description": "A feature by id (a whole number) or by name.", "type": ["integer", "string"], "minimum": 0})
    }
}

/// `timeline.delete`'s `features`, as `params::name_or_id_values` reads it: one name, or a list of
/// names and ids. `null` is read as absent.
#[derive(Clone, Debug, PartialEq)]
pub struct FeatureKeys(pub Vec<Value>);

impl<'de> Deserialize<'de> for FeatureKeys {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let given = json!({ "features": Value::deserialize(d)? });
        match crate::params::name_or_id_values("", &given, "features") {
            Ok(keys) => Ok(FeatureKeys(keys.to_vec())),
            Err(crate::EngineError::BadParams { msg, .. }) => Err(D::Error::custom(whole(msg))),
            Err(e) => Err(D::Error::custom(whole(e))),
        }
    }
}

impl JsonSchema for FeatureKeys {
    fn schema_name() -> Cow<'static, str> {
        "FeatureKeys".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "One feature name, or a list of feature names and ids.",
            "anyOf": [
                {"type": "string"},
                {"type": "array", "items": {"type": ["integer", "string"], "minimum": 0}, "maxItems": MAX_LIST}
            ]
        })
    }
}

/// `timeline.suppress`'s `features`, as `feature_ids` reads it: a list of up to 10000 ids and
/// names, or one id or name.
#[derive(Clone, Debug, PartialEq)]
pub struct FeatureSelection(pub Vec<FeatureRef>);

impl<'de> Deserialize<'de> for FeatureSelection {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let one = |v: Value| match v {
            Value::Number(_) | Value::String(_) => Ok(FeatureRef(v)),
            _ => Err(D::Error::custom(whole(FEATURE_MESSAGE))),
        };
        match Value::deserialize(d)? {
            Value::Array(a) if a.len() <= MAX_LIST => a.into_iter().map(one).collect::<Result<_, _>>().map(FeatureSelection),
            Value::Array(_) => Err(D::Error::custom(whole("too many features"))),
            v @ (Value::Number(_) | Value::String(_)) => one(v).map(|f| FeatureSelection(vec![f])),
            _ => Err(D::Error::custom(whole("`features` must be a list of feature ids or names"))),
        }
    }
}

impl JsonSchema for FeatureSelection {
    fn schema_name() -> Cow<'static, str> {
        "FeatureSelection".into()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let one = generator.subschema_for::<FeatureRef>();
        json_schema!({
            "description": "One feature, or a list of features, by id or name.",
            "anyOf": [one, {"type": "array", "items": one, "maxItems": MAX_LIST}]
        })
    }
}

/// `groups`, as `group_ids` reads it: a list of up to 10000 timeline folder ids. `null` is
/// refused.
#[derive(Clone, Debug, PartialEq)]
pub struct FolderIds(pub Vec<u64>);

impl<'de> Deserialize<'de> for FolderIds {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match Value::deserialize(d)? {
            Value::Array(a) if a.len() > MAX_LIST => Err(D::Error::custom(whole("too many folders"))),
            Value::Array(a) => a
                .iter()
                .map(|v| v.as_u64().ok_or_else(|| D::Error::custom(whole("`groups` must contain folder ids"))))
                .collect::<Result<_, _>>()
                .map(FolderIds),
            _ => Err(D::Error::custom(whole("`groups` must be a list of timeline folder ids"))),
        }
    }
}

impl JsonSchema for FolderIds {
    fn schema_name() -> Cow<'static, str> {
        "FolderIds".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "Timeline folder ids.",
            "type": "array",
            "items": {"type": "integer", "minimum": 0},
            "maxItems": MAX_LIST
        })
    }
}

/// `timeline.inspect`'s `group`: one timeline folder id.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FolderId(pub u64);

impl<'de> Deserialize<'de> for FolderId {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Value::deserialize(d)?.as_u64().map(FolderId).ok_or_else(|| D::Error::custom(whole("`group` must be a timeline folder id")))
    }
}

impl JsonSchema for FolderId {
    fn schema_name() -> Cow<'static, str> {
        "FolderId".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({"description": "A timeline folder, by id.", "type": "integer", "minimum": 0})
    }
}

/// `timeline.inspect`'s `features` given with `feature` or `group`, refused.
pub const INSPECT_FEATURES_ALONE: &str = "give `features` alone, without `feature` or `group`";

/// `timeline.inspect`'s `features`: every feature, in timeline order, or a list of feature ids.
/// Ids only: `feature` looks a name up in the active component, so a name in a list read at one
/// state of the design could mean another feature in another component.
#[derive(Clone, Debug, PartialEq)]
pub enum InspectFeatures {
    /// `"all"`: every feature, in timeline order.
    All,
    /// The features with these ids, in the order given.
    Ids(Vec<u64>),
}

impl InspectFeatures {
    /// Reads `features` as the handler does, with the handler's message when it refuses it.
    pub fn read(v: &Value) -> Result<Self, &'static str> {
        match v {
            Value::String(all) if all == "all" => Ok(InspectFeatures::All),
            Value::Array(a) if a.len() > MAX_LIST => Err("too many features"),
            Value::Array(a) => a
                .iter()
                .map(|id| match id {
                    Value::String(_) => {
                        Err("`features` takes feature ids, not names: a name is looked up in the active component, so give the feature's id")
                    }
                    _ => id.as_u64().ok_or("`features` must list feature ids, which are whole numbers"),
                })
                .collect::<Result<_, _>>()
                .map(InspectFeatures::Ids),
            _ => Err("`features` must be a list of feature ids, or \"all\""),
        }
    }
}

impl<'de> Deserialize<'de> for InspectFeatures {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        InspectFeatures::read(&Value::deserialize(d)?).map_err(|e| D::Error::custom(whole(e)))
    }
}

impl JsonSchema for InspectFeatures {
    fn schema_name() -> Cow<'static, str> {
        "InspectFeatures".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "\"all\" for every feature in timeline order, or a list of feature ids (whole numbers, not names: a name is looked up in the active component).",
            "anyOf": [
                {"type": "string", "enum": ["all"]},
                {"type": "array", "items": {"type": "integer", "minimum": 0}, "maxItems": MAX_LIST}
            ]
        })
    }
}

/// A feature's new name, as `timeline.rename` reads `name`: text that is 1 to 128 characters long
/// once the whitespace around it is trimmed.
#[derive(Clone, Debug, PartialEq)]
pub struct NewName(pub String);

impl<'de> Deserialize<'de> for NewName {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match Value::deserialize(d)? {
            Value::String(s) if !s.trim().is_empty() && s.trim().chars().count() <= 128 => Ok(NewName(s)),
            _ => Err(D::Error::custom(whole("`name` must be 1…128 characters"))),
        }
    }
}

impl JsonSchema for NewName {
    fn schema_name() -> Cow<'static, str> {
        "NewName".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "Text with something in it besides whitespace, at most 128 characters long once the whitespace around it is trimmed.",
            "type": "string",
            "pattern": not_blank_pattern()
        })
    }
}

/// Where `timeline.rollback` and `timeline.roll_to` put the marker: after this many features, or
/// at the end.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MarkerPosition {
    /// After the last feature: nothing is rolled back.
    End,
    /// After this many features. A number below 0 is the handler's to refuse, which names how
    /// many features there are.
    Count(f64),
}

impl<'de> Deserialize<'de> for MarkerPosition {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = Value::deserialize(d)?;
        if v.as_str().is_some_and(|t| t.trim().eq_ignore_ascii_case("end")) {
            return Ok(MarkerPosition::End);
        }
        v.as_f64()
            .or_else(|| v.as_str().and_then(|t| t.trim().parse::<f64>().ok()))
            .and_then(crate::params::finite)
            .map(MarkerPosition::Count)
            .ok_or_else(|| D::Error::custom(whole("`position` must be a number of features to keep active, or \"end\"")))
    }
}

impl JsonSchema for MarkerPosition {
    fn schema_name() -> Cow<'static, str> {
        "MarkerPosition".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "The number of features to keep active (0 or more), as a number or as text holding one, or \"end\" (any case) for all of them. A number below 0 is refused. A fraction is cut to a whole number, and a number of features or more is the end.",
            "anyOf": [
                {"type": "number", "minimum": 0, "exclusiveMaximum": 1e9},
                {"type": "string"}
            ]
        })
    }
}

/// A key that must be given as itself when present: `null` is refused with the handler's
/// message, which the value's own `Deserialize` gives.
fn marker_position<'de, D: Deserializer<'de>>(d: D) -> Result<Option<MarkerPosition>, D::Error> {
    match Value::deserialize(d)? {
        // The handler reads `null` as "end", as if `position` were left out.
        Value::Null => Ok(None),
        v => MarkerPosition::deserialize(v).map(Some).map_err(|e: serde_json::Error| D::Error::custom(e.to_string())),
    }
}

/// `timeline.edit`'s `set`: an object of the fields to change.
#[derive(Clone, Debug, PartialEq)]
pub struct SetFields(pub Map<String, Value>);

impl<'de> Deserialize<'de> for SetFields {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match Value::deserialize(d)? {
            Value::Object(o) => Ok(SetFields(o)),
            _ => Err(D::Error::custom(whole("`set` must be an object of fields"))),
        }
    }
}

impl JsonSchema for SetFields {
    fn schema_name() -> Cow<'static, str> {
        "SetFields".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "The fields to change, merged into the feature's definition as `timeline.inspect` returns it, e.g. {\"extent\": {\"distance\": \"30\"}} for an extrude or {\"angle\": \"90 deg\"} for a revolve. A dotted key names a nested field ({\"plane.distance\": \"8 mm\"} is {\"plane\": {\"distance\": \"8 mm\"}}). Expressions are text, or a number in mm or degrees. A hole's `direction` may be `null`: it clears the direction, and the hole drills along the normal of the face its position lies on again. A field the definition doesn't have is refused.",
            "type": "object"
        })
    }
}

/// `timeline.compute_all` takes no parameters: it throws away every cached result and computes
/// the whole timeline again.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct TimelineComputeAllParams {}

/// What `timeline.compute_all` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct TimelineComputeAllResult {
    /// How many features the timeline holds.
    pub features: usize,
    /// How many of them failed to compute.
    pub errors: usize,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// Delete features, and the timeline folders given with their features, joints and nested
/// folders, as one undo step. A sketch takes the features built on
/// it with it. An inserted file's Import, or a linked design's, that is still in the component
/// it made takes that component with it: its features, placements and joints. Moved into another
/// component, it goes alone. Later
/// features that fail without a deleted one stay and are named in `failing`. Give at least one of
/// `feature`, `features` and `groups`.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = delete_needs_a_target)]
pub struct TimelineDeleteParams {
    /// One feature, by id or name. `null` is refused.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "FeatureRef")]
    pub feature: Option<FeatureRef>,
    /// Features, by name or id: one name, or a list. `null` is read as absent.
    #[serde(default)]
    pub features: Option<FeatureKeys>,
    /// Timeline folders, by id. Each goes with all its features, joints and nested folders.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "FolderIds")]
    pub groups: Option<FolderIds>,
    /// With the history rolled back, check only the features before the marker: the ones after it
    /// are not built, and `unchecked` names them. Default: false, the whole history is checked.
    #[serde(default)]
    pub to_marker: Option<bool>,
}

/// What `timeline.delete` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct TimelineDeleteResult {
    /// The features deleted, by id: those asked for, those that went with them and the features
    /// of the folders.
    pub deleted: Vec<u64>,
    /// The joints deleted with the folders, by id. Absent when there are none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub joints: Option<Vec<u64>>,
    /// The folders deleted, by id, nested ones included. Absent when there are none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<Vec<u64>>")]
    pub groups: Option<Vec<ObjectId>>,
    /// Later features that worked before and fail now. Absent when there are none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failing: Option<Vec<FailingFeature>>,
    /// The features whose warning the delete gave, changed or ended, such as a joined wall left
    /// floating. The entries that are a text are about the design: a body kept as it was saved, or the
    /// pieces of a body to check. Absent when there is nothing to say.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<ReplyWarning>,
    /// Joints and mates that solved before and cannot now (the face, edge or origin they hold went),
    /// with why, as `joint.solve` lists them in `errors`. They stay in the design. Absent when there
    /// are none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failing_joints: Option<Vec<super::joints::JointProblem>>,
    /// The features after the marker that `to_marker` left unchecked. Left out when none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unchecked: Vec<String>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// Show bodies kept as they were saved as this version of SolidCraft rebuilds them. When a design
/// opens and a body comes out differently from the saved one, the saved one is kept by two features
/// (`Remove <body>` and `<body> Saved Model`), and edits of earlier features do not show in it. This
/// deletes the two, as one undo step. A body a join keeps as one because it was saved so becomes
/// the separate bodies its pieces are.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct TimelineUseRebuiltParams {
    /// The bodies, by name. Every body kept as it was saved when absent.
    #[serde(default)]
    #[schemars(length(min = 1))]
    pub bodies: Option<Vec<String>>,
}

/// What `timeline.use_rebuilt` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct TimelineUseRebuiltResult {
    /// The bodies shown as rebuilt now.
    pub bodies: Vec<String>,
    /// Saved bodies taken away with them, since the design no longer builds these.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub no_longer_built: Vec<String>,
    /// Bodies that are still kept as they were saved.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub still_saved: Vec<String>,
    /// The features that kept them as they were saved, deleted, by id.
    pub deleted: Vec<u64>,
    /// Later features that worked before and fail now. Absent when there are none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failing: Option<Vec<FailingFeature>>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// A feature that worked before a change and now fails to build.
#[derive(Debug, Serialize, JsonSchema)]
pub struct FailingFeature {
    /// The feature's name.
    pub feature: String,
    /// Why it fails.
    pub error: String,
}

/// Rename a feature; references to it (a sketch used by an extrude, a body name in a later
/// feature) follow. A construction plane's name may not be an origin plane's.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = feature_and_name_required)]
pub struct TimelineRenameParams {
    // Optional in the type and required in the schema (`feature_and_name_required`).
    /// The feature, by id or name.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "FeatureRef")]
    pub feature: Option<FeatureRef>,
    /// The new name. Another feature may not have it.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "NewName")]
    pub name: Option<NewName>,
}

/// What `timeline.rename` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct TimelineRenameResult {
    /// The feature, by id.
    pub feature: u64,
    /// Its name now, without the whitespace around it.
    pub name: String,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// The keys `timeline.rollback` and `timeline.roll_to` share, for one handler reads both. A call
/// gives one of them, not both; a `null` `position` is not given, as the handler reads it.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct MarkerKeys {
    /// Put the marker right after this feature, by id or name. Not with `position`; `null` is
    /// refused.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "FeatureRef")]
    pub feature: Option<FeatureRef>,
    /// How many features stay active, or "end". Default: end, also when `null`. A `position`
    /// that is not `null` is refused with `feature`.
    #[serde(default, deserialize_with = "marker_position", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<MarkerPosition>")]
    pub position: Option<MarkerPosition>,
}

/// The marker commands' parameters: [`MarkerKeys`], with `feature` and a `position` that is not
/// `null` together refused first, as the handler does (#33913).
macro_rules! marker_params {
    ($(#[$doc:meta])* $name:ident, $summary:literal) => {
        $(#[$doc])*
        #[derive(Debug)]
        pub struct $name(pub MarkerKeys);

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
                let value = Value::deserialize(d)?;
                let given = |key: &str| value.get(key).is_some_and(|v| !v.is_null());
                if given("feature") && given("position") {
                    return Err(D::Error::custom(whole("give `feature` or `position`, not both")));
                }
                super::path_de::deserialize_value(&value).map($name).map_err(|e| D::Error::custom(located(&e)))
            }
        }

        impl JsonSchema for $name {
            fn schema_name() -> Cow<'static, str> {
                stringify!($name).into()
            }
            fn json_schema(generator: &mut SchemaGenerator) -> Schema {
                let mut schema = MarkerKeys::json_schema(generator);
                schema.insert("description".into(), $summary.into());
                schema.insert("not".into(), json!({"required": ["feature", "position"], "properties": {"position": {"not": {"type": "null"}}}}));
                schema
            }
        }
    };
}

marker_params!(
    /// `timeline.rollback`'s parameters: [`MarkerKeys`].
    TimelineRollbackParams,
    "Move the history marker: the features after it are not built, as if rolled back, and the selection is cleared. Give `position`, the number of features to keep active (or \"end\"), or `feature` to put the marker right after one. `timeline.roll_to` does the same."
);
marker_params!(
    /// `timeline.roll_to`'s parameters: [`MarkerKeys`].
    TimelineRollToParams,
    "Move the history marker right after a feature, or to a number of features from the start, or to the end: the features after it are not built, and the selection is cleared. `timeline.rollback` does the same."
);

/// `timeline.step_back` and `timeline.step_forward` take no parameters: the marker steps one
/// feature from where it is now.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct TimelineStepParams {}

/// What `timeline.rollback` and `timeline.roll_to` return.
#[derive(Debug, Serialize, JsonSchema)]
pub struct TimelineMarkerResult {
    /// How many features are active now (before the marker); all of them at the end.
    pub marker: usize,
    /// How many features the timeline holds.
    pub features: usize,
    /// The features that fail now and did not fail before: one that was after the marker, and so not
    /// built, counts as one that did not. Never set when the marker moves back.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub failing: Vec<FailingFeature>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// What would go with a feature, or with several deleted together, and which later features would
/// fail without them. Nothing is changed. Give `feature`, `features` or both.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = dependents_needs_a_target)]
pub struct TimelineDependentsParams {
    /// The feature, by id or name.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "FeatureRef")]
    pub feature: Option<FeatureRef>,
    /// Features checked as one delete, by name or id: one name, or a list. `null` is read as
    /// absent.
    #[serde(default)]
    pub features: Option<FeatureKeys>,
    /// With the history rolled back, check only the features before the marker: the ones after it
    /// are not built, and `unchecked` names them. Default: false, the whole history is checked.
    #[serde(default)]
    pub to_marker: Option<bool>,
}

/// What `timeline.dependents` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct TimelineDependentsResult {
    /// The names of the other features that deleting it, or them, would delete too.
    pub deleted_with_it: Vec<String>,
    /// The names of the features that work now and would fail without it, or them.
    pub would_fail: Vec<String>,
    /// The features after the marker that `to_marker` left unchecked. Left out when none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unchecked: Vec<String>,
    /// The names of the canvases that take their size and place from a sketch that would go. They
    /// stay in the design, at the size and place set by hand. Left out when none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lost_canvases: Vec<String>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// Suppress features (and the joints of the folders given), or bring them back, as one undo
/// step. A suppressed feature is skipped when the design is built. Give at least one of
/// `feature`, `features` and `groups`.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = suppress_needs_a_target)]
pub struct TimelineSuppressParams {
    /// One feature, by id or name. `null` is read as absent.
    #[serde(default)]
    pub feature: Option<FeatureRef>,
    /// Features, by id or name: one, or a list. `null` is read as absent.
    #[serde(default)]
    pub features: Option<FeatureSelection>,
    /// Timeline folders, by id: every feature and joint in them and in their nested folders. With
    /// no `feature` or `features`, only those. `null` is refused.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "FolderIds")]
    pub groups: Option<FolderIds>,
    /// True to suppress, false to bring back. Default: toggle: all of them are suppressed unless
    /// all already are, then all are brought back. `null` is read as absent.
    #[serde(default, deserialize_with = "suppressed_flag", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<bool>")]
    pub suppressed: Option<bool>,
}

fn suppressed_flag<'de, D: Deserializer<'de>>(d: D) -> Result<Option<bool>, D::Error> {
    match Value::deserialize(d)? {
        Value::Null => Ok(None),
        Value::Bool(b) => Ok(Some(b)),
        _ => Err(D::Error::custom(whole("`suppressed` must be true or false"))),
    }
}

/// What `timeline.suppress` returns: one feature given alone is named by `feature`; folders add
/// `joints` and `groups`.
#[derive(Debug, Serialize, JsonSchema)]
pub struct TimelineSuppressResult {
    #[serde(flatten)]
    pub changed: SuppressChanged,
    /// Features that worked before the change and now fail. Absent when there are none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub failing: Vec<FailingFeature>,
    /// The features whose warning the change gave, changed or ended, such as a joined wall left
    /// floating. The entries that are a text are about the design: a body kept as it was saved, or the
    /// pieces of a body to check. Absent when there is nothing to say.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<ReplyWarning>,
    /// Joints and mates that solved before and cannot now (the face, edge or origin they hold went),
    /// with why, as `joint.solve` lists them in `errors`. They stay in the design. Absent when there
    /// are none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub failing_joints: Vec<super::joints::JointProblem>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// An entry of a reply's `warnings`.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum ReplyWarning {
    /// A feature whose warning is another one now, or ended. One that is not built now
    /// (suppressed, or after the history marker) is not listed.
    Feature(WarnedFeature),
    /// A text about the design.
    Text(String),
}

/// What a suppress changed.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum SuppressChanged {
    /// One feature, given as `feature`.
    One {
        /// The feature, by id.
        feature: u64,
        /// Whether it is suppressed now.
        suppressed: bool,
    },
    /// Features: `features` was given (not `null`), or more than one feature came out of the
    /// call, and no folders were given.
    Features {
        /// The features changed, by id.
        features: Vec<u64>,
        /// Whether they are suppressed now.
        suppressed: bool,
    },
    /// Timeline folders were given.
    Folders {
        /// The features changed, by id: those given and those of the folders.
        features: Vec<u64>,
        /// The joints changed, by id.
        joints: Vec<u64>,
        /// The folders given, by id.
        #[schemars(with = "Vec<u64>")]
        groups: Vec<ObjectId>,
        /// Whether they are suppressed now.
        suppressed: bool,
    },
}

/// Change a feature's fields: `set` is merged into the feature's definition as
/// `timeline.inspect` returns it, and the design is rebuilt. The feature's type can't change. When the edited feature fails to build, the call returns
/// that build error.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = feature_and_set_required)]
pub struct TimelineEditParams {
    // Optional in the type and required in the schema (`feature_and_set_required`).
    /// The feature, by id or name.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "FeatureRef")]
    pub feature: Option<FeatureRef>,
    /// The fields to change.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "SetFields")]
    pub set: Option<SetFields>,
}

/// What `timeline.edit` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct TimelineEditResult {
    /// The feature, by id.
    pub feature: u64,
    /// How many features were rebuilt.
    pub recomputed: usize,
    /// How many features took an earlier result for the same inputs instead of being rebuilt.
    pub restored: usize,
    /// Features that worked before the edit and now fail. Absent when there are none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub failing: Vec<FailingFeature>,
    /// The features whose warning the edit gave, changed or ended. Absent when there are none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<WarnedFeature>,
    /// That a loft saved leaning off its guide rails follows them after this edit, or that a
    /// reduced fillet, kept at the radius an older version saved it with, gets the size this
    /// version builds. Also each cut that the edit makes split a body, or split it into more
    /// pieces, with the pieces' names and volumes, and what went from the configuration table with
    /// an input the edit took away, with the cells that still read one. Absent otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// Joints and mates that solved before and cannot now (the face, edge or origin they hold went),
    /// with why, as `joint.solve` lists them in `errors`. They stay in the design. Absent when there
    /// are none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub failing_joints: Vec<super::joints::JointProblem>,
    /// That a join kept pieces that only touch as separate bodies, with the edit that makes them
    /// one body, as the reply of a new feature says it. Absent when it kept none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notice: Option<super::features::FeatureNotice>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// Target blend type for `solid.convert_blend`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum BlendTarget {
    Fillet,
    Chamfer,
}

/// Convert a Fillet feature to a Chamfer, or a Chamfer feature to a Fillet, in place on the
/// timeline (#31985). Keeps the feature's position, id, name, edges, body, `tangent_chain`, and
/// size expression(s). Features that do not map one-to-one are refused with the reason.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct ConvertBlendParams {
    /// The Fillet or Chamfer feature, by id or name.
    pub feature: FeatureRef,
    /// Target blend type (`fillet` or `chamfer`). When omitted, converts to the opposite type.
    #[serde(default)]
    pub target: Option<BlendTarget>,
}

/// What `solid.convert_blend` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ConvertBlendResult {
    /// The converted feature, by id.
    pub feature: u64,
    /// The feature's name (unchanged).
    pub name: String,
    /// The blend type before conversion.
    pub from: BlendTarget,
    /// The blend type after conversion.
    pub to: BlendTarget,
    /// How many features were rebuilt.
    pub recomputed: usize,
    /// How many features took an earlier result for the same inputs instead of being rebuilt.
    pub restored: usize,
    /// Features that worked before the conversion and now fail. Absent when there are none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub failing: Vec<FailingFeature>,
    /// Non-fatal conversion notices (for example, fillet-only settings dropped on conversion to chamfer).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    /// Joints and mates that solved before and cannot now (the face, edge or origin they hold went),
    /// with why, as `joint.solve` lists them in `errors`. They stay in the design. Absent when there
    /// are none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub failing_joints: Vec<super::joints::JointProblem>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct InspectPickParams {
    pub feature: FeatureRef,
    /// Zero-based position in the saved edges or faces.
    pub index: usize,
    pub checkpoint: CheckpointId,
    /// Occurrence ids from the root. Required for a repeated component.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Vec<u64>")]
    pub path: Option<Vec<u64>>,
    /// Also return display lines for the two input bodies.
    #[serde(default)]
    pub outline: bool,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct PickLine {
    pub picked: bool,
    pub points: Vec<[f64; 3]>,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct PickEvidence {
    pub checkpoint: u64,
    pub feature: u64,
    pub input: String,
    pub index: usize,
    pub name: String,
    pub component: u64,
    pub path: Vec<u64>,
    pub body: String,
    pub source_feature: u64,
    /// Index on the checkpoint input only, never on today's solid.
    pub topology_index: usize,
    pub point_mm: [f64; 3],
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub before: Vec<PickLine>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub now: Vec<PickLine>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// Describe a timeline folder (`group`), a feature (`feature`), or several features at one state
/// of the design (`features`): a feature's definition, the fields `timeline.edit` changes with
/// their values, and its named inputs. Nothing is changed.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = inspect_needs_a_target)]
pub struct InspectKeys {
    /// A timeline folder, by id. When the key is given (`null` too, which is refused),
    /// `feature` is ignored.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "FolderId")]
    pub group: Option<FolderId>,
    /// A feature, by id or name. Without `group` or `features`, needed; `null` is refused.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "FeatureRef")]
    pub feature: Option<FeatureRef>,
    /// Several features, read at one state of the design: `"all"`, or a list of up to 10000
    /// feature ids. Only without `feature` and `group`; `null` is refused. The reply then gives
    /// the design's `document_id` and `revision` (as `document.revision`), each feature with its
    /// `component`, and the ids that name no feature in `missing`.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "InspectFeatures")]
    pub features: Option<InspectFeatures>,
}

/// `timeline.inspect`'s parameters: [`InspectKeys`], with `features` refused beside `feature`
/// or `group`, and `feature` not read when `group` is given, as the handler does.
#[derive(Debug)]
pub struct TimelineInspectParams(pub InspectKeys);

impl<'de> Deserialize<'de> for TimelineInspectParams {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let mut value = Value::deserialize(d)?;
        if let Value::Object(o) = &mut value {
            if o.contains_key("features") && (o.contains_key("feature") || o.contains_key("group")) {
                return Err(D::Error::custom(whole(INSPECT_FEATURES_ALONE)));
            }
            if o.contains_key("group") {
                o.remove("feature");
            }
        }
        super::path_de::deserialize_value(&value).map(TimelineInspectParams).map_err(|e| D::Error::custom(located(&e)))
    }
}

impl JsonSchema for TimelineInspectParams {
    fn schema_name() -> Cow<'static, str> {
        "TimelineInspectParams".into()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        InspectKeys::json_schema(generator)
    }
}

/// What `timeline.inspect` returns: a folder, a feature, or several features.
#[derive(Debug, Serialize, JsonSchema)]
pub struct TimelineInspectResult {
    #[serde(flatten)]
    pub inspected: Inspected,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// What was inspected.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum Inspected {
    /// A timeline folder, for `group`.
    Group {
        /// The folder, by id.
        #[schemars(with = "u64")]
        group: ObjectId,
        /// Its name.
        name: String,
        /// The folder that holds it; null at the timeline root.
        #[schemars(with = "Option<u64>")]
        parent: Option<ObjectId>,
        /// Its features, by id.
        features: Vec<u64>,
        /// Its joints, by id.
        joints: Vec<u64>,
    },
    /// A feature, for `feature`.
    Feature(Box<FeatureInfo>),
    /// Several features, for `features`, all read at one state of the design.
    Features {
        /// The open design's identity, as `document.revision` gives it.
        document_id: String,
        /// The state of the design the features were read at, as `document.revision` gives it.
        revision: u64,
        /// The features, in the order asked for (timeline order for `"all"`), without repeats.
        features: Vec<ListedFeature>,
        /// The ids asked for that name no feature, in the order given, without repeats.
        missing: Vec<u64>,
    },
}

/// A feature in `timeline.inspect`'s reply for `features`: what it gives for that one feature,
/// and the feature's component.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ListedFeature {
    #[serde(flatten)]
    pub info: FeatureInfo,
    /// The component the feature belongs to, by id; 0 for the root.
    pub component: u64,
}

/// A feature as `timeline.inspect` describes it.
#[derive(Debug, Serialize, JsonSchema)]
pub struct FeatureInfo {
    /// The feature's id.
    pub id: u64,
    pub name: String,
    /// The feature's type key (as the command that made it names it).
    #[serde(rename = "type")]
    pub kind: String,
    /// The type, in words.
    pub type_name: String,
    pub suppressed: bool,
    /// Whether the feature is after the history marker, so it is not built.
    pub rolled_back: bool,
    /// The units of the design. A length in `definition` or `inputs` that is arithmetic without a unit,
    /// such as `1/4`, is read in them. `timeline.add` takes it, so the length stays the same in a design
    /// with other units.
    pub design_units: String,
    /// The fields `timeline.edit`'s `set` changes, with their values now. A fillet's and a
    /// chamfer's always give `tangent_chain`.
    #[schemars(schema_with = "definition_schema")]
    pub definition: Value,
    /// For a hole placed by length expressions (`at`) or at one sketch point: where they place it
    /// now, as the hole is drilled from it, in the frame of `definition.position`, which keeps
    /// the point the hole was given when it was made. Left out for any other feature.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub position_now: Option<[f64; 3]>,
    /// The names the feature follows its picked edges and faces by; left out when it stores none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pick_names: Option<PickNames>,
    /// Fields left out of `definition` for their size, with what each holds.
    pub omitted: Vec<OmittedField>,
    /// The named inputs `parameters.change` can also set.
    pub inputs: Vec<FeatureInput>,
    /// Why the feature fails to build; null when it doesn't.
    pub error: Option<String>,
    /// The stable code of the kernel call it fails with; present only when it fails with one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error_code: Option<super::inspect::ErrorCodeReply>,
    /// A warning the feature built with; null when there is none.
    pub warning: Option<String>,
    /// An informational message when a hole's start moved to the first face.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// That a join kept pieces that only touch as separate bodies, with the edit that makes them
    /// one body, as the reply of a new feature says it. Absent when it kept none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notice: Option<super::features::FeatureNotice>,
    /// What the last build of the feature counted, for features that keep a report (Living
    /// Hinge: the fields of its create reply, slots to band_width_mm); absent for the others.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "report_schema")]
    pub report: Option<Value>,
    /// The bodies the feature made, from the model just before it and just after it. Left out
    /// when the feature is rolled back, suppressed or fails, so it built nothing.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub created_bodies: Option<Vec<String>>,
    /// The bodies there before the feature whose geometry the feature changed. Left out as
    /// `created_bodies` is.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub changed_bodies: Option<Vec<String>>,
    /// The bodies there before the feature and gone after it (a Combine's tools). Left out as
    /// `created_bodies` is.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub removed_bodies: Option<Vec<String>>,
}

fn report_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"type": "object", "description": "The feature's report: what its last build counted, by name."})
}

fn definition_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"type": "object", "description": "The feature's definition: its fields by name."})
}

/// The names a feature follows its picks by, as the design file stores them and
/// `timeline.export_script` writes them. `timeline.edit` does not change them: it works them out
/// again from the picks. A key is left out when the feature stores none of that kind.
#[derive(Debug, Default, Serialize, JsonSchema)]
pub struct PickNames {
    /// The persistent names of the picked edges, in the order of the picks.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "names_schema")]
    pub edge_names: Option<Value>,
    /// Where each picked edge sat in its body when it was picked.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "edge_refs_schema")]
    pub edge_refs: Option<Value>,
    /// The persistent names of the faces at the feature's face points, in their order.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "names_schema")]
    pub face_names: Option<Value>,
}

fn names_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"type": "array", "items": {"type": "string"}})
}

fn edge_refs_schema(_: &mut SchemaGenerator) -> Schema {
    let point = json!({"type": "array", "items": {"type": "number"}, "minItems": 3, "maxItems": 3});
    json_schema!({
        "type": "array",
        "items": {
            "type": "object",
            "description": "The edge's direction (zero for a curved edge), and the corners of its body's bounding box then.",
            "properties": {"dir": point, "min": point, "max": point},
            "required": ["dir", "min", "max"]
        }
    })
}

/// A field `timeline.inspect` left out of a definition.
#[derive(Debug, Serialize, JsonSchema)]
pub struct OmittedField {
    /// The field's name.
    pub field: String,
    /// What it holds.
    pub what: String,
}

/// One input of a feature.
#[derive(Debug, Serialize, JsonSchema)]
pub struct FeatureInput {
    /// What the input is, in words.
    pub label: String,
    /// The parameter it is bound to; null when none.
    pub param: Option<String>,
    /// Its expression.
    pub expression: String,
    /// The unit its number is read in. Length arithmetic without a unit is read in `design_units`.
    pub unit: String,
}

// The feature folder commands, Reorder, Move Timeline Items and Edit Feature (#13131):
// `timeline.group`, `ungroup`, `move_to_group`, `rename_group`, `reorder`, `reorder_many`,
// `move_many` and `redefine`.
//
// As above, each key reads as its handler reads it and fails with the handler's message; whether
// a feature, joint or folder exists, and whether a move would break the timeline, stays the
// handler's to check. A key a handler reads as text, a number or a flag, and otherwise takes as
// absent, is a plain optional field: the contract is the stricter of the two.

/// A move's place: exactly one of `position`, `after` and `before` (#34381). The handler counts
/// a key as given whatever it holds, `null` too, so each alternative needs only its key. Each
/// branch requires its key and refuses the other two, as `anyOf` under `allOf`, so the place
/// rule sits beside the `anyOf` that `move_many` uses for its items.
fn one_place(schema: &mut Schema) {
    const KEYS: [&str; 3] = ["position", "after", "before"];
    let branches: Vec<Value> = KEYS
        .iter()
        .map(|k| {
            let others: Vec<Value> = KEYS.iter().filter(|o| *o != k).map(|o| json!({"required": [o]})).collect();
            json!({"required": [k], "not": {"anyOf": others}})
        })
        .collect();
    let place = json!({"anyOf": branches});
    match schema.get_mut("allOf") {
        Some(Value::Array(all)) => all.push(place),
        _ => {
            schema.insert("allOf".into(), json!([place]));
        }
    }
}

fn feature_and_place_required(schema: &mut Schema) {
    require(schema, "feature");
    one_place(schema);
}

fn features_and_place_required(schema: &mut Schema) {
    require(schema, "features");
    one_place(schema);
}

/// `after` and `before` read as the handler reads them: a feature by id or name, refused with
/// the handler's message otherwise.
fn anchor<'de, D: Deserializer<'de>>(d: D, key: &str) -> Result<Option<FeatureRef>, D::Error> {
    match Value::deserialize(d)? {
        v @ (Value::Number(_) | Value::String(_)) => Ok(Some(FeatureRef(v))),
        _ => Err(D::Error::custom(whole(format!("`{key}` must be an id or name")))),
    }
}

fn after_anchor<'de, D: Deserializer<'de>>(d: D) -> Result<Option<FeatureRef>, D::Error> {
    anchor(d, "after")
}

fn before_anchor<'de, D: Deserializer<'de>>(d: D) -> Result<Option<FeatureRef>, D::Error> {
    anchor(d, "before")
}

fn group_and_name_required(schema: &mut Schema) {
    require(schema, "group");
    require(schema, "name");
}

fn feature_and_command_required(schema: &mut Schema) {
    require(schema, "feature");
    require(schema, "command");
}

fn move_needs_an_item(schema: &mut Schema) {
    require_any(schema, &["features", "joints", "groups"]);
}

fn move_many_needs_an_item(schema: &mut Schema) {
    require_any(schema, &["features", "groups"]);
    one_place(schema);
}

fn ungroup_needs_a_folder(schema: &mut Schema) {
    require_any(schema, &["group", "groups"]);
}

/// A list of features as `group_features` reads `features`: a list of up to 10000 ids and names.
/// `null` is refused. `MIN_ONE` is for the command that needs at least one.
#[derive(Clone, Debug, PartialEq)]
pub struct FeatureList<const MIN_ONE: bool = false>(pub Vec<FeatureRef>);

impl<'de, const MIN_ONE: bool> Deserialize<'de> for FeatureList<MIN_ONE> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let Value::Array(list) = Value::deserialize(d)? else {
            return Err(D::Error::custom(whole("`features` must be a list of feature ids or names")));
        };
        if list.is_empty() && MIN_ONE {
            return Err(D::Error::custom(whole("`features` must list at least one feature")));
        }
        if list.len() > MAX_LIST {
            return Err(D::Error::custom(whole("too many features")));
        }
        list.into_iter().map(FeatureRef::deserialize).collect::<Result<_, _>>().map(FeatureList).map_err(|e| D::Error::custom(e.to_string()))
    }
}

impl<const MIN_ONE: bool> JsonSchema for FeatureList<MIN_ONE> {
    fn schema_name() -> Cow<'static, str> {
        if MIN_ONE { "FeatureListNonEmpty" } else { "FeatureList" }.into()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let one = generator.subschema_for::<FeatureRef>();
        json_schema!({
            "description": "Features, each by id or name.",
            "type": "array",
            "items": one,
            "minItems": usize::from(MIN_ONE),
            "maxItems": MAX_LIST
        })
    }
}

/// `joints`, as `group_joints` reads it: a list of up to 10000 joint ids and names. `null` is
/// refused.
#[derive(Clone, Debug, PartialEq)]
pub struct JointList(pub Vec<Value>);

impl<'de> Deserialize<'de> for JointList {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match Value::deserialize(d)? {
            Value::Array(list) if list.len() <= MAX_LIST => {
                if list.iter().all(|v| v.is_number() || v.is_string()) {
                    Ok(JointList(list))
                } else {
                    Err(D::Error::custom(whole("`joint` must be an id or a name")))
                }
            }
            _ => Err(D::Error::custom(whole("`joints` must list at most 10000 joint ids or names"))),
        }
    }
}

impl JsonSchema for JointList {
    fn schema_name() -> Cow<'static, str> {
        "JointList".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "Joints, each by id or name.",
            "type": "array",
            "items": {"type": ["integer", "string"], "minimum": 0},
            "maxItems": MAX_LIST
        })
    }
}

/// A new folder's name as `timeline.group` reads `name`: text, which once the whitespace around
/// it is trimmed is at most 128 characters long. Nothing left means the default name.
#[derive(Clone, Debug, PartialEq)]
pub struct FolderName(pub String);

impl<'de> Deserialize<'de> for FolderName {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match Value::deserialize(d)? {
            Value::String(s) if s.trim().chars().count() > 128 => Err(D::Error::custom(whole("`name` must be 1…128 characters"))),
            Value::String(s) => Ok(FolderName(s)),
            // The handler reads a name that isn't text as absent, so the folder gets the default
            // name: a call that works today, left alone here.
            _ => Ok(FolderName(String::new())),
        }
    }
}

impl JsonSchema for FolderName {
    fn schema_name() -> Cow<'static, str> {
        "FolderName".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "Text at most 128 characters long once the whitespace around it is trimmed. Blank text means the default name. Anything but text is read as no name.",
            "type": "string"
        })
    }
}

/// `timeline.group`'s `parent`: one timeline folder id.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ParentFolder(pub u64);

impl<'de> Deserialize<'de> for ParentFolder {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Value::deserialize(d)?.as_u64().map(ParentFolder).ok_or_else(|| D::Error::custom(whole("`parent` must be a timeline folder id")))
    }
}

impl JsonSchema for ParentFolder {
    fn schema_name() -> Cow<'static, str> {
        "ParentFolder".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({"description": "A timeline folder, by id.", "type": "integer", "minimum": 0})
    }
}

/// `timeline.ungroup`'s `groups`: a list of 1 to 10000 timeline folder ids.
#[derive(Clone, Debug, PartialEq)]
pub struct FoldersToRemove(pub Vec<u64>);

impl<'de> Deserialize<'de> for FoldersToRemove {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match Value::deserialize(d)? {
            Value::Array(a) if !a.is_empty() && a.len() <= MAX_LIST => a
                .iter()
                .map(|v| v.as_u64().ok_or_else(|| D::Error::custom(whole("`groups` must contain timeline folder ids"))))
                .collect::<Result<_, _>>()
                .map(FoldersToRemove),
            Value::Array(_) => Err(D::Error::custom(whole("`groups` must list 1…10000 timeline folder ids"))),
            _ => Err(D::Error::custom(whole("`groups` must be a list of timeline folder ids"))),
        }
    }
}

impl JsonSchema for FoldersToRemove {
    fn schema_name() -> Cow<'static, str> {
        "FoldersToRemove".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "Timeline folders, by id.",
            "type": "array",
            "items": {"type": "integer", "minimum": 0},
            "minItems": 1,
            "maxItems": MAX_LIST
        })
    }
}

/// A `position` as `params::num` reads it: a number of absolute value below 1e9. A number below
/// 0 is read as 0, and a fraction is cut to a whole number.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SlotNumber(pub f64);

impl<'de> Deserialize<'de> for SlotNumber {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Value::deserialize(d)?
            .as_f64()
            .and_then(crate::params::finite)
            .map(SlotNumber)
            .ok_or_else(|| D::Error::custom(whole("`position` must be a number")))
    }
}

impl JsonSchema for SlotNumber {
    fn schema_name() -> Cow<'static, str> {
        "SlotNumber".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({"type": "number", "exclusiveMinimum": -1e9, "exclusiveMaximum": 1e9})
    }
}

/// A flag the move commands read: `null` is read as absent, and anything but true or false is
/// refused with `message`.
fn move_flag<'de, D: Deserializer<'de>>(d: D, message: &str) -> Result<Option<bool>, D::Error> {
    match Value::deserialize(d)? {
        Value::Null => Ok(None),
        Value::Bool(b) => Ok(Some(b)),
        _ => Err(D::Error::custom(whole(message))),
    }
}

fn active_flag<'de, D: Deserializer<'de>>(d: D) -> Result<Option<bool>, D::Error> {
    move_flag(d, "`active` must be true or false")
}

fn allow_errors_flag<'de, D: Deserializer<'de>>(d: D) -> Result<Option<bool>, D::Error> {
    move_flag(d, "`allow_errors` must be true or false")
}

/// A feature command's id, as `timeline.redefine` reads `command`: text.
#[derive(Clone, Debug, PartialEq)]
pub struct CommandId(pub String);

impl<'de> Deserialize<'de> for CommandId {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match Value::deserialize(d)? {
            Value::String(s) => Ok(CommandId(s)),
            _ => Err(D::Error::custom(whole("`command` must name the feature's command"))),
        }
    }
}

impl JsonSchema for CommandId {
    fn schema_name() -> Cow<'static, str> {
        "CommandId".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "The id of the command that makes the feature (`solid.extrude`, `solid.fillet`, …). Only the commands that make features are taken.",
            "type": "string"
        })
    }
}

/// `timeline.redefine`'s `params`: the feature command's own parameters. The handler passes
/// whatever it is given on to that command, which checks it, so any value is read here.
#[derive(Clone, Debug, PartialEq)]
pub struct CommandParams(pub Value);

impl<'de> Deserialize<'de> for CommandParams {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Value::deserialize(d).map(CommandParams)
    }
}

impl JsonSchema for CommandParams {
    fn schema_name() -> Cow<'static, str> {
        "CommandParams".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "The parameters of the feature's command, as `describe_command` shows them for it: the feature is rebuilt from them. Keys it takes that this leaves out take their defaults, except that some are kept from the feature being edited: an extrude's or revolve's `convention` and an extrude's run-to body, a feature's `participants`, a frame member's `names` (when `body_name` is unchanged) and `next_pair`, a thread's old size, a perforation's outline and an emboss's face. Any value is read here and passed on, and the command refuses what is not its parameters. `name` is ignored: the feature keeps its name. Body and feature patterns accept `body_name_start` (integer >= 0, default 1) and a `body_name_template` string or a `body_names` list of pinned names; giving both is refused.",
            "type": "object"
        })
    }
}

/// Make a new timeline folder holding features, joints and other folders, inside another folder
/// or at the top level. Features that are all in one folder get theirs inside that folder. The
/// features and joints leave any other folder they were in. Each folder must hold one unbroken
/// run of features, so the features given must be next to each other in the history. One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct TimelineGroupParams {
    /// Features to put in the folder, by id or name. Default: none.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "FeatureList")]
    pub features: Option<FeatureList>,
    /// Joints to put in the folder, by id or name. Default: none.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "JointList")]
    pub joints: Option<JointList>,
    /// Folders to move into the new one, by id. Default: none.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "FolderIds")]
    pub groups: Option<FolderIds>,
    /// The folder's name. Default: `Folder` and the number of folders there will be.
    #[serde(default)]
    pub name: Option<FolderName>,
    /// The folder to put the new one in, by id; `null` is the top level. Default: the innermost
    /// folder that already holds all of `features` and `groups`, or the top level when none does.
    #[serde(default)]
    pub parent: Option<ParentFolder>,
}

/// What `timeline.group` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct TimelineGroupMade {
    /// The new folder, by id.
    #[schemars(with = "u64")]
    pub group: ObjectId,
    /// Its name, without the whitespace around it.
    pub name: String,
    /// The folder it is in, by id; `null` at the top level.
    #[schemars(with = "Option<u64>")]
    pub parent: Option<ObjectId>,
    /// The folders moved into it, by id.
    #[schemars(with = "Vec<u64>")]
    pub groups: Vec<ObjectId>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// The keys `timeline.ungroup` reads. `groups` is read first: when it is given, `group` is not
/// read at all.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = ungroup_needs_a_folder)]
pub struct UngroupKeys {
    /// One folder to remove, by id. Ignored when `groups` is given; `null` is refused.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "FolderId")]
    pub group: Option<FolderId>,
    /// Folders to remove, by id: 1 to 10000. `null` is refused.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "FoldersToRemove")]
    pub groups: Option<FoldersToRemove>,
}

/// `timeline.ungroup`'s parameters: [`UngroupKeys`], read as the handler reads them, with
/// `group` not looked at when `groups` is given.
#[derive(Debug)]
pub struct TimelineUngroupParams(pub UngroupKeys);

impl<'de> Deserialize<'de> for TimelineUngroupParams {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let mut value = Value::deserialize(d)?;
        if let Value::Object(o) = &mut value
            && o.contains_key("groups")
        {
            o.remove("group");
        }
        super::path_de::deserialize_value(&value).map(TimelineUngroupParams).map_err(|e| D::Error::custom(located(&e)))
    }
}

impl JsonSchema for TimelineUngroupParams {
    fn schema_name() -> Cow<'static, str> {
        "TimelineUngroupParams".into()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let mut schema = UngroupKeys::json_schema(generator);
        schema.insert(
            "description".into(),
            "Remove timeline folders. The features, joints and folders in them stay in the timeline, and go up to the folder that held the removed one, or to the top level. Give `groups`, or `group` for one. One undo step.".into(),
        );
        schema
    }
}

/// What `timeline.ungroup` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct TimelineUngrouped {
    /// The folders removed, by id, each once.
    #[schemars(with = "Vec<u64>")]
    pub groups: Vec<ObjectId>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// Rename a timeline folder (the one that holds features and joints).
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = group_and_name_required)]
pub struct TimelineRenameGroupParams {
    // Optional in the type and required in the schema (`group_and_name_required`).
    /// The folder, by id.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "FolderId")]
    pub group: Option<FolderId>,
    /// The new name.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "NewName")]
    pub name: Option<NewName>,
}

/// What `timeline.rename_group` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct TimelineGroupRenamed {
    /// The folder, by id.
    #[schemars(with = "u64")]
    pub group: ObjectId,
    /// Its name now, without the whitespace around it.
    pub name: String,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// Move features, joints and folders into a timeline folder, or to the top level. They leave the
/// folders they were in, and each folder must still hold one unbroken run of features. Features
/// that are not next to the folder they go into move to its end, or to its start when they stand
/// before it or the end would break a feature; they are then active or rolled back as the features
/// there. Refused when a feature that worked would fail in both places. Features
/// moved to the top level from the middle of a folder go right after that folder; refused when a
/// feature that worked would fail there, or when an active one would end up behind the history
/// marker. Give at least one of `features`, `joints` and `groups`. One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = move_needs_an_item)]
pub struct TimelineMoveToGroupParams {
    /// Features to move, by id or name. Default: none.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "FeatureList")]
    pub features: Option<FeatureList>,
    /// Joints to move, by id or name. Default: none.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "JointList")]
    pub joints: Option<JointList>,
    /// Folders to move, by id. A folder can't go into itself or one of its own folders. Default:
    /// none.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "FolderIds")]
    pub groups: Option<FolderIds>,
    /// The folder to move them into, by id. Default: the top level, also when `null`.
    #[serde(default)]
    pub group: Option<FolderId>,
}

/// What `timeline.move_to_group` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct TimelineMovedToGroup {
    /// The features moved, by id.
    pub features: Vec<u64>,
    /// The joints moved, by id.
    pub joints: Vec<u64>,
    /// The folders moved, by id.
    #[schemars(with = "Vec<u64>")]
    pub groups: Vec<ObjectId>,
    /// The folder they are in now, by id; `null` at the top level.
    #[schemars(with = "Option<u64>")]
    pub group: Option<ObjectId>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// Move features and folders (with everything in them) to a place in the timeline and into a
/// folder, together, as one block and one undo step. The block keeps the order its features had.
/// Give at least one of `features` and `groups`. Refused when a feature that worked would fail,
/// unless `allow_errors` is true.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = move_many_needs_an_item)]
pub struct TimelineMoveManyParams {
    /// Features to move, by id or name. Default: none.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "FeatureList")]
    pub features: Option<FeatureList>,
    /// Folders to move, by id, with their features and nested folders. A folder can't go into
    /// itself or one of its own folders. Default: none.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "FolderIds")]
    pub groups: Option<FolderIds>,
    /// The folder to move them into, by id. Default: the top level, also when `null`.
    #[serde(default)]
    pub group: Option<FolderId>,
    // Optional in the type and required in the schema (`move_many_needs_an_item`).
    /// Where the block goes: the insertion slot among the timeline's features, counted before
    /// the block is taken out. A number below 0 is 0, a fraction is cut to a whole number, and a
    /// number past the end is the end. Give exactly one of `position`, `after` and `before`.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "SlotNumber")]
    pub position: Option<SlotNumber>,
    /// The block goes right after this feature, by id or name, found in the timeline as it is
    /// when the command runs. It can't be a feature the call moves.
    #[serde(default, deserialize_with = "after_anchor", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "FeatureRef")]
    pub after: Option<FeatureRef>,
    /// The block goes right before this feature, as `after` reads it.
    #[serde(default, deserialize_with = "before_anchor", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "FeatureRef")]
    pub before: Option<FeatureRef>,
    /// True: the moved features end up before the history marker. False: behind it. Other
    /// features keep their state. Default: the marker stays where it is. `null` is read as
    /// absent.
    #[serde(default, deserialize_with = "active_flag", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<bool>")]
    pub active: Option<bool>,
    /// True: make the move even when it breaks features that worked; they are listed in `broken`.
    /// Default: false, the move is refused. `null` is read as absent.
    #[serde(default, deserialize_with = "allow_errors_flag", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<bool>")]
    pub allow_errors: Option<bool>,
}

/// What `timeline.move_many` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct TimelineMoved {
    /// The features moved, by id, in the order they now have: those given and those of the
    /// folders, each once.
    pub features: Vec<u64>,
    /// The folders moved, by id.
    #[schemars(with = "Vec<u64>")]
    pub groups: Vec<ObjectId>,
    /// The folder they are in now, by id; `null` at the top level.
    #[schemars(with = "Option<u64>")]
    pub group: Option<ObjectId>,
    /// The slot asked for, as a whole number of at least 0, or the one `after` or `before` named.
    pub position: usize,
    /// With `allow_errors`: the features the move broke; empty when it broke none. Absent
    /// otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub broken: Option<Vec<BrokenFeature>>,
    /// The features whose warning the move gave, changed or ended, such as a joined wall left
    /// floating. The entries that are a text are about the design: a body kept as it was saved, or the
    /// pieces of a body to check. Absent when there is nothing to say.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<ReplyWarning>,
    /// Joints and mates that solved before and cannot now (the face, edge or origin they hold went),
    /// with why, as `joint.solve` lists them in `errors`. They stay in the design. Absent when there
    /// are none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub failing_joints: Vec<super::joints::JointProblem>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// A feature a move broke, which worked before.
#[derive(Debug, Serialize, JsonSchema)]
pub struct BrokenFeature {
    /// The feature's name.
    pub feature: String,
    /// Why it fails now.
    pub error: String,
}

// `timeline.reorder` reads `allow_errors` only once it knows the feature moves, which depends
// on the design, so the contract takes any value there and leaves a wrong one to the handler,
// which refuses it with its own message; reading it here would refuse a call that works.

/// Move one feature to another place in the timeline. Refused when a feature that worked would
/// fail, unless `allow_errors` is true. A feature in a timeline folder must stay next to the
/// others of its folder.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = feature_and_place_required)]
pub struct TimelineReorderParams {
    // Optional in the type and required in the schema (`feature_and_place_required`).
    /// The feature to move, by id or name.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "FeatureRef")]
    pub feature: Option<FeatureRef>,
    /// Its new index in the timeline, from 0. A number below 0 is 0, a fraction is cut to a whole
    /// number, and a number past the end is the last slot (the reply's `note` says so). Give
    /// exactly one of `position`, `after` and `before`.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "SlotNumber")]
    pub position: Option<SlotNumber>,
    /// The feature goes right after this other feature, by id or name, found in the timeline as
    /// it is when the command runs.
    #[serde(default, deserialize_with = "after_anchor", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "FeatureRef")]
    pub after: Option<FeatureRef>,
    /// The feature goes right before this other feature, as `after` reads it.
    #[serde(default, deserialize_with = "before_anchor", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "FeatureRef")]
    pub before: Option<FeatureRef>,
    /// True: the feature ends up before the history marker. False: behind it. Other features keep
    /// their state. Default: the marker stays where it is. `null` is read as absent.
    #[serde(default, deserialize_with = "active_flag", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<bool>")]
    pub active: Option<bool>,
    /// True: make the move even when it breaks features that worked; they are listed in `broken`.
    /// Default: false, the move is refused. `null` is read as absent. Anything but true, false
    /// or `null` is refused, except when `allow_errors` is not read: when the feature is already
    /// at `position` (and `active` is not given) nothing is moved, and a move that would break a
    /// timeline folder is refused first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<bool>")]
    pub allow_errors: Option<Value>,
}

/// What `timeline.reorder` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct TimelineReordered {
    /// The feature, by id.
    pub feature: u64,
    /// Its index now.
    pub position: usize,
    /// Its index before.
    pub from: usize,
    /// Whether it changed place.
    pub moved: bool,
    /// Why nothing moved, or that a position past the end meant the last slot. Absent when there
    /// is nothing to say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// With `allow_errors`: the features the move broke; empty when it broke none. Absent
    /// otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub broken: Option<Vec<BrokenFeature>>,
    /// The features whose warning the move gave, changed or ended, such as a joined wall left
    /// floating. The entries that are a text are about the design: a body kept as it was saved, or the
    /// pieces of a body to check. Absent when there is nothing to say.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<ReplyWarning>,
    /// Joints and mates that solved before and cannot now (the face, edge or origin they hold went),
    /// with why, as `joint.solve` lists them in `errors`. They stay in the design. Absent when there
    /// are none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub failing_joints: Vec<super::joints::JointProblem>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// Move several features together to one place in the timeline, as one block that keeps the
/// order the features have there. Refused when a feature that worked would fail, unless
/// `allow_errors` is true.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = features_and_place_required)]
pub struct TimelineReorderManyParams {
    // Optional in the type and required in the schema (`features_and_place_required`).
    /// The features to move, by id or name: at least one.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "FeatureList<true>")]
    pub features: Option<FeatureList<true>>,
    /// Where the block goes: the insertion slot among the timeline's features, counted before the
    /// block is taken out. A number below 0 is 0, a fraction is cut to a whole number, and a
    /// number past the end is the end. Give exactly one of `position`, `after` and `before`.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "SlotNumber")]
    pub position: Option<SlotNumber>,
    /// The block goes right after this feature, by id or name, found in the timeline as it is
    /// when the command runs. It can't be one of `features`.
    #[serde(default, deserialize_with = "after_anchor", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "FeatureRef")]
    pub after: Option<FeatureRef>,
    /// The block goes right before this feature, as `after` reads it.
    #[serde(default, deserialize_with = "before_anchor", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "FeatureRef")]
    pub before: Option<FeatureRef>,
    /// True: the moved features end up before the history marker. False: behind it. Other
    /// features keep their state. Default: the marker stays where it is. `null` is read as
    /// absent.
    #[serde(default, deserialize_with = "active_flag", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<bool>")]
    pub active: Option<bool>,
    /// True: make the move even when it breaks features that worked; they are listed in `broken`.
    /// Default: false, the move is refused. `null` is read as absent.
    #[serde(default, deserialize_with = "allow_errors_flag", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<bool>")]
    pub allow_errors: Option<bool>,
}

/// What `timeline.reorder_many` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct TimelineReorderedMany {
    /// The features moved, by id, in the order they now have.
    pub features: Vec<u64>,
    /// The slot asked for, or the one `after` or `before` named, at most the number of features
    /// the timeline holds.
    pub position: usize,
    /// With `allow_errors`: the features the move broke; empty when it broke none. Absent
    /// otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub broken: Option<Vec<BrokenFeature>>,
    /// The features whose warning the move gave, changed or ended, such as a joined wall left
    /// floating. The entries that are a text are about the design: a body kept as it was saved, or the
    /// pieces of a body to check. Absent when there is nothing to say.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<ReplyWarning>,
    /// Joints and mates that solved before and cannot now (the face, edge or origin they hold went),
    /// with why, as `joint.solve` lists them in `errors`. They stay in the design. Absent when there
    /// are none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub failing_joints: Vec<super::joints::JointProblem>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// Rebuild a feature in place from its command and parameters, keeping its place in the
/// timeline, its name and its folder. The feature's type can't change. Only the commands that
/// make features are taken. When the edited feature fails to build, the call returns that error
/// and the design is left as it was.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = feature_and_command_required)]
pub struct TimelineRedefineParams {
    // Optional in the type and required in the schema (`feature_and_command_required`).
    /// The feature, by id or name.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "FeatureRef")]
    pub feature: Option<FeatureRef>,
    /// The command that makes the feature, as `timeline.inspect` and the timeline name it.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "CommandId")]
    pub command: Option<CommandId>,
    /// That command's parameters. Body and feature patterns also accept
    /// `body_name_start`, an integer >= 0 (default 1), and `body_name_template`,
    /// a nonempty string. `body_name_template` cannot be used with `body_names`.
    /// Default: none.
    #[serde(default)]
    pub params: Option<CommandParams>,
    /// Read every axis, direction, origin and translation in `params` in the world, also one
    /// with the same numbers as the saved one. Default: false, which keeps a value sent back as
    /// `timeline.inspect` prints it (in the component's coordinates) as saved.
    #[serde(default)]
    pub world: Option<bool>,
}

/// What `timeline.redefine` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct TimelineRedefined {
    /// The feature, by id.
    pub feature: u64,
    /// How many features were rebuilt.
    pub recomputed: usize,
    /// How many features took an earlier result for the same inputs instead of being rebuilt.
    pub restored: usize,
    /// Whether the feature is after the history marker, so the edit is not built yet.
    pub rolled_back: bool,
    /// Later features that worked before the edit and now fail. Absent when there are none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub failing: Vec<FailingFeature>,
    /// What the feature's command noticed building it. Also, where a value in `params` reads
    /// differently in the world and in the component's coordinates: that it was kept as saved, or
    /// that it was within 1e-9 of the saved one and read in the world. Absent when there is nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
    /// With `rolled_back`: that the feature is not built, and what to do about it. Also that a
    /// loft saved leaning off its guide rails follows them after this edit, or a reduced fillet,
    /// kept at the radius an older version saved it with, gets the size this version builds, or
    /// which bodies an edit that names its bodies leaves the material and colour of behind. Also
    /// what went from the configuration table with an input the edit took away, and the cells that
    /// still read one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// That a join kept pieces that only touch as separate bodies, with the edit that makes them
    /// one body, as the reply of a new feature says it. Absent when it kept none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notice: Option<super::features::FeatureNotice>,
    /// An Endplate Connector's picked ends that don't fit it (by their place in `faces`), and why.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub left_out: Vec<super::end_plate::LeftOut>,
    /// Joints and mates that solved before and cannot now (the face, edge or origin they hold went),
    /// with why, as `joint.solve` lists them in `errors`. They stay in the design. Absent when there
    /// are none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub failing_joints: Vec<super::joints::JointProblem>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
    /// Why the feature fails to build, when the edit was kept with the feature in its failed
    /// state (`Session::set_keep_failed_features`, #34504). Left out otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// The material a Frame Member or an Endplate Connector gives its bodies, by name, or `member`
    /// for plates that have their members'. Left out when it is not set, and by other features.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub material: Option<String>,
    /// The library entry given, when `entry` named the material.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry: Option<String>,
}

/// Choose what a click on the model picks while no dialog or tool takes the pick: faces, edges
/// and vertices; the face's whole body; the feature that made it; the innermost placement or the
/// top-level component holding it; or sketch geometry only. A window setting: the design, its
/// history and the selection are untouched.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct SelectModeParams {
    /// The selection mode.
    #[serde(deserialize_with = "pick_mode")]
    #[schemars(schema_with = "pick_mode_schema")]
    pub mode: PickMode,
}

/// A selection mode, read by the handler's own reader.
fn pick_mode<'de, D: serde::Deserializer<'de>>(d: D) -> Result<PickMode, D::Error> {
    crate::cmd::pick_mode(&Value::deserialize(d)?).map_err(|e| serde::de::Error::custom(whole(e)))
}

/// The modes' ids, as one string enum.
fn pick_mode_schema(_: &mut SchemaGenerator) -> Schema {
    let ids: Vec<Value> = PickMode::ALL.iter().filter_map(|m| serde_json::to_value(m).ok()).collect();
    json_schema!({
        "description": "faces (faces, edges and vertices), bodies, features, parts (the innermost placement), components (the top-level placement) or sketch (sketch curves, points and profiles).",
        "type": "string",
        "enum": ids
    })
}

/// `select.dimensions_on_click`: whether a plain click on a face also shows the dimensions that
/// made it, to drag or type (#6642). A window setting: the design, its history and the selection
/// are untouched.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DimensionsOnClickParams {
    /// True shows the dimensions on a face click, false only selects; omitted switches between the two.
    #[serde(default)]
    pub on: Option<bool>,
}

/// What `select.dimensions_on_click` returns: the request echoed. The window applies it to its
/// preference; the design is not changed and nothing is added to undo.
#[derive(Debug, Serialize, JsonSchema)]
pub struct DimensionsOnClick {
    /// The requested state; absent when the call asked to switch.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub on: Option<bool>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// What `select.mode` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SelectModeResult {
    /// The selection mode now on.
    #[schemars(schema_with = "pick_mode_schema")]
    pub mode: PickMode,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::{
        AssistantParams, CheckpointParams, CheckpointResult, DialogOkParams, FeatureKeys, FeatureRef, FeatureSelection, FolderId, FolderIds,
        MarkerPosition, NewName, PaletteParams, RedoParams, RedoResult, RepeatParams, RestoreCheckpointParams, SelectModeParams, SelectModeResult,
        SetFields, TimelineComputeAllParams, TimelineComputeAllResult, TimelineDeleteParams, TimelineDeleteResult, TimelineDependentsParams,
        TimelineDependentsResult, TimelineEditParams, TimelineEditResult, TimelineInspectParams, TimelineInspectResult, TimelineMarkerResult,
        TimelineRenameParams, TimelineRenameResult, TimelineRollToParams, TimelineRollbackParams, TimelineStepParams, TimelineSuppressParams,
        TimelineSuppressResult, ToggleVisibilityParams, UndoParams, UndoResult,
    };
    use super::{
        TimelineGroupMade, TimelineGroupParams, TimelineGroupRenamed, TimelineMoveManyParams, TimelineMoveToGroupParams, TimelineMoved,
        TimelineMovedToGroup, TimelineRedefineParams, TimelineRedefined, TimelineRenameGroupParams, TimelineReorderManyParams, TimelineReorderParams,
        TimelineReordered, TimelineReorderedMany, TimelineUngroupParams, TimelineUngrouped,
    };
    use crate::schema::tests::{assert_keys, assert_strict_keeps_todays_errors, conforms};
    use crate::schema::{ParamCheck, input_schema_for, output_schema_for};
    use crate::{PickMode, Session};

    #[test]
    fn app_bar_customize_has_an_empty_contract_and_typed_reply() {
        let spec = crate::find_command("ui.appBarCustomize").unwrap();
        let contract = spec.contract.unwrap();
        assert!(contract.allowed_keys().is_empty());
        assert!(contract.check(&json!({})).is_empty());
        for input in [json!({"open":true}), json!([]), json!(false), json!(5), json!("customize")] {
            assert!(!contract.check(&input).is_empty(), "{input}");
        }
        let mut session = Session { param_check: ParamCheck::Strict, ..Session::default() };
        assert!(session.execute(spec.id, &json!({"open":true})).is_err());
        let reply = session.execute(spec.id, &json!({})).unwrap();
        let output = spec.output.unwrap()();
        assert_eq!(reply, json!({"available":true}));
        assert!(conforms(output.as_value(), output.as_value(), &reply));
    }

    #[test]
    fn app_bar_reset_has_an_empty_contract_and_a_typed_reply() {
        let spec = crate::find_command("ui.appBarReset").unwrap();
        let contract = spec.contract.unwrap();
        assert!(contract.allowed_keys().is_empty());
        assert!(contract.check(&json!({})).is_empty());
        for input in [json!({"reset":false}), json!([]), json!(false), json!(5), json!("reset")] {
            assert!(!contract.check(&input).is_empty(), "{input}");
        }
        let mut s = Session { param_check: ParamCheck::Strict, ..Session::default() };
        let error = s.execute(spec.id, &json!({"reset":false})).unwrap_err().to_string();
        assert!(error.contains("unknown key `reset`"), "{error}");
        let value = s.execute(spec.id, &json!({})).unwrap();
        assert_eq!(value, json!({"reset":true}));
        let output = spec.output.unwrap()();
        assert_eq!(output.as_value().pointer("/properties/reset/type"), Some(&json!("boolean")));
        assert_eq!(output.as_value().get("required"), Some(&json!(["reset"])));
        assert!(conforms(output.as_value(), output.as_value(), &value));
    }

    #[test]
    fn schemas_and_the_key_check_agree() {
        assert_keys(input_schema_for::<super::AppBarCustomizeParams>(), &[]);
        assert_keys(input_schema_for::<super::AppBarResetParams>(), &[]);
        assert_keys(input_schema_for::<RepeatParams>(), &[]);
        assert_keys(input_schema_for::<AssistantParams>(), &[]);
        assert_keys(input_schema_for::<PaletteParams>(), &[]);
        assert_keys(input_schema_for::<ToggleVisibilityParams>(), &[]);
        assert_keys(input_schema_for::<DialogOkParams>(), &[]);
        assert_keys(input_schema_for::<UndoParams>(), &[]);
        assert_keys(input_schema_for::<RedoParams>(), &[]);
        assert_keys(input_schema_for::<CheckpointParams>(), &["held", "internal"]);
        assert_keys(input_schema_for::<RestoreCheckpointParams>(), &["checkpoint", "expected_revision", "forget", "keep"]);
        assert_keys(input_schema_for::<TimelineComputeAllParams>(), &[]);
        assert_keys(input_schema_for::<TimelineDeleteParams>(), &["feature", "features", "groups", "to_marker"]);
        assert_keys(input_schema_for::<TimelineRenameParams>(), &["feature", "name"]);
        assert_keys(input_schema_for::<super::TimelineUseRebuiltParams>(), &["bodies"]);
        assert_keys(input_schema_for::<TimelineRollbackParams>(), &["feature", "position"]);
        assert_keys(input_schema_for::<TimelineRollToParams>(), &["feature", "position"]);
        assert_keys(input_schema_for::<TimelineStepParams>(), &[]);
        assert_keys(input_schema_for::<TimelineDependentsParams>(), &["feature", "features", "to_marker"]);
        assert_keys(input_schema_for::<TimelineSuppressParams>(), &["feature", "features", "groups", "suppressed"]);
        assert_keys(input_schema_for::<TimelineEditParams>(), &["feature", "set"]);
        assert_keys(input_schema_for::<TimelineInspectParams>(), &["feature", "features", "group"]);
        assert_keys(input_schema_for::<TimelineGroupParams>(), &["features", "groups", "joints", "name", "parent"]);
        assert_keys(input_schema_for::<TimelineUngroupParams>(), &["group", "groups"]);
        assert_keys(input_schema_for::<TimelineRenameGroupParams>(), &["group", "name"]);
        assert_keys(input_schema_for::<TimelineMoveToGroupParams>(), &["features", "group", "groups", "joints"]);
        assert_keys(
            input_schema_for::<TimelineMoveManyParams>(),
            &["active", "after", "allow_errors", "before", "features", "group", "groups", "position"],
        );
        assert_keys(input_schema_for::<TimelineReorderParams>(), &["active", "after", "allow_errors", "before", "feature", "position"]);
        assert_keys(input_schema_for::<TimelineReorderManyParams>(), &["active", "after", "allow_errors", "before", "features", "position"]);
        assert_keys(input_schema_for::<TimelineRedefineParams>(), &["command", "feature", "params", "world"]);
        assert_keys(input_schema_for::<SelectModeParams>(), &["mode"]);
    }

    #[test]
    fn strict_keeps_todays_errors() {
        assert_strict_keeps_todays_errors(&[
            ("edit.restore_checkpoint", json!({"checkpoint": "first"})),
            ("edit.restore_checkpoint", json!({"checkpoint": -1})),
            ("timeline.delete", json!({})),
            ("timeline.delete", json!({"features": []})),
            ("timeline.delete", json!({"features": true})),
            ("timeline.delete", json!({"features": [true]})),
            ("timeline.delete", json!({"features": ["Nope"]})),
            ("timeline.delete", json!({"features": [-1]})),
            ("timeline.delete", json!({"feature": null})),
            ("timeline.delete", json!({"feature": [1]})),
            ("timeline.delete", json!({"feature": 99})),
            ("timeline.delete", json!({"feature": 1.5})),
            ("timeline.delete", json!({"features": vec![1; 10_001]})),
            ("timeline.delete", json!({"groups": null})),
            ("timeline.delete", json!({"groups": 3})),
            ("timeline.delete", json!({"groups": ["a"]})),
            ("timeline.delete", json!({"groups": [77]})),
            ("timeline.delete", json!({"groups": vec![1; 10_001]})),
            ("timeline.rename", json!({})),
            ("timeline.rename", json!({"name": "x"})),
            ("timeline.rename", json!({"feature": null, "name": "x"})),
            ("timeline.rename", json!({"feature": true, "name": "x"})),
            ("timeline.rename", json!({"feature": 1})),
            ("timeline.rename", json!({"feature": 1, "name": ""})),
            ("timeline.rename", json!({"feature": 1, "name": "   "})),
            ("timeline.rename", json!({"feature": 1, "name": 5})),
            ("timeline.rename", json!({"feature": 1, "name": null})),
            ("timeline.rename", json!({"feature": 1, "name": "x".repeat(129)})),
            ("timeline.rename", json!({"feature": "Nope", "name": "x"})),
            ("timeline.rollback", json!({"position": "start"})),
            ("timeline.rollback", json!({"position": true})),
            ("timeline.rollback", json!({"position": [1]})),
            ("timeline.rollback", json!({"feature": null})),
            ("timeline.rollback", json!({"feature": true, "position": 1})),
            ("timeline.rollback", json!({"feature": "Nope"})),
            ("timeline.roll_to", json!({"position": "first"})),
            ("timeline.roll_to", json!({"position": "NaN"})),
            ("timeline.roll_to", json!({"position": 1e12})),
            ("timeline.roll_to", json!({"feature": {"id": 1}})),
            ("timeline.roll_to", json!({"feature": 99})),
            ("timeline.dependents", json!({})),
            ("timeline.dependents", json!({"feature": null})),
            ("timeline.dependents", json!({"feature": false})),
            ("timeline.dependents", json!({"feature": "Nope"})),
            ("timeline.suppress", json!({})),
            ("timeline.suppress", json!({"feature": true})),
            ("timeline.suppress", json!({"features": {}})),
            ("timeline.suppress", json!({"features": [true]})),
            ("timeline.suppress", json!({"features": vec![1; 10_001]})),
            ("timeline.suppress", json!({"feature": 1, "suppressed": "yes"})),
            ("timeline.suppress", json!({"feature": 1, "suppressed": 1})),
            ("timeline.suppress", json!({"feature": 1, "groups": null})),
            ("timeline.suppress", json!({"feature": 1, "groups": "a"})),
            ("timeline.suppress", json!({"feature": 1, "groups": [true]})),
            ("timeline.suppress", json!({"feature": "Nope"})),
            ("timeline.edit", json!({})),
            ("timeline.edit", json!({"set": {}})),
            ("timeline.edit", json!({"feature": null, "set": {}})),
            ("timeline.edit", json!({"feature": 1})),
            ("timeline.edit", json!({"feature": 1, "set": null})),
            ("timeline.edit", json!({"feature": 1, "set": []})),
            ("timeline.edit", json!({"feature": 1, "set": "radius"})),
            ("timeline.inspect", json!({})),
            ("timeline.inspect", json!({"feature": null})),
            ("timeline.inspect", json!({"feature": [1]})),
            ("timeline.inspect", json!({"feature": "Nope"})),
            ("timeline.inspect", json!({"group": null})),
            ("timeline.inspect", json!({"group": "a"})),
            ("timeline.inspect", json!({"group": -1})),
            ("timeline.inspect", json!({"group": 1.5})),
            ("timeline.inspect", json!({"group": 99})),
            ("timeline.inspect", json!({"features": null})),
            ("timeline.inspect", json!({"features": "All"})),
            ("timeline.inspect", json!({"features": 1})),
            ("timeline.inspect", json!({"features": ["Base"]})),
            ("timeline.inspect", json!({"features": [1, 1.5]})),
            ("timeline.inspect", json!({"features": [-1]})),
            ("timeline.inspect", json!({"features": vec![1; 10_001]})),
            ("timeline.inspect", json!({"features": "all", "feature": 1})),
            ("timeline.inspect", json!({"features": [1], "group": 1})),
            ("timeline.inspect", json!({"features": [1], "feature": null})),
            ("timeline.group", json!({"features": "A"})),
            ("timeline.group", json!({"features": null})),
            ("timeline.group", json!({"features": [null]})),
            ("timeline.group", json!({"features": [99]})),
            ("timeline.group", json!({"features": ["Nope"]})),
            ("timeline.group", json!({"features": vec![1; 10_001]})),
            ("timeline.group", json!({"joints": null})),
            ("timeline.group", json!({"joints": [true]})),
            ("timeline.group", json!({"joints": ["Nope"]})),
            ("timeline.group", json!({"groups": 3})),
            ("timeline.group", json!({"groups": null})),
            ("timeline.group", json!({"groups": ["a"]})),
            ("timeline.group", json!({"groups": [77]})),
            ("timeline.group", json!({"name": "x".repeat(129)})),
            ("timeline.group", json!({"parent": "a"})),
            ("timeline.group", json!({"parent": 77})),
            ("timeline.ungroup", json!({})),
            ("timeline.ungroup", json!({"group": null})),
            ("timeline.ungroup", json!({"group": "a"})),
            ("timeline.ungroup", json!({"group": 77})),
            ("timeline.ungroup", json!({"groups": []})),
            ("timeline.ungroup", json!({"groups": null})),
            ("timeline.ungroup", json!({"groups": 3})),
            ("timeline.ungroup", json!({"groups": ["a"]})),
            ("timeline.ungroup", json!({"groups": [77]})),
            ("timeline.ungroup", json!({"groups": vec![1; 10_001]})),
            ("timeline.rename_group", json!({})),
            ("timeline.rename_group", json!({"name": "x"})),
            ("timeline.rename_group", json!({"group": null, "name": "x"})),
            ("timeline.rename_group", json!({"group": 77, "name": "x"})),
            ("timeline.move_to_group", json!({})),
            ("timeline.move_to_group", json!({"features": []})),
            ("timeline.move_to_group", json!({"features": "A"})),
            ("timeline.move_to_group", json!({"features": [true]})),
            ("timeline.move_to_group", json!({"joints": [1.5]})),
            ("timeline.move_to_group", json!({"groups": ["a"]})),
            ("timeline.move_to_group", json!({"features": [1], "group": "a"})),
            ("timeline.move_to_group", json!({"features": [1], "group": 77})),
            ("timeline.move_many", json!({})),
            ("timeline.move_many", json!({"features": [1]})),
            ("timeline.move_many", json!({"features": [1], "position": "1"})),
            ("timeline.move_many", json!({"features": [1], "position": null})),
            ("timeline.move_many", json!({"features": [1], "position": 1e9})),
            ("timeline.move_many", json!({"features": [1], "position": 0, "active": "yes"})),
            ("timeline.move_many", json!({"features": [1], "position": 0, "group": "a"})),
            ("timeline.move_many", json!({"features": [1], "position": 0, "allow_errors": 0})),
            ("timeline.reorder", json!({})),
            ("timeline.reorder", json!({"feature": 1})),
            ("timeline.reorder", json!({"feature": null, "position": 0})),
            ("timeline.reorder", json!({"feature": 99, "position": 0})),
            ("timeline.reorder", json!({"feature": 1, "position": "0"})),
            ("timeline.reorder", json!({"feature": 1, "position": 0, "active": 1})),
            ("timeline.reorder_many", json!({})),
            ("timeline.reorder_many", json!({"features": null, "position": 0})),
            ("timeline.reorder_many", json!({"features": [], "position": 0})),
            ("timeline.reorder_many", json!({"features": 1, "position": 0})),
            ("timeline.reorder_many", json!({"features": [true], "position": 0})),
            ("timeline.reorder_many", json!({"features": [1]})),
            ("timeline.reorder_many", json!({"features": [1], "position": 0, "allow_errors": 0})),
            ("timeline.redefine", json!({})),
            ("timeline.redefine", json!({"feature": 1})),
            ("timeline.redefine", json!({"feature": 1, "command": 5})),
            ("timeline.redefine", json!({"feature": 1, "command": null})),
            ("timeline.redefine", json!({"command": "solid.box"})),
            ("timeline.redefine", json!({"feature": true, "command": "solid.box"})),
            ("timeline.redefine", json!({"feature": 1, "command": "solid.nope"})),
            ("timeline.redefine", json!({"feature": 1, "command": "file.save"})),
            ("select.mode", json!({"mode": "edges"})),
            ("select.mode", json!({"mode": "Bodies"})),
            ("select.mode", json!({"mode": 1})),
            ("select.mode", json!({"mode": null})),
            ("select.mode", json!({"mode": ["faces"]})),
        ]);
    }

    #[test]
    fn select_mode_replies_match_its_output_schema() {
        let schema = output_schema_for::<SelectModeResult>();
        let schema = schema.as_value();
        let mut s = Session { param_check: ParamCheck::Warn, ..Session::default() };
        for mode in PickMode::ALL {
            let r = s.execute("select.mode", &json!({"mode": mode})).unwrap_or_else(|e| panic!("{e}"));
            assert!(r.get("param_warnings").is_none(), "{r}");
            assert!(conforms(schema, schema, &r), "{r} doesn't match {schema}");
        }
        let r = s.execute("select.mode", &json!({"mode": "parts", "modes": "bodies"})).unwrap_or_else(|e| panic!("{e}"));
        assert!(r.get("param_warnings").is_some(), "{r}");
        assert!(conforms(schema, schema, &r), "{r} doesn't match {schema}");
        for bad in [json!({"mode": "edges"}), json!({"mode": 1}), json!({})] {
            assert!(!conforms(schema, schema, &bad), "{bad}");
        }
    }

    /// `select.dimensions_on_click` echoes the request, changes nothing in the design and adds
    /// no undo step; anything but an `on` bool is refused.
    #[test]
    fn dimensions_on_click_echoes_the_request_without_editing_the_design() {
        let schema = output_schema_for::<super::DimensionsOnClick>();
        let schema = schema.as_value();
        let mut s = Session::default();
        let before = s.doc.to_json();
        for (params, reply) in [
            (json!({}), json!({})),
            (Value::Null, json!({})),
            (json!({"on": true}), json!({"on": true})),
            (json!({"on": false}), json!({"on": false})),
        ] {
            let r = s.execute("select.dimensions_on_click", &params).unwrap_or_else(|e| panic!("{e}"));
            assert_eq!(r, reply);
            assert!(conforms(schema, schema, &r), "{r} doesn't match {schema}");
        }
        for params in [json!({"on": 1}), json!({"on": "true"}), json!({"unexpected": true}), json!(true), json!([])] {
            assert!(s.execute("select.dimensions_on_click", &params).is_err(), "{params}");
        }
        assert_eq!(s.doc.to_json(), before);
        assert!(s.undo.is_empty());
    }

    /// Undo, redo, a checkpoint, going back to it and forgetting one, in Warn: each reply matches
    /// its output schema and carries no warning.
    #[test]
    fn replies_match_the_output_schema() {
        let mut s = Session { param_check: ParamCheck::Warn, ..Session::default() };
        let mut run = |id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"));
        let matches = |schema: schemars::Schema, id: &str, reply: &Value| {
            let schema = schema.as_value();
            assert!(reply.get("param_warnings").is_none() && conforms(schema, schema, reply), "{id}: {reply} doesn't match {schema}");
        };
        run("solid.box", json!({"length": 10, "width": 10, "height": 10}));
        matches(output_schema_for::<UndoResult>(), "edit.undo", &run("edit.undo", json!({})));
        matches(output_schema_for::<RedoResult>(), "edit.redo", &run("edit.redo", json!({})));
        let taken = run("edit.checkpoint", json!({}));
        matches(output_schema_for::<CheckpointResult>(), "edit.checkpoint", &taken);
        run("solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [20, 0, 0]}));
        let back = run("edit.restore_checkpoint", json!({"checkpoint": taken["checkpoint"]}));
        assert_eq!(back["restored"], true, "{back}");
        matches(output_schema_for::<CheckpointResult>(), "edit.restore_checkpoint", &back);
        let again = run("edit.checkpoint", json!({}));
        let dropped = run("edit.restore_checkpoint", json!({"checkpoint": again["checkpoint"], "forget": true}));
        assert_eq!(dropped["restored"], false, "{dropped}");
        matches(output_schema_for::<CheckpointResult>(), "edit.restore_checkpoint", &dropped);
    }

    /// A part with a box, a sketch and an extrude of it, and a timeline folder holding the box.
    fn timeline_session(param_check: ParamCheck) -> (Session, u64) {
        let mut s = Session::default();
        let mut run = |id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"));
        run("solid.box", json!({"name": "Base", "length": 10, "width": 10, "height": 10}));
        run("sketch.create", json!({"plane": "XY"}));
        run("sketch.rectangle.center", json!({"center": [30, 0], "corner": [5, 5]}));
        run("sketch.finish", json!({}));
        run("solid.extrude", json!({"name": "Pad", "distance": 4, "operation": "new"}));
        let group = run("timeline.group", json!({"name": "Housing", "features": ["Base"]}))["group"].as_u64().unwrap_or_default();
        s.param_check = param_check;
        (s, group)
    }

    fn matches(schema: schemars::Schema, id: &str, reply: &Value) {
        let schema = schema.as_value();
        assert!(conforms(schema, schema, reply), "{id}: {reply} doesn't match {schema}");
        assert!(reply.get("param_warnings").is_none(), "{id}: {reply}");
    }

    fn issues(id: &str, p: Value) -> Vec<String> {
        crate::schema::issues(id, &p).into_iter().map(|i| i.message).collect()
    }

    /// Every form of every command, run for real in Warn: each reply matches its output schema and
    /// carries no warning, so the contract takes the call the handler takes.
    #[test]
    fn timeline_replies_match_the_output_schema() {
        let (mut s, group) = timeline_session(ParamCheck::Warn);
        let mut run = |id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"));

        let r = run("timeline.compute_all", json!({}));
        assert_eq!((r["features"].as_u64(), r["errors"].as_u64()), (Some(3), Some(0)), "{r}");
        matches(output_schema_for::<TimelineComputeAllResult>(), "timeline.compute_all", &r);

        for p in [json!({"feature": "Base"}), json!({"feature": 1}), json!({"feature": "Pad"})] {
            let r = run("timeline.inspect", p);
            assert!(r["definition"].is_object() && r["inputs"].is_array(), "{r}");
            matches(output_schema_for::<TimelineInspectResult>(), "timeline.inspect", &r);
        }
        // With `group` the folder is described and `feature` is not read, whatever it holds.
        for p in [
            json!({"group": group}),
            json!({"group": group, "feature": true}),
            json!({"group": group, "feature": null}),
            json!({"group": group, "feature": "Nope"}),
        ] {
            let r = run("timeline.inspect", p);
            assert_eq!(r["name"], "Housing", "{r}");
            matches(output_schema_for::<TimelineInspectResult>(), "timeline.inspect", &r);
        }
        let r = run("timeline.inspect", json!({"feature": "Pad"}));
        assert!(r["inputs"].as_array().is_some_and(|i| !i.is_empty()) && r["error"].is_null(), "{r}");
        // Several features: all of them, a list with an id that names none, an empty list.
        for (p, read, missing) in
            [(json!({"features": "all"}), 3, json!([])), (json!({"features": [3, 99, 1]}), 2, json!([99])), (json!({"features": []}), 0, json!([]))]
        {
            let r = run("timeline.inspect", p.clone());
            assert!(r["features"].as_array().is_some_and(|f| f.len() == read) && r["missing"] == missing, "{p}: {r}");
            assert!(r["document_id"].is_string() && r["revision"].is_u64(), "{p}: {r}");
            matches(output_schema_for::<TimelineInspectResult>(), "timeline.inspect", &r);
        }

        let r = run("timeline.dependents", json!({"feature": "Base"}));
        matches(output_schema_for::<TimelineDependentsResult>(), "timeline.dependents", &r);
        let r = run("timeline.dependents", json!({"feature": 2}));
        assert_eq!(r["deleted_with_it"], json!(["Pad"]), "{r}");
        matches(output_schema_for::<TimelineDependentsResult>(), "timeline.dependents", &r);

        // The marker: a count, a count as text, the end in any case, null, a feature (with a
        // `null` `position`, which is not given).
        for cmd in ["timeline.rollback", "timeline.roll_to"] {
            for p in [
                json!({"position": 1}),
                json!({"position": "2"}),
                json!({"position": " End "}),
                json!({"position": null}),
                json!({}),
                json!({"feature": "Base"}),
                json!({"feature": "Base", "position": null}),
            ] {
                let r = run(cmd, p.clone());
                assert!(r["marker"].is_u64() && r["features"] == 3, "{cmd} {p}: {r}");
                matches(output_schema_for::<TimelineMarkerResult>(), cmd, &r);
            }
        }

        // Suppress: one feature, a list, a single name as `features`, null keys read as absent, folders.
        for (p, shape) in [
            (json!({"feature": "Pad"}), "feature"),
            (json!({"feature": "Pad", "features": null, "groups": [], "suppressed": null}), "feature"),
            (json!({"features": ["Pad"], "suppressed": true}), "features"),
            (json!({"features": "Pad", "suppressed": false}), "features"),
            (json!({"feature": "Pad", "features": ["Base"]}), "features"),
            (json!({"features": [1, "Pad"]}), "features"),
            (json!({"groups": [group], "feature": null, "features": null}), "groups"),
            (json!({"groups": [group], "suppressed": false}), "groups"),
            (json!({"feature": "Pad", "groups": [group], "suppressed": true}), "groups"),
        ] {
            let r = run("timeline.suppress", p.clone());
            assert_eq!((r.get("feature").is_some(), r.get("groups").is_some()), (shape == "feature", shape == "groups"), "{p}: {r}");
            matches(output_schema_for::<TimelineSuppressResult>(), "timeline.suppress", &r);
        }
        run("timeline.suppress", json!({"features": ["Base", "Pad"], "suppressed": false}));

        // Edit.
        let r = run("timeline.edit", json!({"feature": "Pad", "set": {"extent": {"distance": "7"}}}));
        assert_eq!(r["feature"], 3, "{r}");
        matches(output_schema_for::<TimelineEditResult>(), "timeline.edit", &r);
        let r = run("timeline.edit", json!({"feature": 3, "set": {}}));
        matches(output_schema_for::<TimelineEditResult>(), "timeline.edit", &r);

        // Rename, also to the name it has (a reply without a change), and with spaces around it.
        for (feature, name, now) in [(json!("Base"), "  Block ", "Block"), (json!("Block"), "Block", "Block"), (json!(1), "Base", "Base")] {
            let r = run("timeline.rename", json!({"feature": feature, "name": name}));
            assert_eq!((r["feature"].as_u64(), r["name"].as_str()), (Some(1), Some(now)), "{r}");
            matches(output_schema_for::<TimelineRenameResult>(), "timeline.rename", &r);
        }

        // Delete: by name, by id, a list, a folder, with a later feature left failing.
        let r = run("timeline.delete", json!({"feature": "Pad", "features": null, "groups": []}));
        assert!(r["deleted"] == json!([3]) && r.get("joints").is_none() && r.get("groups").is_none() && r.get("failing").is_none(), "{r}");
        matches(output_schema_for::<TimelineDeleteResult>(), "timeline.delete", &r);
        run("edit.undo", json!({}));
        let r = run("timeline.delete", json!({"features": "Pad"}));
        matches(output_schema_for::<TimelineDeleteResult>(), "timeline.delete", &r);
        run("edit.undo", json!({}));
        let r = run("timeline.delete", json!({"features": [3, "Base"]}));
        assert_eq!(r["deleted"], json!([3, 1]), "{r}");
        matches(output_schema_for::<TimelineDeleteResult>(), "timeline.delete", &r);
        run("edit.undo", json!({}));
        let r = run("timeline.delete", json!({"groups": [group]}));
        assert!(r["deleted"] == json!([1]) && r["groups"] == json!([group]), "{r}");
        matches(output_schema_for::<TimelineDeleteResult>(), "timeline.delete", &r);
        run("edit.undo", json!({}));
    }

    /// A delete that leaves a later feature failing names it in `failing`.
    #[test]
    fn delete_reply_with_failing_features_matches_the_output_schema() {
        let mut s = Session { param_check: ParamCheck::Warn, ..Session::default() };
        let mut run = |id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"));
        run("solid.box", json!({"name": "A", "body_name": "Plate", "length": 10, "width": 10, "height": 10}));
        run("solid.box", json!({"name": "B", "body_name": "Other", "corner": [30, 0, 0], "length": 10, "width": 10, "height": 10}));
        run("solid.box", json!({"name": "C", "corner": [2, 2, 2], "length": 3, "width": 3, "height": 3, "operation": "cut", "targets": "Plate"}));
        let r = run("timeline.delete", json!({"feature": "A"}));
        assert!(r["failing"].as_array().is_some_and(|f| f.len() == 1 && f[0]["feature"] == "C" && f[0]["error"].is_string()), "{r}");
        matches(output_schema_for::<TimelineDeleteResult>(), "timeline.delete", &r);
    }

    /// A command that leaves a later joined wall floating names the wall and its warning (#36378),
    /// with `null` when it ends it, in the form of the reply's schema.
    #[test]
    fn timeline_commands_list_the_warning_of_a_wall_they_leave_floating() {
        let mut s = Session { param_check: ParamCheck::Strict, ..Session::default() };
        s.execute("solid.box", &json!({"name": "Base", "body_name": "Plate", "length": 40, "width": 20, "height": 10})).unwrap();
        // The wall stands on the riser, 5 mm above the base.
        let riser = json!({"name": "Riser", "corner": [0, 0, 10], "length": 40, "width": 20, "height": 5, "operation": "join", "targets": "Plate"});
        s.execute("solid.box", &riser).unwrap();
        let wall = json!({"name": "Wall", "corner": [10, 5, 15], "length": 4, "width": 10, "height": 10, "operation": "join", "targets": "Plate"});
        let wall = s.execute("solid.box", &wall).unwrap()["feature"].as_u64().unwrap();
        s.execute("solid.box", &json!({"name": "Other", "corner": [100, 0, 0], "length": 5, "width": 5, "height": 5})).unwrap();
        let suppress = output_schema_for::<TimelineSuppressResult>;
        let delete = output_schema_for::<TimelineDeleteResult>;
        for (command, params, schema, floats, listed) in [
            ("timeline.suppress", json!({"feature": "Riser", "suppressed": true}), suppress(), true, true),
            // Not built, the wall has no warning, but it has not ended; it comes back with it.
            ("timeline.suppress", json!({"feature": "Wall", "suppressed": true}), suppress(), false, false),
            ("timeline.suppress", json!({"feature": "Wall", "suppressed": false}), suppress(), true, true),
            ("timeline.suppress", json!({"feature": "Riser", "suppressed": false}), suppress(), false, true),
            ("timeline.reorder", json!({"feature": "Wall", "position": 1}), output_schema_for::<TimelineReordered>(), true, true),
            ("timeline.reorder", json!({"feature": "Wall", "position": 2}), output_schema_for::<TimelineReordered>(), false, true),
            ("timeline.reorder_many", json!({"features": ["Wall"], "before": "Riser"}), output_schema_for::<TimelineReorderedMany>(), true, true),
            ("timeline.move_many", json!({"features": ["Wall"], "after": "Riser"}), output_schema_for::<TimelineMoved>(), false, true),
            ("timeline.delete", json!({"feature": "Riser"}), delete(), true, true),
            // The same warning as before.
            ("timeline.delete", json!({"feature": "Other"}), delete(), true, false),
        ] {
            let reply = s.execute(command, &params).unwrap_or_else(|e| panic!("{command} {params}: {e}"));
            let warning = s.model.result(wall).unwrap().warning.clone();
            assert_eq!(warning.is_some(), floats, "{command} {params}: {warning:?}");
            assert!(warning.as_ref().is_none_or(|w| w.contains("`Plate` is now in 2 separate pieces")), "{command} {params}: {warning:?}");
            let expected = if listed { json!([{"feature": "Wall", "warning": warning}]) } else { Value::Null };
            assert_eq!(reply["warnings"], expected, "{command} {params}: {reply}");
            matches(schema, command, &reply);
        }
        // The list also holds texts, as for a body kept as it was saved.
        let both = json!({"feature": 1, "suppressed": true, "warnings": [{"feature": "Wall", "warning": null}, "Plate is kept as it was saved"]});
        matches(suppress(), "timeline.suppress", &both);
        assert!(!conforms(suppress().as_value(), suppress().as_value(), &json!({"feature": 1, "suppressed": true, "warnings": [5]})));
    }

    /// The part of #30933: a 40 x 30 x 10 plate with a pocket, `Box2`, and a round on its floor, `Fillet1`.
    fn plate_with_a_rounded_pocket() -> Session {
        let mut s = Session::default();
        for (id, p) in [
            ("solid.box", json!({"length": 40, "width": 30, "height": 10, "center": [0, 0, 5], "body_name": "Plate"})),
            ("solid.box", json!({"length": 20, "width": 20, "height": 10, "corner": [-10, -10, 3], "operation": "cut", "targets": ["Plate"]})),
            ("solid.fillet", json!({"edges": [[0, -10, 3], [0, 10, 3], [-10, 0, 3], [10, 0, 3]], "radius": 2})),
        ] {
            s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"));
        }
        s
    }

    fn floor_round_fails() -> Value {
        json!([{"feature": "Fillet1", "error": "nothing to blend: `Box2` is suppressed"}])
    }

    /// #30933, redo.json: what Suppress says it breaks, Redo says again, and so does an Undo that brings the
    /// failure back. A step that repairs it, or finds it failing already, names nothing.
    #[test]
    fn undo_and_redo_name_the_features_they_make_fail() {
        let mut s = plate_with_a_rounded_pocket();
        let mut run = |id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"));
        assert_eq!(run("timeline.suppress", json!({"feature": "Box2"}))["failing"], floor_round_fails());
        assert_eq!(run("edit.undo", json!({})), json!({"undone": "Suppress Feature"}));
        let redone = run("edit.redo", json!({}));
        assert_eq!(redone, json!({"redone": "Suppress Feature", "failing": floor_round_fails()}));
        matches(output_schema_for::<RedoResult>(), "edit.redo", &redone);

        run("solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [50, 0, 0], "operation": "new"}));
        assert!(run("edit.undo", json!({})).get("failing").is_none(), "it failed before");
        assert!(run("edit.redo", json!({})).get("failing").is_none(), "it failed before");

        run("timeline.suppress", json!({"feature": "Box2", "suppressed": false}));
        let undone = run("edit.undo", json!({}));
        assert_eq!(undone, json!({"undone": "Suppress Feature", "failing": floor_round_fails()}));
        matches(output_schema_for::<UndoResult>(), "edit.undo", &undone);
    }

    /// #30933, rollback.json: each command that moves the marker forward names a feature that fails now that it is
    /// built, whether the change that broke it came before or after the marker went back. Moved back, or where it
    /// is already, it names nothing.
    #[test]
    fn moving_the_marker_forward_names_the_features_that_fail() {
        for (id, p) in [
            ("timeline.rollback", json!({"position": "end"})),
            ("timeline.roll_to", json!({"position": "end"})),
            ("timeline.roll_to_end", json!({})),
            ("timeline.step_forward", json!({})),
        ] {
            for rolled_back_first in [true, false] {
                let mut s = plate_with_a_rounded_pocket();
                let mut run = |id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"));
                let back = json!({"features": 3, "marker": 2});
                if rolled_back_first {
                    assert_eq!(run("timeline.rollback", json!({"position": 2})), back);
                }
                assert_eq!(run("timeline.suppress", json!({"feature": "Box2"}))["failing"], floor_round_fails(), "{id}");
                if !rolled_back_first {
                    assert_eq!(run("timeline.rollback", json!({"position": 2})), back);
                }
                let forward = run(id, p.clone());
                assert_eq!(forward, json!({"features": 3, "marker": 3, "failing": floor_round_fails()}), "{id}, back first: {rolled_back_first}");
                matches(output_schema_for::<TimelineMarkerResult>(), id, &forward);
                assert_eq!(run(id, p.clone()), json!({"features": 3, "marker": 3}), "{id} again");
            }
        }
    }

    fn run(s: &mut Session, id: &str, p: Value) -> Value {
        s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
    }

    /// The plate as an extrude of the sketch `Outline`, with the pocket `Box1` suppressed, so that `Fillet1` fails.
    fn plate_from_a_sketch_whose_round_fails() -> Session {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Outline"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-20, -15], "p1": [20, 15]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "Outline", "distance": 10, "operation": "new", "body_name": "Plate"}));
        let pocket = json!({"length": 20, "width": 20, "height": 10, "corner": [-10, -10, 3], "operation": "cut", "targets": ["Plate"]});
        run(&mut s, "solid.box", pocket);
        run(&mut s, "solid.fillet", json!({"edges": [[0, -10, 3], [0, 10, 3], [-10, 0, 3], [10, 0, 3]], "radius": 2}));
        assert_eq!(run(&mut s, "timeline.suppress", json!({"feature": "Box1"}))["failing"][0]["feature"], "Fillet1");
        s
    }

    fn failing_now(s: &Session) -> Vec<&str> {
        s.model.results.iter().filter(|r| r.error.is_some()).map(|r| r.name.as_str()).collect()
    }

    /// While a sketch is open the features after it are not built. An Undo that closes it builds them again and
    /// names none that failed when the sketch was opened.
    #[test]
    fn an_undo_that_closes_a_sketch_names_nothing_that_failed_before() {
        let mut s = plate_from_a_sketch_whose_round_fails();
        run(&mut s, "sketch.edit", json!({"sketch": "Outline"}));
        assert_eq!(run(&mut s, "edit.undo", json!({})), json!({"undone": "Edit Sketch"}));
        assert_eq!(failing_now(&s), ["Fillet1"]);
    }

    /// The round was after the marker when the sketch was opened, so it was not built. An Undo that closes the
    /// sketch and puts the marker at the end builds it, and names it.
    #[test]
    fn an_undo_that_closes_a_sketch_names_what_was_after_the_marker() {
        let mut s = plate_from_a_sketch_whose_round_fails();
        run(&mut s, "timeline.rollback", json!({"position": 3}));
        run(&mut s, "sketch.edit", json!({"sketch": "Outline", "restore_marker": null}));
        let undone = run(&mut s, "edit.undo", json!({}));
        assert_eq!((&undone["undone"], &undone["failing"][0]["feature"]), (&json!("Edit Sketch"), &json!("Fillet1")), "{undone}");
        assert_eq!(undone["failing"].as_array().map(Vec::len), Some(1), "{undone}");
    }

    /// Closing the view a sketch is edited in finishes it, and the features after it wait for the next
    /// evaluation. An Undo that comes first names what it breaks, not what failed when the sketch was opened.
    #[test]
    fn an_undo_right_after_a_sketchs_view_closed_names_nothing_that_failed_before() {
        for (step, breaks) in [
            (("solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [50, 0, 0], "operation": "new"})), false),
            (("timeline.suppress", json!({"feature": "Box1", "suppressed": false})), true),
        ] {
            let mut s = plate_from_a_sketch_whose_round_fails();
            run(&mut s, step.0, step.1);
            run(&mut s, "sketch.edit", json!({"sketch": "Outline"}));
            let view = s.sketching_view.unwrap_or(1) + 99;
            s.sketching_view = Some(view);
            assert!(s.prepare_view_close(view).unwrap().is_some() && s.needs_sketch_finish_evaluation());
            assert!(failing_now(&s).is_empty(), "the round waits");
            let undone = run(&mut s, "edit.undo", json!({}));
            assert_eq!(undone.get("failing").is_some(), breaks, "{undone}");
            assert_eq!(failing_now(&s), ["Fillet1"]);
        }
    }

    #[test]
    fn edit_and_suppress_report_newly_failing_features() {
        for (command, params, schema) in [
            ("timeline.edit", json!({"feature": "Base", "set": {"body_names": ["Renamed"]}}), output_schema_for::<TimelineEditResult>()),
            ("timeline.suppress", json!({"feature": "Base", "suppressed": true}), output_schema_for::<TimelineSuppressResult>()),
        ] {
            let mut s = Session::default();
            s.execute("solid.box", &json!({"name": "Base", "body_name": "Plate", "corner": [0, 0, 0], "length": 10, "width": 10, "height": 10}))
                .unwrap();
            let cut = s
                .execute(
                    "solid.box",
                    &json!({"name": "Pocket", "corner": [2, 2, 2], "length": 3, "width": 3, "height": 3, "operation": "cut", "targets": "Plate"}),
                )
                .unwrap();
            let cut_id = cut["feature"].as_u64().unwrap();
            assert!(s.model.result(cut_id).unwrap().error.is_none());

            let reply = s.execute(command, &params).unwrap();
            let error = s.model.result(cut_id).unwrap().error.as_ref().unwrap();
            assert_eq!(reply["failing"], json!([{"feature": "Pocket", "error": error}]), "{command}");
            matches(schema, command, &reply);

            let again = s.execute(command, &params).unwrap();
            assert!(s.model.result(cut_id).unwrap().error.is_some());
            assert!(again.get("failing").is_none(), "{command}: {again}");
        }
    }

    /// An edit that leaves a joined wall floating names the wall and its warning (#36378), as
    /// `parameters.change` does: once when it gives the warning, not while the warning stays, and
    /// with `null` when it ends.
    #[test]
    fn an_edit_that_leaves_a_joined_wall_floating_lists_its_warning() {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"name": "Base", "body_name": "Plate", "length": 40, "width": 20, "height": 10})).unwrap();
        let wall = json!({"name": "Wall", "corner": [10, 5, 9], "length": 4, "width": 10, "height": 10, "operation": "join", "targets": "Plate"});
        let wall = s.execute("solid.box", &wall).unwrap()["feature"].as_u64().unwrap();
        let mut edit = |height: u32| {
            let reply = s.execute("timeline.edit", &json!({"feature": "Base", "set": {"height": height}})).unwrap();
            matches(output_schema_for::<TimelineEditResult>(), "timeline.edit", &reply);
            (reply, s.model.result(wall).unwrap().warning.clone())
        };
        let (reply, warning) = edit(12);
        assert!(warning.is_none() && reply.get("warnings").is_none(), "still one piece: {reply}");
        let (reply, warning) = edit(5);
        assert!(warning.as_ref().is_some_and(|w| w.contains("`Plate` is now in 2 separate pieces")), "{warning:?}");
        assert_eq!(reply["warnings"], json!([{"feature": "Wall", "warning": warning}]), "{reply}");
        let (reply, still) = edit(6);
        assert!(still == warning && reply.get("warnings").is_none(), "the same warning as before: {still:?} {reply}");
        let (reply, warning) = edit(10);
        assert_eq!((&reply["warnings"], warning), (&json!([{"feature": "Wall", "warning": null}]), None), "{reply}");
    }

    /// An edit that makes a cut split its body says so in `note` (#36378), with the cut's name and
    /// the pieces: when the plate gets thinner than the slot is deep, and when the slot itself is
    /// made deeper. It is not said again while the body stays split, nor when it is whole again.
    #[test]
    fn an_edit_that_makes_a_cut_split_the_body_says_so_in_its_note() {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"name": "Base", "body_name": "Plate", "length": 40, "width": 20, "height": 10})).unwrap();
        let slot = json!({"name": "Slot", "corner": [18, -1, -1], "length": 4, "width": 22, "height": 6, "operation": "cut", "targets": "Plate"});
        s.execute("solid.box", &slot).unwrap();
        let split = |mm3: u32| json!(format!("Slot: the cut split `Plate` into 2 bodies: `Plate` ({mm3} mm³), `Plate (1)` ({mm3} mm³)"));
        // Each piece is 18 x 20 mm, as high as the plate.
        for (feature, height, note) in [
            ("Base", 4, split(1440)),
            ("Base", 3, Value::Null),
            ("Base", 10, Value::Null),
            ("Slot", 12, split(3600)),
            ("Slot", 13, Value::Null),
            ("Slot", 6, Value::Null),
        ] {
            let reply = s.execute("timeline.edit", &json!({"feature": feature, "set": {"height": height}})).unwrap();
            assert_eq!(reply["note"], note, "{feature} {height}: {reply}");
            assert!(reply.get("warnings").is_none(), "a split is no warning: {reply}");
            matches(output_schema_for::<TimelineEditResult>(), "timeline.edit", &reply);
        }
    }

    /// In a run of edits a batch evaluates once, the last edit's reply lists the warnings the whole
    /// run gave, also when that edit evaluates the ones before it first, as one of an extrude does.
    #[test]
    fn the_last_edit_of_a_run_lists_the_warnings_the_run_gave() {
        for last in [json!({"feature": "Base", "set": {"height": 7}}), json!({"feature": "Pad", "set": {"extent": {"distance": "7"}}})] {
            let (mut s, _) = timeline_session(ParamCheck::Strict);
            for box_params in [
                json!({"name": "Plate", "body_name": "Slab", "corner": [100, 0, 0], "length": 20, "width": 20, "height": 10}),
                json!({"name": "Wall", "corner": [105, 5, 9], "length": 4, "width": 10, "height": 10, "operation": "join", "targets": "Slab"}),
            ] {
                s.execute("solid.box", &box_params).unwrap();
            }
            s.set_defer_edit_refreshes(true);
            let first = s.execute("timeline.edit", &json!({"feature": "Plate", "set": {"height": 5}})).unwrap();
            s.set_defer_edit_refreshes(false);
            assert!(first.get("warnings").is_none(), "not evaluated yet: {first}");
            let reply = s.execute("timeline.edit", &last).unwrap();
            let listed = reply["warnings"].as_array().unwrap_or_else(|| panic!("{last}: {reply}"));
            assert_eq!(listed.len(), 1, "{last}: {reply}");
            assert_eq!(listed[0]["feature"], "Wall", "{last}: {reply}");
            assert!(listed[0]["warning"].as_str().is_some_and(|w| w.contains("2 separate pieces")), "{last}: {reply}");
        }
    }

    /// A call that works today gets no warning and none that would be refused in strict: what the
    /// types accept is what the handlers read, case by case (the other forms are in
    /// `timeline_replies_match_the_output_schema`).
    #[test]
    fn the_types_read_each_key_as_the_handlers_do() {
        // A key a handler doesn't read in this case may hold anything.
        for (id, p) in [
            ("timeline.inspect", json!({"group": 1, "feature": {"anything": [1]}})),
            ("timeline.rollback", json!({"feature": 1, "position": null})),
            ("timeline.suppress", json!({"feature": null, "features": null, "groups": [1], "suppressed": null})),
            ("timeline.delete", json!({"features": null, "groups": [1]})),
            ("timeline.rollback", json!({"position": null})),
            ("timeline.rollback", json!({"position": "7"})),
            ("timeline.rollback", json!({"position": -3})),
            ("timeline.rename", json!({"feature": 3.0, "name": "é".repeat(64)})),
        ] {
            assert_eq!(issues(id, p.clone()), Vec::<String>::new(), "{id} {p}");
        }
        // What the handlers refuse, with their messages, as the check words it.
        for (id, p, message) in [
            ("timeline.inspect", json!({"group": null}), "`group` must be a timeline folder id"),
            ("timeline.inspect", json!({"feature": null}), "`feature` must be an id or name"),
            ("timeline.inspect", json!({"features": null}), "`features` must be a list of feature ids, or \"all\""),
            (
                "timeline.inspect",
                json!({"features": [2, "Pad"]}),
                "`features` takes feature ids, not names: a name is looked up in the active component, so give the feature's id",
            ),
            ("timeline.inspect", json!({"features": [2.5]}), "`features` must list feature ids, which are whole numbers"),
            ("timeline.inspect", json!({"features": vec![1; 10_001]}), "too many features"),
            ("timeline.inspect", json!({"features": "all", "group": 1}), "give `features` alone, without `feature` or `group`"),
            ("timeline.rollback", json!({"feature": null, "position": 1}), "`feature` must be an id or name"),
            ("timeline.rollback", json!({"feature": 1, "position": {"anything": true}}), "give `feature` or `position`, not both"),
            ("timeline.roll_to", json!({"feature": "Base", "position": [1, 2]}), "give `feature` or `position`, not both"),
            ("timeline.roll_to", json!({"position": "x"}), "`position` must be a number of features to keep active, or \"end\""),
            ("timeline.delete", json!({"feature": null}), "`feature` must be an id or name"),
            ("timeline.delete", json!({"groups": null}), "`groups` must be a list of timeline folder ids"),
            ("timeline.delete", json!({"features": [true]}), "`features` must list names or ids; the entry 1 is true"),
            ("timeline.delete", json!({"features": 4}), "`features` must be a list of names or ids; it is 4"),
            ("timeline.suppress", json!({"features": [null]}), "`feature` must be an id or name"),
            ("timeline.suppress", json!({"features": {}}), "`features` must be a list of feature ids or names"),
            ("timeline.suppress", json!({"feature": 1, "suppressed": 0}), "`suppressed` must be true or false"),
            ("timeline.rename", json!({"feature": 1, "name": " "}), "`name` must be 1…128 characters"),
            ("timeline.edit", json!({"feature": 1, "set": 1}), "`set` must be an object of fields"),
        ] {
            assert_eq!(issues(id, p.clone()), [message], "{id} {p}");
        }
        // Absent keys are left to the handlers' messages.
        for (id, p) in [
            ("timeline.rename", json!({})),
            ("timeline.edit", json!({})),
            ("timeline.dependents", json!({})),
            ("timeline.inspect", json!({})),
            ("timeline.delete", json!({})),
            ("timeline.suppress", json!({})),
        ] {
            assert_eq!(issues(id, p.clone()), Vec::<String>::new(), "{id} {p}");
        }
        // The types, on their own.
        let read = |v: Value| {
            (
                serde_json::from_value::<FeatureRef>(v.clone()).is_ok(),
                serde_json::from_value::<FeatureKeys>(v.clone()).is_ok(),
                serde_json::from_value::<FeatureSelection>(v.clone()).is_ok(),
                serde_json::from_value::<FolderIds>(v.clone()).is_ok(),
                serde_json::from_value::<FolderId>(v.clone()).is_ok(),
                serde_json::from_value::<NewName>(v.clone()).is_ok(),
                serde_json::from_value::<MarkerPosition>(v.clone()).is_ok(),
                serde_json::from_value::<SetFields>(v).is_ok(),
            )
        };
        assert_eq!(read(json!(3)), (true, false, true, false, true, false, true, false));
        assert_eq!(read(json!("Pad")), (true, true, true, false, false, true, false, false));
        assert_eq!(read(json!([1, "Pad"])), (false, true, true, false, false, false, false, false));
        assert_eq!(read(json!([1, 2])), (false, true, true, true, false, false, false, false));
        assert_eq!(read(json!({"a": 1})), (false, false, false, false, false, false, false, true));
        assert_eq!(read(json!(true)), (false, false, false, false, false, false, false, false));
        assert_eq!(serde_json::from_value::<MarkerPosition>(json!(" eNd ")).ok(), Some(MarkerPosition::End));
        assert_eq!(serde_json::from_value::<MarkerPosition>(json!("2.5")).ok(), Some(MarkerPosition::Count(2.5)));
        assert!(serde_json::from_value::<MarkerPosition>(json!(1e9)).is_err());
        assert!(serde_json::from_value::<NewName>(json!("x".repeat(129))).is_err());
        assert!(serde_json::from_value::<NewName>(json!(format!("  {}  ", "x".repeat(128)))).is_ok());
    }

    /// The schemas say what the handlers need: the keys they refuse a call without are required,
    /// and a call that works matches.
    #[test]
    fn the_schemas_take_what_the_handlers_read() {
        let takes = |schema: schemars::Schema, cases: &[(Value, bool)]| {
            let schema = schema.as_value();
            for (p, takes) in cases {
                assert_eq!(conforms(schema, schema, p), *takes, "{p}");
            }
        };
        takes(input_schema_for::<TimelineComputeAllParams>(), &[(json!({}), true)]);
        takes(input_schema_for::<TimelineStepParams>(), &[(json!({}), true), (json!({"position": 1}), false)]);
        takes(
            input_schema_for::<TimelineDeleteParams>(),
            &[
                (json!({"feature": "Pad"}), true),
                (json!({"features": ["Pad", 2]}), true),
                (json!({"features": "Pad", "groups": [1]}), true),
                (json!({"groups": [1]}), true),
                (json!({}), false),
                (json!({"feature": true}), false),
                (json!({"features": [true]}), false),
                (json!({"groups": "a"}), false),
            ],
        );
        takes(
            input_schema_for::<TimelineRenameParams>(),
            &[
                (json!({"feature": "Pad", "name": "Boss"}), true),
                (json!({"feature": 2, "name": "Boss"}), true),
                (json!({"feature": 2}), false),
                (json!({"name": "x"}), false),
            ],
        );
        for schema in [input_schema_for::<TimelineRollbackParams>(), input_schema_for::<TimelineRollToParams>()] {
            takes(
                schema,
                &[
                    (json!({}), true),
                    (json!({"position": 2}), true),
                    (json!({"position": "end"}), true),
                    (json!({"feature": "Pad"}), true),
                    (json!({"position": -1}), false),
                    (json!({"position": true}), false),
                    (json!({"feature": true}), false),
                ],
            );
        }
        // `null` is read as absent for these, as the types read it.
        takes(
            input_schema_for::<TimelineSuppressParams>(),
            &[(json!({"feature": "Pad", "suppressed": null}), true), (json!({"feature": null, "features": null, "groups": [1]}), true)],
        );
        for schema in [input_schema_for::<TimelineRollbackParams>(), input_schema_for::<TimelineRollToParams>()] {
            takes(schema, &[(json!({"position": null}), true)]);
        }
        takes(input_schema_for::<TimelineDependentsParams>(), &[(json!({"feature": 2}), true), (json!({}), false)]);
        takes(
            input_schema_for::<TimelineSuppressParams>(),
            &[
                (json!({"feature": "Pad"}), true),
                (json!({"features": ["Pad", 1], "suppressed": true}), true),
                (json!({"groups": [3]}), true),
                (json!({}), false),
                (json!({"feature": "Pad", "suppressed": "yes"}), false),
            ],
        );
        takes(
            input_schema_for::<TimelineEditParams>(),
            &[
                (json!({"feature": "Pad", "set": {"a": 1}}), true),
                (json!({"feature": "Pad"}), false),
                (json!({"set": {}}), false),
                (json!({"feature": "Pad", "set": 1}), false),
            ],
        );
        takes(
            input_schema_for::<TimelineInspectParams>(),
            &[
                (json!({"feature": "Pad"}), true),
                (json!({"group": 1}), true),
                (json!({"features": "all"}), true),
                (json!({"features": [1, 2]}), true),
                (json!({}), false),
                (json!({"group": "a"}), false),
                (json!({"features": ["Pad"]}), false),
                (json!({"features": "All"}), false),
                (json!({"features": [1], "feature": 1}), false),
                (json!({"features": "all", "group": 1}), false),
            ],
        );
    }

    /// Known gap, as in `component.replace_with_link` (`path` with `with`): the check leaves a key
    /// unread that the handler doesn't read in that case, but the published schema still types
    /// every key, so it describes the call without the unread key's value. Pinned so a change to
    /// either is deliberate.
    #[test]
    fn unread_keys_pass_the_check_but_not_the_schema() {
        let p = json!({"group": 1, "feature": true});
        assert_eq!(issues("timeline.inspect", p.clone()), Vec::<String>::new(), "{p}");
        let schema = input_schema_for::<TimelineInspectParams>();
        assert!(!conforms(schema.as_value(), schema.as_value(), &json!({"group": 1, "feature": true})));
    }

    /// A misspelt key still runs in Warn, and says so, with a reply that matches its schema.
    #[test]
    fn a_misspelt_key_is_reported_in_warn() {
        let (mut s, group) = timeline_session(ParamCheck::Warn);
        let mut run = |id: &str, p: Value, schema: schemars::Schema| {
            let r = s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"));
            let warnings = r["param_warnings"].as_array().map(|w| w.iter().filter_map(Value::as_str).collect::<Vec<_>>()).unwrap_or_default();
            assert_eq!(warnings.len(), 1, "{id}: {r}");
            assert!(warnings[0].starts_with("unknown key `"), "{id}: {warnings:?}");
            assert!(conforms(schema.as_value(), schema.as_value(), &r), "{id}: {r}");
        };
        run("timeline.compute_all", json!({"feture": 1}), output_schema_for::<TimelineComputeAllResult>());
        run("timeline.inspect", json!({"featur": "Base", "feature": "Base"}), output_schema_for::<TimelineInspectResult>());
        run("timeline.inspect", json!({"gruop": 1, "group": group}), output_schema_for::<TimelineInspectResult>());
        run("timeline.dependents", json!({"feature": "Base", "feaure": 1}), output_schema_for::<TimelineDependentsResult>());
        run("timeline.rollback", json!({"postion": 1}), output_schema_for::<TimelineMarkerResult>());
        run("timeline.roll_to", json!({"feature": "Base", "postion": 1}), output_schema_for::<TimelineMarkerResult>());
        run("timeline.suppress", json!({"feature": "Pad", "supressed": true}), output_schema_for::<TimelineSuppressResult>());
        run("timeline.edit", json!({"feature": "Pad", "sett": {}, "set": {}}), output_schema_for::<TimelineEditResult>());
        run("timeline.rename", json!({"feature": "Pad", "nme": "x", "name": "Boss"}), output_schema_for::<TimelineRenameResult>());
        run("timeline.delete", json!({"feature": "Boss", "feautres": []}), output_schema_for::<TimelineDeleteResult>());
    }

    /// Strict refuses a misspelt key before anything runs.
    #[test]
    fn strict_refuses_a_misspelt_key_and_changes_nothing() {
        let (mut s, _) = timeline_session(ParamCheck::Strict);
        let before = s.doc.to_json();
        for (id, p) in
            [("timeline.delete", json!({"feature": "Pad", "feautre": 1})), ("timeline.suppress", json!({"feature": "Pad", "supressed": true}))]
        {
            let e = s.execute(id, &p).unwrap_err().to_string();
            assert!(e.contains("unknown key"), "{e}");
            assert_eq!(s.doc.to_json(), before);
        }
    }

    /// A part with boxes A, B, C and D (ids 1 to 4, each apart from the others), a component and a
    /// joint of it, Hinge.
    fn folder_session(param_check: ParamCheck) -> Session {
        let mut s = Session::default();
        let mut run = |id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"));
        for (i, name) in ["A", "B", "C", "D"].into_iter().enumerate() {
            run("solid.box", json!({"name": name, "length": 5, "width": 5, "height": 5, "corner": [i as f64 * 20.0, 0, 0]}));
        }
        run("component.create", json!({"name": "Part"}));
        run("joint.as_built", json!({"type": "revolute", "a": 0, "b": "Part", "name": "Hinge"}));
        s.param_check = param_check;
        s
    }

    fn feature_ids(s: &Session) -> Vec<u64> {
        s.doc.features.iter().map(|f| f.id).collect()
    }

    /// Every form of the folder commands, Reorder, Move Timeline Items and Edit Feature, run for
    /// real in Warn: each reply matches its output schema and carries no warning, so the
    /// contract takes the call the handler takes.
    #[test]
    fn folder_and_reorder_replies_match_the_output_schema() {
        let mut s = folder_session(ParamCheck::Warn);
        let ids = feature_ids(&s);
        let (a, b, c, d) = (ids[0], ids[1], ids[2], ids[3]);
        let mut run = |id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"));

        // New folders: nothing in them, features, joints, a name with spaces, a blank name,
        // `null` for the keys that read it as absent, and a folder in a folder.
        let r = run("timeline.group", json!({}));
        assert_eq!((r["name"].as_str(), r["parent"].is_null(), &r["groups"]), (Some("Folder1"), true, &json!([])), "{r}");
        matches(output_schema_for::<TimelineGroupMade>(), "timeline.group", &r);
        let empty = r["group"].as_u64().unwrap_or_default();
        let r = run("timeline.group", json!({"name": "  Pair ", "features": ["A", b], "joints": ["Hinge"], "groups": [empty], "parent": null}));
        assert_eq!((r["name"].as_str(), &r["groups"]), (Some("Pair"), &json!([empty])), "{r}");
        matches(output_schema_for::<TimelineGroupMade>(), "timeline.group", &r);
        let pair = r["group"].as_u64().unwrap_or_default();
        let r = run("timeline.group", json!({"name": "   ", "features": [], "joints": [], "groups": [], "parent": pair}));
        assert_eq!((r["name"].as_str(), &r["parent"]), (Some("Folder3"), &json!(pair)), "{r}");
        matches(output_schema_for::<TimelineGroupMade>(), "timeline.group", &r);
        let inner = r["group"].as_u64().unwrap_or_default();
        let r = run("timeline.group", json!({"name": null, "features": [c]}));
        matches(output_schema_for::<TimelineGroupMade>(), "timeline.group", &r);
        let third = r["group"].as_u64().unwrap_or_default();
        let r = run("timeline.group", json!({"name": "é".repeat(64), "features": ["D"]}));
        matches(output_schema_for::<TimelineGroupMade>(), "timeline.group", &r);
        let fourth = r["group"].as_u64().unwrap_or_default();

        // Rename: with spaces around the name.
        let r = run("timeline.rename_group", json!({"group": third, "name": "  Third "}));
        assert_eq!((r["group"].as_u64(), r["name"].as_str()), (Some(third), Some("Third")), "{r}");
        matches(output_schema_for::<TimelineGroupRenamed>(), "timeline.rename_group", &r);

        // Move to a folder: features, joints, folders, to the top level with `null` or without `group`.
        let r = run("timeline.move_to_group", json!({"features": [c], "group": pair}));
        assert_eq!((&r["features"], &r["joints"], &r["group"]), (&json!([c]), &json!([]), &json!(pair)), "{r}");
        matches(output_schema_for::<TimelineMovedToGroup>(), "timeline.move_to_group", &r);
        let r = run("timeline.move_to_group", json!({"joints": ["Hinge"], "group": third}));
        assert_eq!(r["joints"].as_array().map(Vec::len), Some(1), "{r}");
        matches(output_schema_for::<TimelineMovedToGroup>(), "timeline.move_to_group", &r);
        let r = run("timeline.move_to_group", json!({"groups": [third], "features": [], "group": null}));
        assert!(r["group"].is_null() && r["groups"] == json!([third]), "{r}");
        matches(output_schema_for::<TimelineMovedToGroup>(), "timeline.move_to_group", &r);
        let r = run("timeline.move_to_group", json!({"features": ["C", c], "groups": [], "joints": []}));
        assert!(r["group"].is_null() && r["features"] == json!([c]), "{r}");
        matches(output_schema_for::<TimelineMovedToGroup>(), "timeline.move_to_group", &r);

        // Move many: features, folders, a folder, a place, the marker; a slot as a negative or
        // fractional number, and `null` for what reads it as absent.
        let r = run("timeline.move_many", json!({"features": [d], "position": 0}));
        assert_eq!((&r["features"], &r["group"], &r["position"]), (&json!([d]), &Value::Null, &json!(0)), "{r}");
        matches(output_schema_for::<TimelineMoved>(), "timeline.move_many", &r);
        let r = run("timeline.move_many", json!({"features": ["A"], "position": 2.7, "group": null, "active": null}));
        assert_eq!(r["position"], 2, "{r}");
        matches(output_schema_for::<TimelineMoved>(), "timeline.move_many", &r);
        let r = run("timeline.move_many", json!({"features": ["B"], "position": -3, "group": fourth, "active": true}));
        assert_eq!(r["position"], 0, "{r}");
        matches(output_schema_for::<TimelineMoved>(), "timeline.move_many", &r);
        let r = run("timeline.move_many", json!({"groups": [fourth], "features": [], "position": 100, "active": true}));
        matches(output_schema_for::<TimelineMoved>(), "timeline.move_many", &r);
        let r = run("timeline.move_many", json!({"groups": [fourth], "group": inner, "position": 1, "active": true}));
        matches(output_schema_for::<TimelineMoved>(), "timeline.move_many", &r);
        run("timeline.rollback", json!({"position": "end"}));

        // Remove folders: one, a list (also with a `group` that is not read), a list with a
        // folder twice.
        let r = run("timeline.ungroup", json!({"group": inner}));
        assert_eq!(r["groups"], json!([inner]), "{r}");
        matches(output_schema_for::<TimelineUngrouped>(), "timeline.ungroup", &r);
        let r = run("timeline.ungroup", json!({"groups": [fourth, fourth], "group": {"anything": [null]}}));
        assert_eq!(r["groups"], json!([fourth]), "{r}");
        matches(output_schema_for::<TimelineUngrouped>(), "timeline.ungroup", &r);
        let r = run("timeline.ungroup", json!({"groups": [pair, empty, third]}));
        matches(output_schema_for::<TimelineUngrouped>(), "timeline.ungroup", &r);

        // Reorder: a move, one place with a note (nothing moved; past the end), the marker, and
        // `allow_errors` with and without something broken.
        let r = run("timeline.reorder", json!({"feature": "A", "position": 3}));
        assert_eq!((&r["position"], &r["moved"]), (&json!(3), &json!(true)), "{r}");
        assert!(r.get("note").is_none() && r.get("broken").is_none(), "{r}");
        matches(output_schema_for::<TimelineReordered>(), "timeline.reorder", &r);
        let r = run("timeline.reorder", json!({"feature": a, "position": 3.9, "allow_errors": "not read here"}));
        assert_eq!(r["moved"], false, "{r}");
        assert!(r["note"].as_str().is_some_and(|n| n.starts_with("nothing moved")), "{r}");
        matches(output_schema_for::<TimelineReordered>(), "timeline.reorder", &r);
        let r = run("timeline.reorder", json!({"feature": "B", "position": 99, "active": null, "allow_errors": null}));
        assert!(r["note"].as_str().is_some_and(|n| n.contains("past the end")) && r["moved"] == true, "{r}");
        matches(output_schema_for::<TimelineReordered>(), "timeline.reorder", &r);
        let r = run("timeline.reorder", json!({"feature": "B", "position": -5, "active": true, "allow_errors": true}));
        assert_eq!(r["broken"], json!([]), "{r}");
        matches(output_schema_for::<TimelineReordered>(), "timeline.reorder", &r);
        run("timeline.rollback", json!({"position": 2}));
        let r = run("timeline.reorder", json!({"feature": "B", "position": 3, "active": false, "allow_errors": false}));
        assert!(r.get("broken").is_none(), "{r}");
        matches(output_schema_for::<TimelineReordered>(), "timeline.reorder", &r);
        run("timeline.rollback", json!({"position": "end"}));

        // Reorder many: a block, with the marker, with `allow_errors`.
        let r = run("timeline.reorder_many", json!({"features": ["A", c], "position": 4}));
        assert_eq!(r["position"], 4, "{r}");
        assert!(r.get("broken").is_none(), "{r}");
        matches(output_schema_for::<TimelineReorderedMany>(), "timeline.reorder_many", &r);
        let r = run("timeline.reorder_many", json!({"features": [d], "position": 0, "active": true, "allow_errors": true}));
        assert_eq!(r["broken"], json!([]), "{r}");
        matches(output_schema_for::<TimelineReorderedMany>(), "timeline.reorder_many", &r);
        let r = run("timeline.reorder_many", json!({"features": [b, "A"], "position": 100.5, "active": null, "allow_errors": false}));
        assert_eq!(r["position"], 4, "{r}");
        matches(output_schema_for::<TimelineReorderedMany>(), "timeline.reorder_many", &r);

        // Edit Feature: params of the command, none that change anything, a name that is
        // ignored, and a feature after the history marker.
        let r = run("timeline.redefine", json!({"feature": "A", "command": "solid.box", "params": {"length": 7, "width": 5, "height": 5}}));
        assert_eq!((&r["feature"], &r["rolled_back"]), (&json!(a), &json!(false)), "{r}");
        assert!(r.get("note").is_none() && r.get("warning").is_none(), "{r}");
        matches(output_schema_for::<TimelineRedefined>(), "timeline.redefine", &r);
        let r = run(
            "timeline.redefine",
            json!({"feature": b, "command": "solid.box", "params": {"name": "Other", "length": 7, "width": 5, "height": 5, "corner": [20, 0, 0]}}),
        );
        matches(output_schema_for::<TimelineRedefined>(), "timeline.redefine", &r);
        run("timeline.rollback", json!({"position": 0}));
        let r = run("timeline.redefine", json!({"feature": "D", "command": "solid.box", "params": {"length": 9, "width": 5, "height": 5}}));
        assert_eq!(r["rolled_back"], true, "{r}");
        assert!(r["note"].as_str().is_some_and(|n| n.contains("after the history marker")), "{r}");
        matches(output_schema_for::<TimelineRedefined>(), "timeline.redefine", &r);
    }

    /// Reorder, Reorder Many and Edit Feature with something in the way: a move that is made
    /// anyway lists what it broke, and an edit that gives a warning says so.
    #[test]
    fn replies_with_broken_features_and_warnings_match_the_output_schema() {
        let (mut s, _) = timeline_session(ParamCheck::Warn);
        let mut run = |id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"));
        // The extrude can't come before its sketch.
        let r = run("timeline.reorder", json!({"feature": "Pad", "position": 1, "allow_errors": true}));
        assert!(r["broken"].as_array().is_some_and(|b| b.len() == 1 && b[0]["feature"] == "Pad" && b[0]["error"].is_string()), "{r}");
        matches(output_schema_for::<TimelineReordered>(), "timeline.reorder", &r);
        run("edit.undo", json!({}));
        let r = run("timeline.reorder_many", json!({"features": ["Pad"], "position": 1, "allow_errors": true}));
        assert!(r["broken"].as_array().is_some_and(|b| !b.is_empty()), "{r}");
        matches(output_schema_for::<TimelineReorderedMany>(), "timeline.reorder_many", &r);
        run("edit.undo", json!({}));
        let r = run("timeline.move_many", json!({"features": ["Pad"], "position": 1, "allow_errors": true}));
        assert!(r["broken"].as_array().is_some_and(|b| !b.is_empty()), "{r}");
        matches(output_schema_for::<TimelineMoved>(), "timeline.move_many", &r);
    }

    /// A call that works today gets no warning and none that would be refused in strict: what the
    /// types accept is what the handlers read (the other forms are in
    /// `folder_and_reorder_replies_match_the_output_schema`).
    #[test]
    fn the_folder_types_read_each_key_as_the_handlers_do() {
        // Keys a handler doesn't read in this case may hold anything; `null` is read as absent
        // where the handler does so.
        for (id, p) in [
            ("timeline.ungroup", json!({"groups": [1], "group": null})),
            ("timeline.ungroup", json!({"groups": [1], "group": "x"})),
            ("timeline.group", json!({"name": "", "parent": null, "features": [1, "A", 1], "joints": [3, "H"], "groups": []})),
            ("timeline.group", json!({"name": 5, "features": [1]})),
            ("timeline.group", json!({"name": "x".repeat(128), "parent": 4})),
            ("timeline.group", json!({"name": format!("  {}  ", "x".repeat(128))})),
            ("timeline.move_to_group", json!({"features": [1], "group": null})),
            ("timeline.move_many", json!({"features": [1], "position": -1e8, "active": null, "group": null})),
            ("timeline.reorder", json!({"feature": 1.0, "position": 1e8, "allow_errors": null, "active": null})),
            ("timeline.reorder", json!({"feature": "A", "position": 0.5})),
            ("timeline.reorder", json!({"feature": 1, "position": 0, "allow_errors": "no"})),
            ("timeline.reorder_many", json!({"features": ["A", 2], "position": 0})),
            ("timeline.redefine", json!({"feature": 1, "command": "solid.box"})),
            ("timeline.redefine", json!({"feature": 1, "command": "solid.box", "params": null})),
            ("timeline.redefine", json!({"feature": 1, "command": "solid.box", "params": [1]})),
        ] {
            assert_eq!(issues(id, p.clone()), Vec::<String>::new(), "{id} {p}");
        }
        // What the handlers refuse, with their messages, as the check words it.
        for (id, p, message) in [
            ("timeline.group", json!({"features": "A"}), "`features` must be a list of feature ids or names"),
            ("timeline.group", json!({"features": null}), "`features` must be a list of feature ids or names"),
            ("timeline.group", json!({"features": [null]}), "`feature` must be an id or name"),
            ("timeline.group", json!({"features": vec![1; 10_001]}), "too many features"),
            ("timeline.group", json!({"joints": null}), "`joints` must list at most 10000 joint ids or names"),
            ("timeline.group", json!({"joints": [true]}), "`joint` must be an id or a name"),
            ("timeline.group", json!({"groups": 3}), "`groups` must be a list of timeline folder ids"),
            ("timeline.group", json!({"groups": [-1]}), "`groups` must contain folder ids"),
            ("timeline.group", json!({"name": "x".repeat(129)}), "`name` must be 1…128 characters"),
            ("timeline.group", json!({"parent": "a"}), "`parent` must be a timeline folder id"),
            ("timeline.ungroup", json!({"groups": []}), "`groups` must list 1…10000 timeline folder ids"),
            ("timeline.ungroup", json!({"groups": null}), "`groups` must be a list of timeline folder ids"),
            ("timeline.ungroup", json!({"groups": ["a"]}), "`groups` must contain timeline folder ids"),
            ("timeline.ungroup", json!({"group": null}), "`group` must be a timeline folder id"),
            ("timeline.rename_group", json!({"group": 1, "name": " "}), "`name` must be 1…128 characters"),
            ("timeline.rename_group", json!({"group": "a", "name": "x"}), "`group` must be a timeline folder id"),
            ("timeline.move_to_group", json!({"group": "a"}), "`group` must be a timeline folder id"),
            ("timeline.move_many", json!({"features": [1], "position": "1"}), "`position` must be a number"),
            ("timeline.move_many", json!({"features": [1], "position": 1, "active": "yes"}), "`active` must be true or false"),
            ("timeline.move_many", json!({"features": [1], "position": 1, "allow_errors": "yes"}), "`allow_errors` must be true or false"),
            ("timeline.reorder", json!({"feature": 1, "position": 1e9}), "`position` must be a number"),
            ("timeline.reorder", json!({"feature": null, "position": 1}), "`feature` must be an id or name"),
            ("timeline.reorder_many", json!({"features": [], "position": 1}), "`features` must list at least one feature"),
            ("timeline.reorder_many", json!({"features": 1, "position": 1}), "`features` must be a list of feature ids or names"),
            ("timeline.redefine", json!({"feature": 1, "command": 5}), "`command` must name the feature's command"),
            ("timeline.redefine", json!({"feature": true, "command": "solid.box"}), "`feature` must be an id or name"),
        ] {
            assert_eq!(issues(id, p.clone()), [message], "{id} {p}");
        }
        // Absent keys are left to the handlers' messages.
        for (id, p) in [
            ("timeline.ungroup", json!({})),
            ("timeline.rename_group", json!({})),
            ("timeline.move_to_group", json!({})),
            ("timeline.move_many", json!({})),
            ("timeline.reorder", json!({})),
            ("timeline.reorder_many", json!({})),
            ("timeline.redefine", json!({})),
        ] {
            assert_eq!(issues(id, p.clone()), Vec::<String>::new(), "{id} {p}");
        }
    }

    /// The schemas say what the handlers need: the keys they refuse a call without are required,
    /// and a call that works matches.
    #[test]
    fn the_folder_schemas_take_what_the_handlers_read() {
        let takes = |schema: schemars::Schema, cases: &[(Value, bool)]| {
            let schema = schema.as_value();
            for (p, takes) in cases {
                assert_eq!(conforms(schema, schema, p), *takes, "{p}");
            }
        };
        takes(
            input_schema_for::<TimelineGroupParams>(),
            &[
                (json!({}), true),
                (json!({"name": "Box", "features": ["A", 2], "joints": ["H", 1], "groups": [3], "parent": 4}), true),
                (json!({"features": "A"}), false),
                (json!({"joints": null}), false),
                (json!({"parent": "x"}), false),
            ],
        );
        takes(
            input_schema_for::<TimelineUngroupParams>(),
            &[
                (json!({"group": 1}), true),
                (json!({"groups": [1, 2]}), true),
                (json!({}), false),
                (json!({"groups": []}), false),
                (json!({"group": null}), false),
            ],
        );
        takes(
            input_schema_for::<TimelineRenameGroupParams>(),
            &[
                (json!({"group": 1, "name": "x"}), true),
                (json!({"group": 1}), false),
                (json!({"name": "x"}), false),
                (json!({"group": 1, "name": ""}), true),
            ],
        );
        takes(
            input_schema_for::<TimelineMoveToGroupParams>(),
            &[
                (json!({"features": [1]}), true),
                (json!({"joints": ["H"], "group": null}), true),
                (json!({"groups": [2], "group": 3}), true),
                (json!({}), false),
                (json!({"group": 3}), false),
            ],
        );
        takes(
            input_schema_for::<TimelineMoveManyParams>(),
            &[
                (json!({"features": [1], "position": 2}), true),
                (json!({"groups": [1], "position": -2.5, "group": 3, "active": false}), true),
                (json!({"features": [1]}), false),
                (json!({"position": 1}), false),
                (json!({"features": [1], "position": 1e9}), false),
                (json!({"features": [1], "position": 1, "active": 1}), false),
                (json!({"features": [1], "position": 1, "allow_errors": true}), true),
                (json!({"features": [1], "position": 1, "allow_errors": "yes"}), false),
                (json!({"features": [1], "after": "A"}), true),
                (json!({"groups": [1], "before": 2}), true),
                (json!({"features": [1], "after": "A", "position": 1}), false),
            ],
        );
        takes(
            input_schema_for::<TimelineReorderParams>(),
            &[
                (json!({"feature": "A", "position": 2}), true),
                (json!({"feature": 1, "position": 2, "active": true, "allow_errors": false}), true),
                (json!({"feature": "A"}), false),
                (json!({"position": 2}), false),
                (json!({"feature": "A", "position": "2"}), false),
                (json!({"feature": "A", "after": "B"}), true),
                (json!({"feature": "A", "before": 2}), true),
                (json!({"feature": "A", "after": "B", "before": "C"}), false),
            ],
        );
        takes(
            input_schema_for::<TimelineReorderManyParams>(),
            &[
                (json!({"features": ["A", 2], "position": 0}), true),
                (json!({"features": [], "position": 0}), false),
                (json!({"features": ["A"]}), false),
                (json!({"position": 0}), false),
                (json!({"features": ["A"], "before": "B"}), true),
                (json!({"features": ["A"], "position": 0, "before": "B"}), false),
            ],
        );
        takes(
            input_schema_for::<TimelineRedefineParams>(),
            &[
                (json!({"feature": "A", "command": "solid.box", "params": {"length": 1}}), true),
                (json!({"feature": "A", "command": "solid.box"}), true),
                (json!({"feature": "A"}), false),
                (json!({"command": "solid.box"}), false),
                (json!({"feature": "A", "command": "solid.box", "params": 1}), false),
            ],
        );
    }

    /// A misspelt key still runs in Warn, and says so, with a reply that matches its schema.
    #[test]
    fn a_misspelt_folder_key_is_reported_in_warn() {
        let mut s = folder_session(ParamCheck::Warn);
        let mut run = |id: &str, p: Value, schema: schemars::Schema| {
            let r = s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"));
            let warnings = r["param_warnings"].as_array().map(|w| w.iter().filter_map(Value::as_str).collect::<Vec<_>>()).unwrap_or_default();
            assert_eq!(warnings.len(), 1, "{id}: {r}");
            assert!(warnings[0].starts_with("unknown key `"), "{id}: {warnings:?}");
            assert!(conforms(schema.as_value(), schema.as_value(), &r), "{id}: {r}");
            r
        };
        let made = run("timeline.group", json!({"name": "F", "feautres": ["A"], "features": ["A"]}), output_schema_for::<TimelineGroupMade>());
        let group = made["group"].as_u64().unwrap_or_default();
        run("timeline.rename_group", json!({"group": group, "nme": "x", "name": "G"}), output_schema_for::<TimelineGroupRenamed>());
        run("timeline.move_to_group", json!({"features": ["B"], "gruop": 1, "group": group}), output_schema_for::<TimelineMovedToGroup>());
        // `joints` is not read by `timeline.move_many`, so naming it is a mistake too.
        run("timeline.move_many", json!({"features": ["B"], "joints": ["Hinge"], "position": 1}), output_schema_for::<TimelineMoved>());
        run("timeline.reorder", json!({"feature": "B", "postion": 1, "position": 2}), output_schema_for::<TimelineReordered>());
        run("timeline.reorder_many", json!({"features": ["B"], "position": 0, "alow_errors": true}), output_schema_for::<TimelineReorderedMany>());
        run(
            "timeline.redefine",
            json!({"feature": "A", "command": "solid.box", "parmas": {}, "params": {"length": 6, "width": 5, "height": 5}}),
            output_schema_for::<TimelineRedefined>(),
        );
        run("timeline.ungroup", json!({"groups": [group], "grops": 1}), output_schema_for::<TimelineUngrouped>());
    }

    /// Strict refuses a misspelt key before anything runs, and a call with only the keys the
    /// handler reads goes through.
    #[test]
    fn strict_refuses_a_misspelt_folder_key_and_changes_nothing() {
        let mut s = folder_session(ParamCheck::Strict);
        let before = s.doc.to_json();
        for (id, p) in [
            ("timeline.group", json!({"features": ["A"], "feautres": 1})),
            ("timeline.ungroup", json!({"group": 1, "grop": 1})),
            ("timeline.rename_group", json!({"group": 1, "name": "x", "nme": 1})),
            ("timeline.move_to_group", json!({"features": ["A"], "gruop": 1})),
            ("timeline.move_many", json!({"features": ["A"], "position": 0, "joints": []})),
            ("timeline.reorder", json!({"feature": "A", "position": 2, "postion": 1})),
            ("timeline.reorder_many", json!({"features": ["A"], "position": 2, "alow_errors": true})),
            ("timeline.redefine", json!({"feature": "A", "command": "solid.box", "parmas": {}})),
        ] {
            let e = s.execute(id, &p).unwrap_err().to_string();
            assert!(e.contains("unknown key"), "{id}: {e}");
            assert_eq!(s.doc.to_json(), before, "{id}");
        }
        let r = s.execute("timeline.group", &json!({"name": "F", "features": ["A", "B"]})).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(r["name"], "F", "{r}");
    }
}
