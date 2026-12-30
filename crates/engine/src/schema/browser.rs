//! Contracts and result types for the commands in `cmd/browser.rs`.

use std::borrow::Cow;

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Value, json};

use solidcraft_doc::BrowserEntry;
use solidcraft_doc::annotations::PmiRef;
use solidcraft_doc::ids::ObjectId;

use super::canvas::CanvasPlane;
use super::check::{located, whole};
use super::types::{CameraParam, FeatureCommon, LengthExpr, feature_common, present};
use crate::browser_find::{Kind, MAX_PATTERN_CHARS, Pattern, Search};
use crate::view_pmi::{KeptPmi, PmiPick};

/// Repair a part the modelling kernel refuses, or an open part that should be a solid: faces
/// SMLib refuses on their own are rebuilt on their own surfaces (geometry unchanged), free edges
/// that pair up within `gap` are sewn (each sewn edge carries its own gap as its tolerance; the
/// body's and the other edges' stay), and with `patch_holes` the loops of free edges left (missing
/// faces) are patched and sewn in. One undoable feature; refused, with why, when nothing applies.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct RepairParams {
    /// The part (body name).
    pub body: String,
    /// The widest gap between two free edges that is sewn, more than 0 and at most 1 mm.
    /// Default: 0.2 mm.
    #[serde(default)]
    pub gap: Option<LengthExpr>,
    /// Patch each loop of free edges no pair explains (a missing face) and sew the patch in: the
    /// plane of the faces around it where they are all that plane, else a patch tangent to them
    /// (G1). Default: false (the reply offers the patches).
    #[serde(default)]
    pub patch_holes: Option<bool>,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: FeatureCommon,
}

/// A face rebuilt on its own surface, or one SMLib still refuses.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RepairFace {
    /// The face's index in the part's face order before the repair (from 0).
    pub face: usize,
    /// Its surface: plane, cylinder, cone, sphere, torus or freeform.
    pub surface: String,
    /// What SMLib said about it.
    pub why: String,
}

/// Two free edges sewn into one.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RepairSewn {
    /// The faces on either side, by index before the repair.
    pub faces: [usize; 2],
    /// The widest distance between the two edges, mm.
    pub gap: f64,
    /// A point halfway along the gap, [x, y, z].
    pub at: [f64; 3],
}

/// A loop of free edges no pair explains: a missing face.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RepairHole {
    /// The faces around it, by index before the repair.
    pub faces: Vec<usize>,
    /// g0 (a patch in the plane of the faces around it) or g1 (tangent to curved neighbours).
    pub continuity: String,
    /// The patch was made and sewn in.
    pub patched: bool,
    /// Why it was not, when `patch_holes` asked for it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    /// The Patch that fills it: `{command: "surface.patch", params}`.
    pub patch: Value,
}

/// What the repair did, face by face.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RepairDone {
    pub rebuilt: Vec<RepairFace>,
    /// Faces SMLib refuses that could not be rebuilt (the part may still be taken as a whole).
    pub refused: Vec<RepairFace>,
    pub sewn: Vec<RepairSewn>,
    pub holes: Vec<RepairHole>,
    /// Faces before and after.
    pub faces: [usize; 2],
    /// The largest edge tolerance before and after, mm.
    pub largest_edge_tolerance: [f64; 2],
    /// The part is a closed solid now.
    pub closed: bool,
    /// The modelling kernel takes the part now.
    pub modelling: bool,
    /// Its volume, mm³, when it is a closed solid.
    pub volume: Option<f64>,
    /// The tolerance-scale defects SMLib's check fails that were healed first (edges shorter
    /// than their tolerance, sliver faces between coincident edges, curve pieces of no length),
    /// in a line; face indices in the rest of the report are the healed part's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub healed: Option<String>,
    /// Bad edge/surface, vertex/edge, and vertex/face gaps (`SmBrep::Test #0–#4`) certified and
    /// repaired within `gap`, in a line.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gap_repaired: Option<String>,
    /// B-spline curve cusps and spurious UV trim curvature failures (`SmBSplineCurve::Test #13`
    /// and `#14`) healed without raising tolerances, in a line.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cusp_healed: Option<String>,
    /// Periodic-surface seam defects (`SmFace::Test #36`, `#29`, `#31`, `SmVertexuse::Test #5`)
    /// healed without growing tolerances, in a line.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seam_healed: Option<String>,
    /// Face loops that ran the wrong way or enclosed no area (`SmTrimmingTools::Test #3`, `#4`)
    /// fixed without moving geometry, in a line.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub loop_healed: Option<String>,
    /// That heal failed inside the kernel, and why: the repair went on from the part as it was.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub heal_failed: Option<String>,
    /// The part was a closed solid inside out (negative volume) and its faces were turned over.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub reoriented: bool,
}

/// What `body.repair` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RepairResult {
    /// The new feature's id.
    pub feature: u64,
    /// The new feature's name.
    pub name: String,
    /// Every body after the feature.
    pub bodies: Vec<String>,
    /// The bodies the feature made.
    pub created_bodies: Vec<String>,
    /// Bodies that were there before and now have other geometry.
    pub changed_bodies: Vec<String>,
    /// Bodies that are gone.
    pub removed_bodies: Vec<String>,
    /// A warning from the evaluation (a hole left open, refused faces, or remaining SMLib check failures), or `null`.
    pub warning: Option<String>,
    /// How long the feature took to evaluate, in milliseconds.
    pub ms: Option<f64>,
    pub repair: RepairDone,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// Remove a body's history (#18698): the features that built only this body go, and a base
/// feature holds its B-rep as it is. Features that also build other bodies stay. One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct RemoveHistoryParams {
    /// The body (its name).
    pub body: String,
}

/// A feature that worked before Remove History and fails after it, with why.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RemoveHistoryBroken {
    /// The feature's name.
    pub feature: String,
    /// Why it fails now.
    pub error: String,
}

/// What `body.remove_history` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RemoveHistoryResult {
    /// The base feature's id.
    pub feature: u64,
    /// The base feature's name.
    pub name: String,
    /// The features that went: those that built only this body, and the sketches only they used.
    pub removed: Vec<String>,
    /// Features that built this body and stay, because they also build or change other bodies.
    pub kept: Vec<String>,
    /// The Remove feature added before the base when kept features still build the body.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remove: Option<String>,
    /// The body's faces after (the same as before).
    pub faces: usize,
    /// The body's edges after (the same as before).
    pub edges: usize,
    /// The body's vertices after (the same as before).
    pub vertices: usize,
    /// The body's volume before, in mm³.
    pub volume_before: f64,
    /// The body's volume after, in mm³ (the same as before, within the kernel's accuracy).
    pub volume_after: f64,
    /// Features that worked before and now fail: a reference the base feature's faces do not keep.
    pub broken: Vec<RemoveHistoryBroken>,
    /// References to the body's faces (sketch attachments, face appearances, print faces) that
    /// could not move to the base feature's faces, each with why.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// The units a design can show lengths in.
pub const DESIGN_UNITS: [&str; 5] = ["mm", "cm", "m", "in", "ft"];

/// One of [`DESIGN_UNITS`], with `document.units`' message for anything else.
#[derive(Clone, Debug, PartialEq)]
pub struct DesignUnits(pub String);

impl DesignUnits {
    /// Why `value` is not one of the design units, after the key's name: what it is when it is not
    /// text, or the text itself (cut short) when it is not a unit. The handler and the contract
    /// check both say this.
    pub fn refusal(value: &Value) -> String {
        let names = DESIGN_UNITS.join(", ");
        match value {
            Value::String(u) => format!("must be one of {names} (not `{}`)", u.chars().take(40).collect::<String>()),
            other => {
                let kind = match other {
                    Value::Null => "null",
                    Value::Bool(_) => "a true or false value",
                    Value::Number(_) => "a number",
                    Value::Array(_) => "a list",
                    _ => "an object",
                };
                format!("must be text, one of {names} (it is {kind})")
            }
        }
    }
}

impl<'de> Deserialize<'de> for DesignUnits {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match Value::deserialize(d)? {
            Value::String(u) if DESIGN_UNITS.contains(&u.as_str()) => Ok(DesignUnits(u)),
            other => Err(D::Error::custom(Self::refusal(&other))),
        }
    }
}

impl JsonSchema for DesignUnits {
    fn schema_name() -> Cow<'static, str> {
        "DesignUnits".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({"description": "The units the design shows lengths in.", "type": "string", "enum": DESIGN_UNITS})
    }
}

/// Change the units the design shows lengths in, and reads a bare number in. Values keep their
/// meaning: a unit-less parameter holding a bare number that lengths read is written with the
/// old unit (`10` becomes `10 mm`) when that keeps those lengths where they were. One undo
/// step; the same units again changes nothing.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct DocumentUnitsParams {
    /// The design's new units: mm, cm, m, in or ft.
    pub units: DesignUnits,
}

/// What `document.units` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct DocumentUnitsResult {
    /// The design's units now.
    pub units: String,
    /// The unit-less parameters now written with the old unit, so the lengths that read them
    /// stay where they were. Empty when nothing needed it, or the units didn't change.
    pub kept: Vec<String>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// Turn "Certify geometry" on or off for the design (Document Settings). On, the design's
/// blends, corner patches and offset sheets are built with their bounds proved; off (the default
/// for new designs) they are built by sampling their exact definitions, several times faster,
/// and the blend faces so built are written to exports as built and proved only when a check
/// asks for the proof (`diagnostics.validation` with `prove`); with the setting on, an exact
/// export (STEP) also proves any unchecked face first. The design is evaluated again under the
/// new setting. One undo step; the same setting again
/// changes nothing.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct DocumentCertifyGeometryParams {
    /// Whether the design proves its geometry's bounds.
    pub on: bool,
}

/// What `document.certify_geometry` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct DocumentCertifyGeometryResult {
    /// The design's setting now.
    pub on: bool,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

// ---- Browser folders and Rename Body (#12276) ----
//
// The handlers read their parameters from the raw JSON, so each key here reads as its handler
// reads it and fails with the handler's message. Whether a group, component, placement, joint,
// feature or body exists stays the handler's to check, and so do the keys that exclude one
// another. A key the handler reads only as text, a number or a flag, and otherwise takes as
// absent, is a plain optional field: the contract is the stricter of the two. A key the type
// has optional but the handler can't do without is required in the schema (`require`), so that
// the handler's own message, not "is required", is what a call that leaves it out gets.

/// The most keys, entries or paths a browser list may name, as the handlers cap them.
const MAX_LIST: usize = 10_000;
/// The longest item key, in characters (as JSON Schema's `maxLength` counts), so that a body
/// of any name the rename commands take can be named by its key.
const MAX_KEY_CHARS: usize = 256;
/// The longest key of `browser.visibility`'s `items`, in characters: a body in a later placement
/// is named `<body> (<labels joined with />)`, a body name plus up to `MAX_PATH` occurrence names
/// of `MAX_NAME_CHARS` each (with their `:n` and `/`), so the world name passes 256 (#32032).
const MAX_ITEM_CHARS: usize = 10_000;
/// The deepest placement path, in occurrence ids.
const MAX_PATH: usize = 64;
/// The longest name `browser.group`, `view.save`, `browser.rename_group`, `view.rename` and
/// `body.rename` take, in characters.
const MAX_NAME_CHARS: usize = 128;

/// The folders the browser lists items in, which a group, move or order is in (`components`: the placed sub-components).
const GROUP_FOLDERS: [&str; 6] = ["bodies", "sketches", "construction", "welds", "weld_symbols", "components"];
/// The folders `browser.visibility` takes whole.
const VISIBILITY_FOLDERS: [&str; 7] = ["bodies", "sketches", "construction", "origin", "joints", "routes", "all"];

/// Adds each of `keys` to the schema's `required` list.
fn require(schema: &mut Schema, keys: &[&str]) {
    let mut required: Vec<Value> = schema.get("required").and_then(Value::as_array).cloned().unwrap_or_default();
    for key in keys {
        if !required.iter().any(|k| k == key) {
            required.push((*key).into());
        }
    }
    schema.insert("required".into(), Value::Array(required));
}

fn group_required(schema: &mut Schema) {
    require(schema, &["group"]);
}

fn group_and_name_required(schema: &mut Schema) {
    require(schema, &["group", "name"]);
}

/// `body.rename`: `name`, and one body or a list of them (#12341).
fn body_or_bodies_and_name_required(schema: &mut Schema) {
    require(schema, &["name"]);
    schema.insert("anyOf".into(), json!([{"required": ["body"]}, {"required": ["bodies"]}]));
}

fn folder_and_items_required(schema: &mut Schema) {
    require(schema, &["folder", "items"]);
}

fn folder_required(schema: &mut Schema) {
    require(schema, &["folder"]);
}

fn visible_required(schema: &mut Schema) {
    require(schema, &["visible"]);
}

/// A browser group's id, as `cmd/browser.rs` reads one: a non-negative whole number.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GroupId(pub u64);

impl<'de> Deserialize<'de> for GroupId {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Value::deserialize(d)?.as_u64().map(GroupId).ok_or_else(|| D::Error::custom("must be a group id"))
    }
}

impl JsonSchema for GroupId {
    fn schema_name() -> Cow<'static, str> {
        "GroupId".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({"description": "A browser group's id (see `browser.group`).", "type": "integer", "minimum": 0})
    }
}

/// `group` as `group_id` reads it: given, `null` included, a group id.
fn some_group<'de, D: Deserializer<'de>>(d: D) -> Result<Option<GroupId>, D::Error> {
    GroupId::deserialize(d).map(Some)
}

/// One of the browser folders a group, move or item list is in.
#[derive(Clone, Debug, PartialEq)]
pub struct BrowserFolder(pub String);

impl<'de> Deserialize<'de> for BrowserFolder {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match Value::deserialize(d)? {
            Value::String(f) if GROUP_FOLDERS.contains(&f.as_str()) => Ok(BrowserFolder(f)),
            _ => Err(D::Error::custom(whole("`folder` must be bodies, sketches, construction, welds, weld_symbols or components"))),
        }
    }
}

impl JsonSchema for BrowserFolder {
    fn schema_name() -> Cow<'static, str> {
        "BrowserFolder".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({"description": "A browser folder: bodies, sketches, construction, welds (the Welds folder), weld_symbols (the Annotations folder's weld symbols) or components (the placed sub-components).", "type": "string", "enum": GROUP_FOLDERS})
    }
}

/// `browser.order`'s folder: one of those.
#[derive(Clone, Debug, PartialEq)]
pub struct OrderFolder(pub String);

impl<'de> Deserialize<'de> for OrderFolder {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match Value::deserialize(d)? {
            Value::String(f) if GROUP_FOLDERS.contains(&f.as_str()) => Ok(OrderFolder(f)),
            _ => Err(D::Error::custom(whole("`folder` must be bodies, sketches, construction, welds, weld_symbols or components"))),
        }
    }
}

impl JsonSchema for OrderFolder {
    fn schema_name() -> Cow<'static, str> {
        "OrderFolder".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "A browser folder: bodies, sketches, construction, welds, weld_symbols or components.",
            "type": "string",
            "enum": GROUP_FOLDERS
        })
    }
}

/// A group's name as `browser.group` reads it: surrounding spaces are cut; nothing left means
/// the default name.
#[derive(Clone, Debug, PartialEq)]
pub struct GroupName(pub String);

impl<'de> Deserialize<'de> for GroupName {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match Value::deserialize(d)? {
            Value::String(n) if n.trim().chars().count() > MAX_NAME_CHARS => Err(D::Error::custom(whole("`name` is too long"))),
            Value::String(n) => Ok(GroupName(n)),
            _ => Err(D::Error::custom("must be text")),
        }
    }
}

impl JsonSchema for GroupName {
    fn schema_name() -> Cow<'static, str> {
        "GroupName".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({"description": "A name of at most 128 characters once surrounding spaces are cut.", "type": "string"})
    }
}

/// A name of 1 to 128 characters once surrounding spaces are cut, as `browser.rename_group`,
/// `view.rename` and `body.rename` read `name`.
#[derive(Clone, Debug, PartialEq)]
pub struct NewName(pub String);

impl<'de> Deserialize<'de> for NewName {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match Value::deserialize(d)? {
            Value::String(n) if !n.trim().is_empty() && n.trim().chars().count() <= MAX_NAME_CHARS => Ok(NewName(n)),
            _ => Err(D::Error::custom(whole("`name` must be 1…128 characters"))),
        }
    }
}

impl JsonSchema for NewName {
    fn schema_name() -> Cow<'static, str> {
        "NewName".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({"description": "Text of 1 to 128 characters once surrounding spaces are cut.", "type": "string"})
    }
}

/// `name` for the commands that can't do without it: given, `null` included, a [`NewName`].
fn some_new_name<'de, D: Deserializer<'de>>(d: D) -> Result<Option<NewName>, D::Error> {
    NewName::deserialize(d).map(Some)
}

/// The name of a body, as `body.rename` reads `body`.
#[derive(Clone, Debug, PartialEq)]
pub struct BodyName(pub String);

impl<'de> Deserialize<'de> for BodyName {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match Value::deserialize(d)? {
            Value::String(n) => Ok(BodyName(n)),
            _ => Err(D::Error::custom(whole("`body` must be a body name"))),
        }
    }
}

impl JsonSchema for BodyName {
    fn schema_name() -> Cow<'static, str> {
        "BodyName".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({"description": "A body's name. A placed copy's name (`KB (K:2)`) means the body it shows.", "type": "string"})
    }
}

fn some_body<'de, D: Deserializer<'de>>(d: D) -> Result<Option<BodyName>, D::Error> {
    BodyName::deserialize(d).map(Some)
}

/// The most bodies one `body.rename` call renames.
pub const MAX_RENAMED_BODIES: usize = 1000;

/// The bodies `body.rename` renames together, as it reads `bodies`: 1 to 1000 body names.
#[derive(Clone, Debug, PartialEq)]
pub struct BodyNames(pub Vec<String>);

impl<'de> Deserialize<'de> for BodyNames {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let bad = || D::Error::custom(whole(format!("`bodies` must be a list of 1 to {MAX_RENAMED_BODIES} body names")));
        match Value::deserialize(d)? {
            Value::Array(a) if !a.is_empty() && a.len() <= MAX_RENAMED_BODIES => a
                .into_iter()
                .map(|v| match v {
                    Value::String(n) => Ok(n),
                    _ => Err(bad()),
                })
                .collect::<Result<Vec<_>, _>>()
                .map(BodyNames),
            _ => Err(bad()),
        }
    }
}

impl JsonSchema for BodyNames {
    fn schema_name() -> Cow<'static, str> {
        "BodyNames".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "Body names, as `body` takes one. The first body gets `name`, the next ones `name (2)`, `name (3)` and so on; a numbered name another body already has is skipped.",
            "type": "array",
            "items": {"type": "string"},
            "minItems": 1,
            "maxItems": MAX_RENAMED_BODIES
        })
    }
}

fn some_bodies<'de, D: Deserializer<'de>>(d: D) -> Result<Option<BodyNames>, D::Error> {
    BodyNames::deserialize(d).map(Some)
}

/// What `entries` in `cmd/browser.rs` reads of a list of groups (numbers) and item keys
/// (strings): at most 10000, no key empty or over 256 characters. `key` names the parameter in the
/// messages.
fn browser_entries(value: Value, key: &str) -> Result<Vec<BrowserEntry>, String> {
    let list = match value {
        Value::Array(a) => a
            .into_iter()
            .map(|x| match x {
                Value::String(s) => Some(BrowserEntry::Item(s)),
                _ => x.as_u64().map(|id| BrowserEntry::Group(ObjectId::numbered(id))),
            })
            .collect::<Option<Vec<_>>>(),
        _ => None,
    };
    let list = list.ok_or_else(|| whole(format!("`{key}` must be a list of item keys (strings) and group ids (numbers)")))?;
    if list.len() > MAX_LIST || list.iter().any(|e| e.as_item().is_some_and(|k| k.is_empty() || k.chars().count() > MAX_KEY_CHARS)) {
        return Err(whole(format!("`{key}` has bad keys")));
    }
    Ok(list)
}

/// `browser.move`'s `items`: item keys and group ids, at least one.
#[derive(Clone, Debug, PartialEq)]
pub struct MovedEntries(pub Vec<BrowserEntry>);

impl<'de> Deserialize<'de> for MovedEntries {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let list = browser_entries(Value::deserialize(d)?, "items").map_err(D::Error::custom)?;
        if list.is_empty() { Err(D::Error::custom(whole("`items` must list item keys or group ids"))) } else { Ok(MovedEntries(list)) }
    }
}

/// `browser.order`'s `order`: item keys and top-level group ids, in display order; none clears
/// the folder's order.
#[derive(Clone, Debug, PartialEq)]
pub struct OrderEntries(pub Vec<BrowserEntry>);

impl<'de> Deserialize<'de> for OrderEntries {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        browser_entries(Value::deserialize(d)?, "order").map(OrderEntries).map_err(D::Error::custom)
    }
}

/// `browser.group`'s `items`: item keys, no group ids.
#[derive(Clone, Debug, PartialEq)]
pub struct GroupedItems(pub Vec<BrowserEntry>);

impl<'de> Deserialize<'de> for GroupedItems {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let list = browser_entries(Value::deserialize(d)?, "items").map_err(D::Error::custom)?;
        if list.iter().any(|e| e.as_item().is_none()) {
            Err(D::Error::custom(whole("`items` are item keys: move groups with browser.move")))
        } else {
            Ok(GroupedItems(list))
        }
    }
}

fn entries_schema(description: &str, group_ids: bool, min_items: u32) -> Schema {
    let item = json!({"type": "string", "minLength": 1, "maxLength": MAX_KEY_CHARS});
    let entry = if group_ids { json!({"anyOf": [item, {"type": "integer", "minimum": 0}]}) } else { item };
    json_schema!({"description": description, "type": "array", "items": entry, "minItems": min_items, "maxItems": MAX_LIST})
}

impl JsonSchema for MovedEntries {
    fn schema_name() -> Cow<'static, str> {
        "MovedEntries".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        entries_schema("Item keys (strings) and group ids (numbers); a number is always a group.", true, 1)
    }
}

impl JsonSchema for OrderEntries {
    fn schema_name() -> Cow<'static, str> {
        "OrderEntries".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        entries_schema("Item keys (strings) and top-level group ids (numbers); a number is always a group.", true, 0)
    }
}

impl JsonSchema for GroupedItems {
    fn schema_name() -> Cow<'static, str> {
        "GroupedItems".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        entries_schema("Item keys (strings).", false, 0)
    }
}

/// Where `browser.move` puts items: before an item key or a group id.
#[derive(Clone, Debug, PartialEq)]
pub struct BeforeEntry(pub BrowserEntry);

impl<'de> Deserialize<'de> for BeforeEntry {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match Value::deserialize(d)? {
            Value::String(k) => Ok(BeforeEntry(BrowserEntry::Item(k))),
            v => v
                .as_u64()
                .map(|id| BeforeEntry(BrowserEntry::Group(ObjectId::numbered(id))))
                .ok_or_else(|| D::Error::custom("must be an item key or a group id")),
        }
    }
}

impl JsonSchema for BeforeEntry {
    fn schema_name() -> Cow<'static, str> {
        "BeforeEntry".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({"description": "An item key (text) or a group id (a number).", "anyOf": [{"type": "string"}, {"type": "integer", "minimum": 0}]})
    }
}

/// An item key or a group id in a reply.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum EntryKey {
    /// A group, by id.
    Group(u64),
    /// An item, by key.
    Item(String),
}

/// Make a group in a Browser folder, of the items given or empty. One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct BrowserGroupParams {
    /// The folder: bodies, sketches, construction, welds, weld_symbols or components. Needed unless `parent` gives it.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "BrowserFolder")]
    pub folder: Option<BrowserFolder>,
    /// The component whose folder it is. Default: 0, the design.
    #[serde(default)]
    pub component: Option<u64>,
    /// The group the new one nests in, which gives it its component and folder (at most 8
    /// levels).
    #[serde(default)]
    pub parent: Option<GroupId>,
    /// The group's name, at most 128 characters. Default: "Group" and the next number in the folder.
    #[serde(default)]
    pub name: Option<GroupName>,
    /// The items to put in it, by key; they leave the other groups they were in.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "GroupedItems")]
    pub items: Option<GroupedItems>,
}

/// What `browser.group` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct BrowserGroupMade {
    /// The new group's id.
    #[schemars(with = "u64")]
    pub group: ObjectId,
    pub name: String,
    /// The group it is in, or `null` at the folder's top level.
    #[schemars(with = "Option<u64>")]
    pub parent: Option<ObjectId>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// Remove a group: its items and child groups go up to the group that holds it, or the folder,
/// in the place the group had. One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = group_required)]
pub struct BrowserUngroupParams {
    // Required in the schema (`group_required`), optional in the type: left out, the handler
    // refuses it with its own message.
    #[serde(default, deserialize_with = "some_group", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "GroupId")]
    pub group: Option<GroupId>,
}

/// What `browser.ungroup` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct BrowserUngrouped {
    /// The group that is gone.
    #[schemars(with = "u64")]
    pub group: ObjectId,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// Rename a Browser group. One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = group_and_name_required)]
pub struct BrowserRenameGroupParams {
    #[serde(default, deserialize_with = "some_group", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "GroupId")]
    pub group: Option<GroupId>,
    /// The new name, 1 to 128 characters once surrounding spaces are cut.
    #[serde(default, deserialize_with = "some_new_name", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "NewName")]
    pub name: Option<NewName>,
}

/// What `browser.rename_group` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct BrowserGroupRenamed {
    #[schemars(with = "u64")]
    pub group: ObjectId,
    /// The name now, without surrounding spaces.
    pub name: String,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// Move items and groups in a Browser folder: into a group or to the folder's top level, before
/// an item or group or at the end. A group can't go into itself or past 8 levels. One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = folder_and_items_required)]
pub struct BrowserMoveParams {
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "BrowserFolder")]
    pub folder: Option<BrowserFolder>,
    /// The component whose folder it is. Default: 0, the design.
    #[serde(default)]
    pub component: Option<u64>,
    /// What to move: item keys (strings) and group ids (numbers), at least one.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "MovedEntries")]
    pub items: Option<MovedEntries>,
    /// The group to move them into. Default: the folder's top level.
    #[serde(default)]
    pub group: Option<GroupId>,
    /// Put them before this item key or group id, in the list they go into. Default: the end.
    #[serde(default)]
    pub before: Option<BeforeEntry>,
}

/// What `browser.move` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct BrowserMoved {
    /// What was moved, as given.
    #[schemars(with = "Vec<EntryKey>")]
    pub items: Vec<BrowserEntry>,
    /// The group they went into, or `null` for the folder's top level.
    #[schemars(with = "Option<u64>")]
    pub group: Option<ObjectId>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// Set the display order of a Browser folder. An item that sits in a group belongs to the
/// group's list only. One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = folder_required)]
pub struct BrowserOrderParams {
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "OrderFolder")]
    pub folder: Option<OrderFolder>,
    /// The component whose folder it is. Default: 0, the design.
    #[serde(default)]
    pub component: Option<u64>,
    /// The display order: item keys (strings) and top-level group ids (numbers); for
    /// `components`, the ids of the components placed in it. Empty or left out: the folder goes
    /// back to its default order.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "OrderEntries")]
    pub order: Option<OrderEntries>,
}

/// What `browser.order` returns: nothing but the warnings.
#[derive(Debug, Serialize, JsonSchema)]
pub struct BrowserOrdered {
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// A list of item keys (strings or numbers), as `keys` in `cmd/browser.rs` checks one: at most
/// 10000, no key empty or over `max_chars` characters (256 for `features`, 10000 for `items`). `features` reads a number as text; `items` reads it
/// as an id and text as a name first (`item_keys` there).
fn item_keys(value: Value, key: &str, max_chars: usize) -> Result<Vec<Value>, String> {
    let list = match value {
        Value::Array(a) if a.iter().all(|x| x.is_string() || x.as_u64().is_some()) => a,
        _ => return Err(whole(format!("`{key}` must be a list of item keys"))),
    };
    let bad_key = |x: &Value| x.as_str().is_some_and(|k| k.is_empty() || k.chars().count() > max_chars);
    if list.len() > MAX_LIST || list.iter().any(bad_key) { Err(whole(format!("`{key}` has bad keys"))) } else { Ok(list) }
}

/// `browser.visibility`'s `items`: sketches, bodies, construction items, joints or origin items.
#[derive(Clone, Debug, PartialEq)]
pub struct ShownItems(pub Vec<Value>);

impl<'de> Deserialize<'de> for ShownItems {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        item_keys(Value::deserialize(d)?, "items", MAX_ITEM_CHARS).map(ShownItems).map_err(D::Error::custom)
    }
}

/// `browser.visibility`'s `features`: feature ids or names.
#[derive(Clone, Debug, PartialEq)]
pub struct ShownFeatures(pub Vec<Value>);

impl<'de> Deserialize<'de> for ShownFeatures {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        item_keys(Value::deserialize(d)?, "features", MAX_KEY_CHARS).map(ShownFeatures).map_err(D::Error::custom)
    }
}

fn keys_schema(description: &str, max_chars: usize) -> Schema {
    json_schema!({
        "description": description,
        "type": "array",
        "items": {"anyOf": [{"type": "string", "minLength": 1, "maxLength": max_chars}, {"type": "integer", "minimum": 0}]},
        "maxItems": MAX_LIST
    })
}

impl JsonSchema for ShownItems {
    fn schema_name() -> Cow<'static, str> {
        "ShownItems".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        keys_schema(
            "Sketches (id as a number, or name), bodies, construction items, joints, named joint origins or origin items (O, X, Y, Z, XY, XZ, YZ), by name. Text is a name first: a body named 1 is that body; text that names nothing is read as an id.",
            MAX_ITEM_CHARS,
        )
    }
}

impl JsonSchema for ShownFeatures {
    fn schema_name() -> Cow<'static, str> {
        "ShownFeatures".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        keys_schema("Feature ids or names.", MAX_KEY_CHARS)
    }
}

/// `browser.visibility` accepts up to 10000 joints and named joint origins.
#[derive(Clone, Debug, PartialEq)]
pub struct ShownJoints(pub Vec<Value>);

impl ShownJoints {
    /// An explicit origin target works even when a joint or body has the same name.
    pub(crate) fn origin(value: &Value) -> Option<&str> {
        let map = value.as_object().filter(|map| map.len() == 1)?;
        map.get("origin")?.as_str().filter(|name| !name.is_empty())
    }
}

impl<'de> Deserialize<'de> for ShownJoints {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let list = match Value::deserialize(d)? {
            Value::Array(a) if !a.is_empty() && a.len() <= MAX_LIST => a,
            _ => return Err(D::Error::custom(whole("`joints` must list 1..10000 joints or joint origins"))),
        };
        if list.iter().all(|j| j.is_number() || j.is_string() || Self::origin(j).is_some()) {
            Ok(ShownJoints(list))
        } else {
            Err(D::Error::custom(whole("give a joint id or name, or a named joint origin as {origin: name}")))
        }
    }
}

/// `browser.visibility`'s `routes`: 1 to 10000 cable route ids or names.
#[derive(Clone, Debug, PartialEq)]
pub struct ShownRoutes(pub Vec<Value>);

impl<'de> Deserialize<'de> for ShownRoutes {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let list = match Value::deserialize(d)? {
            Value::Array(a) if !a.is_empty() && a.len() <= MAX_LIST => a,
            _ => return Err(D::Error::custom(whole("`routes` must list 1..10000 cable route ids or names"))),
        };
        if list.iter().all(|r| r.is_number() || r.is_string()) {
            Ok(ShownRoutes(list))
        } else {
            Err(D::Error::custom(whole("`route` must be an id or a name")))
        }
    }
}

impl JsonSchema for ShownRoutes {
    fn schema_name() -> Cow<'static, str> {
        "ShownRoutes".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "Cable route ids (numbers) or names.",
            "type": "array",
            "items": {"type": ["number", "string"]},
            "minItems": 1,
            "maxItems": MAX_LIST
        })
    }
}

impl JsonSchema for ShownJoints {
    fn schema_name() -> Cow<'static, str> {
        "ShownJoints".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "Joint ids or names, or named joint origins. A joint takes precedence over an origin of the same name.",
            "type": "array",
            "items": {"oneOf": [
                {"type": ["number", "string"]},
                {"type": "object", "required": ["origin"], "properties": {"origin": {"type": "string", "minLength": 1}}, "additionalProperties": false}
            ]},
            "minItems": 1,
            "maxItems": MAX_LIST
        })
    }
}

/// A placement's path, occurrence ids from the outermost down, as the handlers read one: `min`
/// to 64 whole numbers.
fn occurrence_ids(value: &Value, min: usize) -> Option<Vec<u64>> {
    value.as_array().filter(|a| a.len() >= min && a.len() <= MAX_PATH).and_then(|a| a.iter().map(Value::as_u64).collect::<Option<Vec<_>>>())
}

fn path_schema(description: &str, min_items: u32) -> Schema {
    json_schema!({"description": description, "type": "array", "items": {"type": "integer", "minimum": 0}, "minItems": min_items, "maxItems": MAX_PATH})
}

/// The path of one placement for `browser.visibility`'s `path`: at most 64 occurrence ids.
#[derive(Clone, Debug, PartialEq)]
pub struct PlacementPath(pub Vec<u64>);

impl<'de> Deserialize<'de> for PlacementPath {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        occurrence_ids(&Value::deserialize(d)?, 0)
            .map(PlacementPath)
            .ok_or_else(|| D::Error::custom(whole("`path` must list at most 64 occurrence ids")))
    }
}

impl JsonSchema for PlacementPath {
    fn schema_name() -> Cow<'static, str> {
        "PlacementPath".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        path_schema("A placement, by the occurrence ids from the design down.", 0)
    }
}

/// `browser.expand_all`, `browser.expand_visible`, and `browser.collapse_all`'s `path`: 1 to 64 occurrence ids.
#[derive(Clone, Debug, PartialEq)]
pub struct FoldPath(pub Vec<u64>);

impl<'de> Deserialize<'de> for FoldPath {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        occurrence_ids(&Value::deserialize(d)?, 1).map(FoldPath).ok_or_else(|| D::Error::custom(whole("`path` must list 1..64 occurrence ids")))
    }
}

impl JsonSchema for FoldPath {
    fn schema_name() -> Cow<'static, str> {
        "FoldPath".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        path_schema("A placement, by the occurrence ids from the design down.", 1)
    }
}

/// `browser.visibility`'s `paths`: one to 10000 placements, each 1 to 64 occurrence ids.
#[derive(Clone, Debug, PartialEq)]
pub struct PlacementPaths(pub Vec<Vec<u64>>);

impl<'de> Deserialize<'de> for PlacementPaths {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let list = match Value::deserialize(d)? {
            Value::Array(a) if !a.is_empty() && a.len() <= MAX_LIST => a,
            _ => return Err(D::Error::custom(whole("paths must list 1..10000 occurrence paths"))),
        };
        list.iter()
            .map(|p| occurrence_ids(p, 1))
            .collect::<Option<Vec<_>>>()
            .map(PlacementPaths)
            .ok_or_else(|| D::Error::custom(whole("each path must list 1..64 occurrence ids")))
    }
}

impl JsonSchema for PlacementPaths {
    fn schema_name() -> Cow<'static, str> {
        "PlacementPaths".into()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "Placements, each by the occurrence ids from the design down; each with its descendants.",
            "type": "array",
            "items": generator.subschema_for::<FoldPath>(),
            "minItems": 1,
            "maxItems": MAX_LIST
        })
    }
}

/// A browser folder or group key, as `tree_folder_key` reads one.
#[derive(Clone, Debug, PartialEq)]
pub struct TreeFolderKeys(pub Vec<String>);

impl<'de> Deserialize<'de> for TreeFolderKeys {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let list = match Value::deserialize(d)? {
            Value::Array(a) if !a.is_empty() && a.len() <= MAX_LIST => a,
            _ => return Err(D::Error::custom(whole("`tree_folders` must list 1..10000 browser folder or group keys"))),
        };
        list.into_iter()
            .map(|k| match k {
                Value::String(k) if crate::cmd::browser::tree_folder_key(&k) => Some(k),
                _ => None,
            })
            .collect::<Option<Vec<_>>>()
            .map(TreeFolderKeys)
            .ok_or_else(|| {
                D::Error::custom(whole("a browser folder or group key is `<c0 | o:ids>/<folder | g<group id>>`, such as `c0/bodies` or `o:4/g7`"))
            })
    }
}

impl JsonSchema for TreeFolderKeys {
    fn schema_name() -> Cow<'static, str> {
        "TreeFolderKeys".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "Browser folder or group keys: `c0` (the design) or `o:` and the placement's occurrence ids joined by `/`, then `/bodies`, `/sketches`, `/construction`, `/joints`, `/routes`, `/canvases`, `/point_clouds` or `/g` and a group id. Or `c`, a component's id and `/annotations`; one kind in it, `/annotations/datums`, `/frames`, `/dimensions`, `/notes` or `/welds`; or one item of a kind, `/annotations/datums/<id>`, `/frames/<id>`, `/welds/<id>` or `/dimensions/<annotation plane id>/<dimension id>`.",
            "type": "array",
            "items": {"type": "string", "maxLength": 2048},
            "minItems": 1,
            "maxItems": MAX_LIST
        })
    }
}

/// A folder `browser.visibility` shows or hides whole.
#[derive(Clone, Debug, PartialEq)]
pub struct VisibilityFolder(pub String);

impl<'de> Deserialize<'de> for VisibilityFolder {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match Value::deserialize(d)? {
            Value::String(f) if VISIBILITY_FOLDERS.contains(&f.as_str()) => Ok(VisibilityFolder(f)),
            Value::String(f) => {
                Err(D::Error::custom(whole(format!("unknown folder `{f}` (bodies, sketches, construction, origin, joints, routes, all)"))))
            }
            _ => Err(D::Error::custom("must be bodies, sketches, construction, origin, joints, routes or all")),
        }
    }
}

impl JsonSchema for VisibilityFolder {
    fn schema_name() -> Cow<'static, str> {
        "VisibilityFolder".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({"description": "A folder, whole: bodies, sketches, construction, origin, joints, routes (cable routes) or all.", "type": "string", "enum": VISIBILITY_FOLDERS})
    }
}

/// `visible`: true or false.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Visible(pub bool);

impl<'de> Deserialize<'de> for Visible {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match Value::deserialize(d)? {
            Value::Bool(b) => Ok(Visible(b)),
            _ => Err(D::Error::custom(whole("`visible` must be true or false"))),
        }
    }
}

impl JsonSchema for Visible {
    fn schema_name() -> Cow<'static, str> {
        "Visible".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({"description": "true to show, false to hide.", "type": "boolean"})
    }
}

fn some_visible<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Visible>, D::Error> {
    Visible::deserialize(d).map(Some)
}

/// `browser.isolate`: no parameters isolates the selection; `clear: true` ends the Isolate in
/// effect instead, as the viewport's status pill does (#8120).
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct BrowserIsolateParams {
    /// End the Isolate in effect, as `browser.unisolate` does.
    #[serde(default)]
    pub clear: Option<bool>,
}

/// `browser.swap_visibility`: the app's Origin preference, for a design that keeps no Origin
/// choice of its own.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct BrowserSwapParams {
    /// Whether the design's Origin folder shows while the design keeps no choice of its own
    /// (the app's Origin preference); default true.
    #[serde(default)]
    pub origin_shown: Option<bool>,
}

/// `browser.toggle_planes`, `browser.toggle_reference` and `browser.unisolate` take no
/// parameters: an empty object.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct BrowserToggleParams {}

/// Show or hide what is in the Browser: name one kind of target (`items`, `joints`, `routes`,
/// `features`, `folder`, `tree_folders` or `paths`). Saved with the design and undone like any other
/// change; the camera is not. With `isolate`, everything else is hidden; `unisolate` undoes that.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = visible_required)]
pub struct BrowserVisibilityParams {
    // Required in the schema (`visible_required`), optional in the type, as `group` above.
    #[serde(default, deserialize_with = "some_visible", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Visible")]
    pub visible: Option<Visible>,
    /// Sketches, bodies, construction items, joints, joint origins or origin items, by key. With `isolate` and
    /// `visible: true`: the bodies to keep.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "ShownItems")]
    pub items: Option<ShownItems>,
    /// Joint glyphs by id or name, and joint origin triads by name. Use `{origin: name}` to select an origin explicitly.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "ShownJoints")]
    pub joints: Option<ShownJoints>,
    /// Saved cable routes, by id or name: their centrelines (their Cable bodies stay).
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "ShownRoutes")]
    pub routes: Option<ShownRoutes>,
    /// Features, by id or name: the bodies they made. Sketches go in `items`.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "ShownFeatures")]
    pub features: Option<ShownFeatures>,
    /// With `features`: only the bodies of this placement, which must be one of the features'
    /// component.
    #[serde(default)]
    pub path: Option<PlacementPath>,
    /// All of a kind: bodies, sketches, construction, origin, joints, routes or all. Showing also shows
    /// the browser folders and groups that hold it, and `all` takes in the occurrence hides.
    #[serde(default)]
    pub folder: Option<VisibilityFolder>,
    /// The folders or groups themselves, by tree key; their items keep their own state.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "TreeFolderKeys")]
    pub tree_folders: Option<TreeFolderKeys>,
    /// With `tree_folders` of groups, Bodies folders, Sketches folders, the Canvases folder or one
    /// kind of PMI only: also the groups inside them and every item in them, in one step.
    /// Default: false.
    #[serde(default)]
    pub contents: Option<bool>,
    /// Exact placements and their descendants, each by its occurrence ids.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "PlacementPaths")]
    pub paths: Option<PlacementPaths>,
    /// With `paths`, or `items` of bodies, and `visible: true`: show only those and hide
    /// everything else, other placements as placements. Default: false.
    #[serde(default)]
    pub isolate: Option<bool>,
    /// With `visible: true` and no target: put back what the Isolates since the last Unisolate
    /// hid, leaving changes made since alone; with none in effect, show every body and placement
    /// (as `folder: bodies`), leaving sketches, construction items and joints as they are.
    /// Default: false.
    #[serde(default)]
    pub unisolate: Option<bool>,
}

/// What the browser hides and shows, as the design saves it.
#[derive(Debug, Serialize, JsonSchema)]
pub struct VisibilityState {
    /// Bodies hidden, by name.
    pub hidden_bodies: Vec<String>,
    /// Placements hidden with all their descendants, by occurrence path.
    pub hidden_occurrences: Vec<Vec<u64>>,
    /// Origin items and construction geometry hidden, by name.
    pub hidden_origin: Vec<String>,
    /// Sketches hidden, by feature id.
    pub hidden_sketches: Vec<u64>,
    /// Occurrence paths where a copy of an otherwise shown sketch is hidden, by feature id.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub hidden_sketch_copies: std::collections::BTreeMap<u64, std::collections::BTreeSet<Vec<u64>>>,
    /// Finished sketches shown although a feature uses them, by feature id.
    pub shown_sketches: Vec<u64>,
    /// Joints whose glyphs are hidden, by id. Present when there are any.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hidden_joints: Vec<u64>,
    /// Welds whose symbols are hidden, by graphic id. Present when there are any.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hidden_weld_symbols: Vec<u64>,
    /// Joint origins whose triads are hidden, by name. Present when there are any.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hidden_joint_origins: Vec<String>,
    /// Cable routes whose centrelines are hidden, by id. Present when there are any.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hidden_routes: Vec<u64>,
    /// Whether the Origin folder is hidden. Present when set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin_hidden: Option<bool>,
    /// Component Origin folders explicitly shown, by occurrence path. Present when there are any.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shown_component_origins: Vec<Vec<u64>>,
    /// Sketches whose closed profiles are not shaded, by feature id. Present when there are any.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hidden_profiles: Vec<u64>,
    /// Sketches whose dimensions are shown, by feature id. Present when there are any.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shown_dimensions: Vec<u64>,
    /// Bodies locked in the browser, by name. Present when there are any.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub locked_bodies: Vec<String>,
    /// Browser folders and groups hidden themselves, by tree key. Present when there are any.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hidden_folders: Vec<String>,
    /// Placements turned off with Enable/Disable, by occurrence path. Present when there are any.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub disabled_occurrences: Vec<Vec<u64>>,
    /// The bodies and placements drawn below 100% opacity (`browser.opacity`). Present when there
    /// are any.
    #[serde(default, skip_serializing_if = "OpacityState::is_empty")]
    pub opacity: OpacityState,
}

/// How opaque bodies and placements are drawn in the modelling view, where below 100%.
#[derive(Debug, Default, Serialize, JsonSchema)]
pub struct OpacityState {
    /// Bodies by name: percent, 0 to 99. Present when there are any.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub bodies: std::collections::BTreeMap<String, u8>,
    /// Placements, each with everything in it. Present when there are any.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub placements: Vec<PlacementOpacityState>,
}

/// One placement drawn below 100% opacity.
#[derive(Debug, Serialize, JsonSchema)]
pub struct PlacementOpacityState {
    /// Its occurrence path.
    pub path: Vec<u64>,
    /// Percent, 0 to 99.
    pub percent: u8,
}

impl OpacityState {
    fn is_empty(&self) -> bool {
        self.bodies.is_empty() && self.placements.is_empty()
    }
}

impl From<&solidcraft_doc::display_opacity::DisplayOpacity> for OpacityState {
    fn from(o: &solidcraft_doc::display_opacity::DisplayOpacity) -> Self {
        OpacityState {
            bodies: o.bodies().clone(),
            placements: o.placements().map(|p| PlacementOpacityState { path: p.path, percent: p.percent }).collect(),
        }
    }
}

impl From<&solidcraft_doc::Visibility> for VisibilityState {
    fn from(v: &solidcraft_doc::Visibility) -> Self {
        VisibilityState {
            hidden_bodies: v.hidden_bodies.clone(),
            hidden_occurrences: v.hidden_occurrences.clone(),
            hidden_origin: v.hidden_origin.clone(),
            hidden_sketches: v.hidden_sketches.clone(),
            hidden_sketch_copies: v.hidden_sketch_copies.clone(),
            shown_sketches: v.shown_sketches.clone(),
            hidden_joints: v.hidden_joints.clone(),
            hidden_weld_symbols: v.hidden_weld_symbols.clone(),
            hidden_joint_origins: v.hidden_joint_origins.clone(),
            hidden_routes: v.hidden_routes.clone(),
            origin_hidden: v.origin_hidden,
            shown_component_origins: v.shown_component_origins.clone(),
            hidden_profiles: v.hidden_profiles.clone(),
            shown_dimensions: v.shown_dimensions.clone(),
            locked_bodies: v.locked_bodies.clone(),
            hidden_folders: v.hidden_folders.clone(),
            opacity: OpacityState::from(&*v.opacity),
            disabled_occurrences: v.disabled_occurrences.clone(),
        }
    }
}

/// `browser.opacity`'s `percent`: a whole number, 0 to 100.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OpacityPercent(pub u8);

impl<'de> Deserialize<'de> for OpacityPercent {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        opacity_percent(&Value::deserialize(d)?)
            .map(OpacityPercent)
            .ok_or_else(|| D::Error::custom(whole("`percent` must be a whole number from 0 to 100")))
    }
}

/// A percentage as `browser.opacity` reads one.
pub(crate) fn opacity_percent(value: &Value) -> Option<u8> {
    value.as_u64().and_then(|p| u8::try_from(p).ok()).filter(|p| *p <= solidcraft_doc::display_opacity::OPAQUE)
}

impl JsonSchema for OpacityPercent {
    fn schema_name() -> Cow<'static, str> {
        "OpacityPercent".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({"description": "0 (not drawn) to 100 (as the appearance says), a whole number.", "type": "integer", "minimum": 0, "maximum": 100})
    }
}

/// `browser.opacity`'s `bodies`: 1 to 10000 body names.
#[derive(Clone, Debug, PartialEq)]
pub struct OpacityBodies(pub Vec<String>);

impl<'de> Deserialize<'de> for OpacityBodies {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        opacity_bodies(&Value::deserialize(d)?).map(OpacityBodies).ok_or_else(|| D::Error::custom(whole("`bodies` must list 1..10000 body names")))
    }
}

/// The body names `browser.opacity` takes. No limit on a name's length: each must be a body's.
pub(crate) fn opacity_bodies(value: &Value) -> Option<Vec<String>> {
    let list = value.as_array().filter(|a| !a.is_empty() && a.len() <= MAX_LIST)?;
    list.iter().map(|b| b.as_str().filter(|b| !b.is_empty()).map(str::to_string)).collect()
}

impl JsonSchema for OpacityBodies {
    fn schema_name() -> Cow<'static, str> {
        "OpacityBodies".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "Bodies, by name; a placed copy's name (`KB (K:2)`) is that copy alone.",
            "type": "array",
            "items": {"type": "string", "minLength": 1},
            "minItems": 1,
            "maxItems": MAX_LIST
        })
    }
}

fn percent_required(schema: &mut Schema) {
    require(schema, &["percent"]);
}

/// Set how opaque bodies and placements are drawn in the modelling view, apart from their
/// appearances, which stay as they are: give `bodies`, `paths` or both. A body's percentage,
/// those of the placements above it and its appearance's opacity multiply; 100 clears the
/// target's own. Renders and exports don't use it. Saved with the design and undone like any
/// other change.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = percent_required)]
pub struct BrowserOpacityParams {
    // Required in the schema (`percent_required`), optional in the type, as `visible` above.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "OpacityPercent")]
    pub percent: Option<OpacityPercent>,
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "OpacityBodies")]
    pub bodies: Option<OpacityBodies>,
    /// Exact placements, each by its occurrence ids: each with everything in it.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "PlacementPaths")]
    pub paths: Option<PlacementPaths>,
}

/// What `browser.opacity` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct BrowserOpacityResult {
    /// What was asked for.
    pub percent: u8,
    /// How many bodies and placements it was asked for.
    pub changed: usize,
    /// The bodies and placements below 100% now.
    pub opacity: OpacityState,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// What an isolate kept.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum Isolated {
    /// The bodies kept, by name (`items`).
    Bodies(Vec<String>),
    /// The placements kept, by occurrence path (`paths`).
    Paths(Vec<Vec<u64>>),
}

/// `browser.show_hidden_at` (#24208): a ray in world space, as the view casts it under the
/// cursor. The app fills it in when the command is started by its key or from command search.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct ShowHiddenAtParams {
    /// Where the ray starts, in mm.
    pub origin: [f64; 3],
    /// Which way it runs; any length but zero.
    pub direction: [f64; 3],
}

/// What `browser.show_hidden_at` returns: the hidden body it showed.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ShownHiddenBody {
    /// The body shown again.
    pub body: String,
    /// Where the ray first meets it, in mm.
    pub point: [f64; 3],
}

/// A body a hidden Browser folder or group keeps out of the view.
#[derive(Debug, Serialize, JsonSchema)]
pub struct HiddenByFolder {
    /// The body, by name.
    pub body: String,
    /// The hidden folder's or group's key, as `tree_folders` takes it (`c0/bodies`).
    pub folder: String,
}

/// What `browser.visibility` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct BrowserVisibilityResult {
    /// What was asked for.
    pub visible: bool,
    /// How many hide or show settings the call changed (bodies, placements, sketches,
    /// construction and origin items, joints, joint origins, canvases, browser folders and groups), each counted
    /// once: a target already hidden or shown as asked is not counted. Not given by an isolate, nor by an
    /// unisolate that puts back what isolates hid.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changed: Option<usize>,
    /// What an isolate kept. Only given by an isolate.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub isolated: Option<Isolated>,
    /// The bodies asked to show that stay out of the view because the Browser folder or group they
    /// are in is hidden. Show that folder (`tree_folders`) to see them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hidden_by_folder: Vec<HiddenByFolder>,
    /// What is hidden and shown now.
    pub visibility: VisibilityState,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// `occurrence.enable`: turn placements on or off. A disabled placement, with everything inside
/// it, is drawn see-through; a click on its faces goes through to an enabled part behind it,
/// while its edges and vertices stay pickable. It still counts in mass, the bill of materials
/// and joints. Saved with the design and undone like any other change.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct OccurrenceEnableParams {
    /// The placements, each by its occurrence ids from the design down.
    pub paths: PlacementPaths,
    /// `true` turns them on, `false` off.
    pub enabled: bool,
}

/// What `occurrence.enable` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct OccurrenceEnableResult {
    /// What was asked for.
    pub enabled: bool,
    /// How many of the placements changed (those already as asked are not counted).
    pub changed: usize,
    /// Every placement turned off now, by occurrence path.
    pub disabled_occurrences: Vec<Vec<u64>>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// The component id `browser.expand_all`, `browser.expand_visible`, and `browser.collapse_all` read: a whole number.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FoldComponent(pub u64);

impl<'de> Deserialize<'de> for FoldComponent {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Value::deserialize(d)?.as_u64().map(FoldComponent).ok_or_else(|| D::Error::custom(whole("`component` must be a component id")))
    }
}

impl JsonSchema for FoldComponent {
    fn schema_name() -> Cow<'static, str> {
        "FoldComponent".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({"description": "A component's id; 0 is the design.", "type": "integer", "minimum": 0})
    }
}

/// A browser folder `browser.expand_all`, `browser.expand_visible`, and `browser.collapse_all` can scope to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FoldFolder(pub &'static str);

impl<'de> Deserialize<'de> for FoldFolder {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(d)?;
        match value.as_str() {
            Some("bodies") => Ok(FoldFolder("bodies")),
            Some("sketches") => Ok(FoldFolder("sketches")),
            Some("construction") => Ok(FoldFolder("construction")),
            _ => Err(D::Error::custom(whole("`folder` must be bodies, sketches or construction"))),
        }
    }
}

impl JsonSchema for FoldFolder {
    fn schema_name() -> Cow<'static, str> {
        "FoldFolder".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "A component folder whose branch is expanded or collapsed.",
            "type": "string",
            "enum": ["bodies", "sketches", "construction"]
        })
    }
}

/// The group id `browser.expand_all`, `browser.expand_visible`, and `browser.collapse_all` read: a whole number.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FoldGroup(pub u64);

impl<'de> Deserialize<'de> for FoldGroup {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Value::deserialize(d)?.as_u64().map(FoldGroup).ok_or_else(|| D::Error::custom(whole("`group` must be a group id")))
    }
}

impl JsonSchema for FoldGroup {
    fn schema_name() -> Cow<'static, str> {
        "FoldGroup".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({"description": "A browser group's id.", "type": "integer", "minimum": 0})
    }
}

/// Open every row of the Browser below a row (`browser.expand_all`), open only the visible
/// branches while closing hidden and non-visibility rows (`browser.expand_visible`), or close
/// them, the row itself staying open (`browser.collapse_all`). Display only: not saved with the
/// design and not an undo step. Give `path` or `component`, not both; and `folder` or `group`,
/// not both.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct BrowserFoldParams {
    /// A placement and its descendants, by occurrence ids (1 to 64).
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "FoldPath")]
    pub path: Option<FoldPath>,
    /// A component's own folders; 0 is the whole tree.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "FoldComponent")]
    pub component: Option<FoldComponent>,
    /// A folder (`bodies`, `sketches` or `construction`) to fold, scoped by `path` or `component`.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "FoldFolder")]
    pub folder: Option<FoldFolder>,
    /// A browser group to fold along with its nested subgroups, optionally scoped by `path` or `component`.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "FoldGroup")]
    pub group: Option<FoldGroup>,
}

/// Rows in one fold reply. Every placement row the Browser can list may bring its six fixed
/// rows (itself, Origin, Bodies, Sketches, Construction, Features); the rest is room for groups,
/// patterned sketches and the document's own rows.
pub const MAX_FOLD_KEYS: usize = 6 * solidcraft_doc::MAX_PLACEMENTS + 10_000;
/// Keep long paths within the control client's 64 MiB reply limit. Keys contain only
/// unescaped ASCII, so 4 MiB covers quotes, separators and the response envelope.
pub const MAX_FOLD_KEY_BYTES: usize = 60 << 20;

/// What `browser.expand_all`, `browser.expand_visible`, and `browser.collapse_all` return: which
/// Browser rows start open and which closed.
#[derive(Debug, Serialize, JsonSchema)]
pub struct BrowserFoldResult {
    /// True after `browser.expand_all` or `browser.expand_visible`, false after `browser.collapse_all`.
    pub open: bool,
    /// Tree keys of the rows that start open, sorted.
    pub open_by_default: Vec<String>,
    /// Tree keys of the rows that start closed (Origin, Named Views, Features…), sorted.
    pub closed_by_default: Vec<String>,
    /// Tree keys to close (`browser.expand_visible` closes hidden and non-visibility rows so only
    /// visible branches remain open), sorted.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub close: Vec<String>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// Rename a body, or several bodies with one name (numbered after the first); the features that
/// use them follow. A placed copy's name means the body it shows. One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = body_or_bodies_and_name_required)]
pub struct BodyRenameParams {
    // `name` and one of `body` or `bodies` are required in the schema
    // (`body_or_bodies_and_name_required`), optional in the type, as `group` above.
    #[serde(default, deserialize_with = "some_body", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "BodyName")]
    pub body: Option<BodyName>,
    /// Several bodies renamed together, in place of `body` (#12341).
    #[serde(default, deserialize_with = "some_bodies", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "BodyNames")]
    pub bodies: Option<BodyNames>,
    /// The new name, 1 to 128 characters once surrounding spaces are cut, without control
    /// characters; no other body may have it.
    #[serde(default, deserialize_with = "some_new_name", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "NewName")]
    pub name: Option<NewName>,
}

/// What `body.rename` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct BodyRenamed {
    /// The body's name before (the body a placed copy's name shows); with `bodies`, the first one's.
    pub body: String,
    /// Its name now, without surrounding spaces.
    pub name: String,
    /// With `bodies`: each body's name before and after, in the order given.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub renamed: Vec<RenamedBody>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

// ---- Named views and Redefine Sketch (#12499) ----
//
// As above: each key reads as its handler reads it and fails with the handler's message. A key
// the handler can't do without is optional in the type and required in the schema, so the
// handler's own message is what a call that leaves it out gets. Whether a view or a sketch
// exists, and whether a plane or a face can be found, stays the handler's to check.

fn view_required(schema: &mut Schema) {
    require(schema, &["view"]);
}

fn view_and_name_required(schema: &mut Schema) {
    require(schema, &["view", "name"]);
}

fn camera_required(schema: &mut Schema) {
    require(schema, &["camera"]);
}

fn sketch_and_plane_required(schema: &mut Schema) {
    require(schema, &["sketch", "plane"]);
}

/// A named view, as `view.rename` and `view.delete` read `view`: text.
#[derive(Clone, Debug, PartialEq)]
pub struct ViewKey(pub String);

impl<'de> Deserialize<'de> for ViewKey {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match Value::deserialize(d)? {
            Value::String(n) => Ok(ViewKey(n)),
            _ => Err(D::Error::custom(whole("`view` must be a view name"))),
        }
    }
}

impl JsonSchema for ViewKey {
    fn schema_name() -> Cow<'static, str> {
        "ViewKey".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({"description": "A named view's name.", "type": "string"})
    }
}

fn some_view<'de, D: Deserializer<'de>>(d: D) -> Result<Option<ViewKey>, D::Error> {
    ViewKey::deserialize(d).map(Some)
}

/// The name `view.save` gives a view: at most 128 characters once surrounding spaces are cut; nothing
/// left means the next free "Named View" number.
#[derive(Clone, Debug, PartialEq)]
pub struct SavedViewName(pub String);

impl<'de> Deserialize<'de> for SavedViewName {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match Value::deserialize(d)? {
            Value::String(n) if n.trim().chars().count() > MAX_NAME_CHARS => Err(D::Error::custom(whole("`name` is too long"))),
            Value::String(n) => Ok(SavedViewName(n)),
            _ => Err(D::Error::custom("must be text")),
        }
    }
}

impl JsonSchema for SavedViewName {
    fn schema_name() -> Cow<'static, str> {
        "SavedViewName".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({"description": "A name of at most 128 characters once surrounding spaces are cut.", "type": "string"})
    }
}

/// The point a saved camera looks at, as the schemas of the view commands give it.
fn target_schema() -> Value {
    json!({
        "description": "The point the camera looks at, in mm: [x, y, z].",
        "type": "array",
        "items": {"type": "number"},
        "minItems": 3,
        "maxItems": 3
    })
}

/// The camera `view.save` keeps, as the handler reads it: finite numbers and a positive
/// distance. A `name` inside it is replaced by the call's `name`.
#[derive(Clone, Debug, PartialEq)]
pub struct ViewCamera(pub solidcraft_doc::NamedView);

impl<'de> Deserialize<'de> for ViewCamera {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        crate::cmd::browser::saved_view_form(&Value::deserialize(d)?).map(ViewCamera).map_err(|why| D::Error::custom(whole(why)))
    }
}

impl JsonSchema for ViewCamera {
    fn schema_name() -> Cow<'static, str> {
        "ViewCamera".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "An orbit camera. Angles are in radians, about the frame the camera is in: the design's own FRONT and TOP when it has them, else its up axis.",
            "type": "object",
            "properties": {
                "target": target_schema(),
                "yaw": {"description": "Turn about the up axis; 0 looks along +Y, from the front.", "type": "number"},
                "pitch": {"description": "Elevation of the eye above the ground plane.", "type": "number"},
                "distance": {"description": "From the target to the eye, in mm.", "type": "number", "exclusiveMinimum": 0},
                "fov": {"description": "Vertical field of view; 0 is orthographic. Default: 0.", "type": "number", "default": 0.0},
                "roll": {"description": "Rotation about the view direction, in radians. Default: 0.", "type": "number", "default": 0.0},
                "up": {"description": "The world axis pointing up. Default: z.", "type": "string", "enum": ["z", "y"], "default": "z"},
                "frame": {"description": "The design frame the angles are in, as `ui.camera` and the view commands always give it: {front, top}, two principal world axes at right angles, or null for none (the up axis); a camera given back is turned into the design's current frame and shows the view it was captured at. Omitted: the angles are in the design's current frame. Anything else is refused.", "type": ["object", "null"]}
            },
            "required": ["target", "yaw", "pitch", "distance"]
        })
    }
}

/// One PMI item, as `annotation.list` names it. Only its schema is described here: the commands
/// read and give [`PmiRef`] values.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[schemars(deny_unknown_fields)]
pub enum PmiItem {
    /// A datum feature.
    Datum {
        /// The datum's id.
        id: u64,
    },
    /// A feature control frame.
    Frame {
        /// The frame's id.
        id: u64,
    },
    /// A dimension on an annotation plane.
    Dimension {
        /// The annotation plane's id.
        plane: u64,
        /// The dimension's id on that plane.
        id: String,
    },
}

/// The PMI `view.save` keeps with the camera, as the handler reads it.
#[derive(Clone, Debug, PartialEq)]
pub struct ViewPmi(pub KeptPmi);

impl<'de> Deserialize<'de> for ViewPmi {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        crate::view_pmi::kept_pmi_form(&Value::deserialize(d)?).map(ViewPmi).map_err(|why| D::Error::custom(whole(why)))
    }
}

impl JsonSchema for ViewPmi {
    fn schema_name() -> Cow<'static, str> {
        "ViewPmi".into()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "\"shown\": the datums, feature control frames and dimensions that show now. A list: these items. null: the camera only.",
            "anyOf": [
                {"const": "shown"},
                {"type": "array", "items": generator.subschema_for::<PmiItem>(), "maxItems": crate::view_pmi::MAX_ITEMS},
                {"type": "null"}
            ]
        })
    }
}

/// Keep the camera as a named view of the design, and which PMI it shows when `pmi` asks for it. One
/// undo step. A view of the same name is replaced.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = camera_required)]
pub struct ViewSaveParams {
    // Optional in the type and required in the schema (`camera_required`): left out, the handler
    // refuses it with its own message.
    /// The camera to keep: `{target: [x, y, z], yaw, pitch, distance, fov?, roll?, up?}`,
    /// finite, with a distance above 0. Up is "z" or "y".
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "ViewCamera")]
    pub camera: Option<ViewCamera>,
    /// The view's name, at most 128 characters once surrounding spaces are cut. Default: "Named View"
    /// and the first number no view's name has. A value that is not text is reported, though the
    /// handler would read it as left out.
    #[serde(default)]
    pub name: Option<SavedViewName>,
    /// The PMI the view shows: `view.apply` shows these items and hides the design's other PMI. The
    /// view only refers to them, so several views can keep the same item. Default: a new view
    /// keeps the camera only, a replaced one the PMI it kept.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "ViewPmi")]
    pub pmi: Option<ViewPmi>,
}

/// What `view.save` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ViewSaved {
    /// The name the view was kept under.
    pub view: String,
    /// The PMI the view keeps; left out when it keeps the camera only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<Vec<PmiItem>>")]
    pub pmi: Option<Vec<PmiRef>>,
    /// A warning when `view.apply` turns to a standard view or the Home view first for the name,
    /// so this saved view cannot be restored by its name (#30302); left out when the name is the
    /// view's own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// Make the camera the design's Home view: Home goes to it instead of framing the model from the
/// iso view (#19972). One undo step. A Home view set before is replaced.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = camera_required)]
pub struct ViewSetHomeParams {
    // Optional in the type and required in the schema (`camera_required`), as in `view.save`.
    /// The camera Home goes to: `{target: [x, y, z], yaw, pitch, distance, fov?, roll?, up?}`,
    /// finite, with a distance above 0. Up is "z" or "y".
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "ViewCamera")]
    pub camera: Option<ViewCamera>,
}

/// `view.reset_home` takes no parameters: Home frames the model from the iso view again. One undo
/// step; refused when the design has no Home view of its own.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct ViewResetHomeParams {}

/// What `view.set_home` and `view.reset_home` return.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ViewHome {
    /// The camera Home goes to now; none: the iso view framing the model.
    #[schemars(with = "Option<ViewEntry>")]
    pub home: Option<solidcraft_doc::NamedView>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// Rename a named view. One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = view_and_name_required)]
pub struct ViewRenameParams {
    // Required in the schema (`view_and_name_required`), optional in the type, as `group` above.
    /// The view to rename, by name.
    #[serde(default, deserialize_with = "some_view", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "ViewKey")]
    pub view: Option<ViewKey>,
    /// The new name, 1 to 128 characters once surrounding spaces are cut; no other view may
    /// have it.
    #[serde(default, deserialize_with = "some_new_name", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "NewName")]
    pub name: Option<NewName>,
}

/// What `view.rename` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ViewRenamed {
    /// The view's name now, without surrounding spaces.
    pub view: String,
    /// A warning when `view.apply` turns to a standard view or the Home view first for the new
    /// name, so the renamed view cannot be restored by its name (#30302); left out when the name
    /// is the view's own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// Delete a named view. One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = view_required)]
pub struct ViewDeleteParams {
    // Required in the schema (`view_required`), optional in the type.
    /// The view to delete, by name.
    #[serde(default, deserialize_with = "some_view", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "ViewKey")]
    pub view: Option<ViewKey>,
}

/// What `view.delete` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ViewDeleted {
    /// The name of the view that is gone.
    pub deleted: String,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// Which PMI `view.pmi.add` and `view.pmi.remove` take, as the handler reads it.
#[derive(Clone, Debug, PartialEq)]
struct PmiPicks;

impl PmiPicks {
    fn read<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<PmiPick>, D::Error> {
        let items = Vec::<Value>::deserialize(d)?;
        if items.is_empty() || items.len() > crate::view_pmi::MAX_ITEMS {
            return Err(D::Error::custom(whole(format!("`items` must list 1 to {} items", crate::view_pmi::MAX_ITEMS))));
        }
        let read = |(i, item)| PmiPick::read(item).map_err(|why| D::Error::custom(whole(format!("`items[{i}]` {why}"))));
        items.into_iter().enumerate().map(read).collect()
    }
}

impl JsonSchema for PmiPicks {
    fn schema_name() -> Cow<'static, str> {
        "PmiPicks".into()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "PMI items as annotation.list gives them, {plane: id} for all PMI on an annotation plane, or {kind} for all of a kind.",
            "type": "array",
            "items": {"anyOf": [
                generator.subschema_for::<PmiItem>(),
                {"type": "object", "properties": {"plane": {"type": "integer", "minimum": 0}}, "required": ["plane"], "additionalProperties": false},
                {"type": "object", "properties": {"kind": {"enum": ["datum", "frame", "dimension"]}}, "required": ["kind"], "additionalProperties": false}
            ]},
            "minItems": 1,
            "maxItems": crate::view_pmi::MAX_ITEMS
        })
    }
}

/// The names of the design's own named views, one or more.
fn view_names<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<String>, D::Error> {
    let names = Vec::<String>::deserialize(d)?;
    if names.is_empty() {
        return Err(D::Error::custom(whole("`views` must name at least one view")));
    }
    Ok(names)
}

/// Show PMI in named views too. One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct ViewPmiAddParams {
    /// The design's named views, by name.
    #[serde(deserialize_with = "view_names")]
    #[schemars(length(min = 1))]
    pub views: Vec<String>,
    /// What they show from now on, beside what they have.
    #[serde(deserialize_with = "PmiPicks::read")]
    #[schemars(with = "PmiPicks")]
    pub items: Vec<PmiPick>,
}

/// Take PMI out of named views. The items stay in the design. One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct ViewPmiRemoveParams {
    /// The design's named views, by name; each keeps PMI.
    #[serde(deserialize_with = "view_names")]
    #[schemars(length(min = 1))]
    pub views: Vec<String>,
    /// What they no longer show, also items the design no longer has.
    #[serde(deserialize_with = "PmiPicks::read")]
    #[schemars(with = "PmiPicks")]
    pub items: Vec<PmiPick>,
}

/// What `view.pmi.add` and `view.pmi.remove` return.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ViewPmiChanged {
    /// How many entries were added or taken out, over all the views; 0 when nothing changed.
    pub changed: usize,
    /// The views named, with the PMI each keeps now.
    pub views: Vec<ViewPmiKept>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// A named view and the PMI it keeps.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ViewPmiKept {
    /// The view's name.
    pub view: String,
    /// The items, deleted ones included.
    #[schemars(with = "Vec<PmiItem>")]
    pub pmi: Vec<PmiRef>,
}

/// Set the size a construction plane is drawn at. Display only: the plane itself does not
/// change.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct PlaneSizeParams {
    /// The construction plane, by name.
    pub plane: String,
    /// `[x0, y0, x1, y1]` in mm, in the plane's own x and y about its origin (x1 > x0, y1 > y0,
    /// within 10 km), or null: back to a size that follows the zoom.
    pub extent: Option<[f64; 4]>,
}

/// What `view.plane_size` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct PlaneSized {
    /// The plane, by name.
    pub plane: String,
    /// Its drawn rectangle now; null: a square that follows the zoom.
    pub extent: Option<[f64; 4]>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// `view.list` takes no parameters.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct ViewListParams {}

/// A named view, as `view.list` gives it. Only its schema is described here: the reply carries
/// the design's own [`solidcraft_doc::NamedView`] values.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ViewEntry {
    /// The view's name.
    pub name: String,
    /// The point the camera looks at, in mm.
    pub target: [f64; 3],
    /// Turn about the up axis, in radians.
    pub yaw: f64,
    /// Elevation of the eye, in radians.
    pub pitch: f64,
    /// From the target to the eye, in mm.
    pub distance: f64,
    /// Vertical field of view in radians; 0 is orthographic.
    pub fov: f64,
    /// Rotation about the view direction in radians.
    pub roll: f64,
    /// World axis pointing up, serialized as "z" or "y".
    #[schemars(with = "String")]
    pub up: solidcraft_viewport::UpAxis,
    /// The design frame the angles are in: the design's own FRONT and TOP when the view was
    /// saved, or the frame its camera named. Left out: the up axis.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame: Option<ViewEntryFrame>,
    /// The PMI the view shows, deleted items included. Left out: the view keeps the camera only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<Vec<PmiItem>>")]
    pub pmi: Option<Vec<PmiRef>>,
}

/// The design frame a named view's angles are in: two world axes at right angles.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ViewEntryFrame {
    /// Out of the FRONT face, a world axis: [x, y, z].
    pub front: [f64; 3],
    /// Out of the TOP face, a world axis: [x, y, z].
    pub top: [f64; 3],
}

/// What `view.list` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ViewListResult {
    /// The design's named views, in the order of their last save.
    #[schemars(with = "Vec<ViewEntry>")]
    pub views: Vec<solidcraft_doc::NamedView>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// The camera `view.apply` turns to, as the handler reads it: by its angles (`up` refused, `roll`
/// finite, the pitch within ±π/2) or by its `eye`, and finite with a positive distance.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ApplyCamera(pub solidcraft_viewport::Camera);

impl<'de> Deserialize<'de> for ApplyCamera {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        crate::cmd::browser::applied_camera_form(&Value::deserialize(d)?).map(ApplyCamera).map_err(|why| D::Error::custom(whole(why)))
    }
}

impl JsonSchema for ApplyCamera {
    fn schema_name() -> Cow<'static, str> {
        "ApplyCamera".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        Schema::try_from(apply_camera_schema()).unwrap_or_else(|_| Schema::from(true))
    }
}

/// The camera `view.apply` takes, as JSON Schema, as `ApplyCamera` publishes it. The MCP
/// `screenshot` tool lists its keys in short and is tested against it.
pub fn apply_camera_schema() -> Value {
    let point = |description: &str| json!({"description": description, "type": "array", "items": {"type": "number"}, "minItems": 3, "maxItems": 3});
    let eye_description = "The point the camera looks from, in world mm: [x, y, z]. Give it with `target` when using the point form.";
    json!({
        "description": "An orbit camera, in one of two forms. Angles: `target`, `yaw`, `pitch` and `distance`, in radians about the frame the camera is in (the design's own FRONT and TOP when it has them, else the up axis from the design settings). Or a point to look from: `eye` and `target` in world mm, with `up` or `roll`. Both take `fov`. Example: {\"eye\": [200, -200, 150], \"target\": [0, 0, 0], \"up\": [0, 0, 1]}; the same view as angles is {\"target\": [0, 0, 0], \"yaw\": -0.785, \"pitch\": 0.488, \"distance\": 320.2}.",
        "type": "object",
        "properties": {
            "target": target_schema(),
            "yaw": {"description": "Turn about the up axis, in radians; 0 looks along +Y (Front), π/2 along +X (Left), π (Back), -π/2 (Right). Not with `eye`.", "type": "number"},
            "pitch": {"description": "Elevation of the eye above the ground plane, in radians within ±π/2 (not degrees); π/2 is Top. Not with `eye`.", "type": "number", "minimum": -std::f64::consts::FRAC_PI_2, "maximum": std::f64::consts::FRAC_PI_2},
            "distance": {"description": "From the target to the eye, in mm. Not with `eye`.", "type": "number", "exclusiveMinimum": 0},
            "eye": {"description": eye_description},
            "up": point("With `eye` only: a world direction the screen's up leans to, [x, y, z] (default [0, 0, 1], the same as `roll` 0). Not along the line of sight, and not with `roll`."),
            "fov": {"description": "Vertical field of view in radians; 0 is orthographic. Default: 0.", "type": "number", "minimum": 0, "default": 0.0},
            "roll": {"description": "Turn about the viewing direction, clockwise, in radians; a finite number, clamped to ±π. Default: 0.", "type": "number", "default": 0.0},
            "frame": {"description": "The design frame the angles are in, as `ui.camera` and the view commands always give it: {front, top}, two principal world axes at right angles, or null for none (the up axis); a camera given back is turned into the design's current frame and shows the view it was captured at. Omitted: the angles are in the design's current frame. Anything else is refused. Not with `eye`.", "type": ["object", "null"]}
        },
        "required": ["target"],
        "anyOf": [
            {"required": ["yaw", "pitch", "distance"], "not": {"required": ["up"]}},
            {"required": ["eye"], "properties": {"eye": point(eye_description)}, "not": {"anyOf": [{"required": ["yaw"]}, {"required": ["pitch"]}, {"required": ["distance"]}, {"required": ["frame"]}, {"required": ["up", "roll"]}]}}
        ]
    })
}

/// Move the viewport (and the MCP screenshot) to a standard view, a named view or a camera. View
/// state only: not saved with the design and not an undo step. Give `view` or `camera`, not both.
/// With `pmi`, a named view that keeps PMI also shows those items and hides the design's other PMI:
/// that is saved with the design, and one undo step when it changes anything.
/// (A `view` that is not text is read as absent when a `camera` is given, as the handler does.)
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct ViewApplyKeys {
    /// A standard view: front, back, top, bottom, left, right, iso or home (the model framed
    /// from there), or a named view's name. Not with `camera`.
    #[serde(default)]
    pub view: Option<String>,
    /// Take the design's named view called `view`, also when a standard view has that name.
    /// Default: false.
    #[serde(default)]
    pub saved: Option<bool>,
    /// Also show the PMI the named view called `view` keeps, and hide the design's other PMI.
    /// Default: false, the camera only.
    #[serde(default)]
    pub pmi: Option<bool>,
    /// A camera to turn to. Not with `view`.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "ApplyCamera")]
    pub camera: Option<ApplyCamera>,
}

/// What `view.apply` returns: the camera after the turn, which the session keeps as its view.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ViewApplied {
    /// The camera now.
    #[schemars(with = "CameraParam")]
    #[serde(serialize_with = "solidcraft_viewport::serialize_captured")]
    pub camera: solidcraft_viewport::Camera,
    /// The PMI the named view showed; left out when it keeps none, or `pmi` did not ask for it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pmi: Option<ViewPmiShown>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// The PMI a named view showed when it was restored.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ViewPmiShown {
    /// How many of its items show now.
    pub shown: usize,
    /// Items it keeps that the design no longer has.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[schemars(with = "Vec<PmiItem>")]
    pub missing: Vec<PmiRef>,
}

/// `view.apply`'s parameters: [`ViewApplyKeys`] with the two forms told apart.
///
/// The handler reads `view` as text and takes anything else as absent, and reads `camera` only
/// when `view` is not text, so the same holds here: a `view` that is not text is not looked at
/// when a `camera` is given, and one of neither is left to the handler's message.
#[derive(Debug)]
pub struct ViewApplyParams(pub ViewApplyKeys);

impl<'de> Deserialize<'de> for ViewApplyParams {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let mut value = Value::deserialize(d)?;
        if value.get("view").is_some_and(Value::is_string) {
            if value.get("camera").is_some() {
                return Err(D::Error::custom(whole("give `view` or `camera`, not both")));
            }
        } else if let Some(keys) = value.as_object_mut() {
            keys.remove("view");
        }
        serde_path_to_error::deserialize(&value).map(ViewApplyParams).map_err(|e| D::Error::custom(located(&e)))
    }
}

impl JsonSchema for ViewApplyParams {
    fn schema_name() -> Cow<'static, str> {
        "ViewApplyParams".into()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let mut schema = ViewApplyKeys::json_schema(generator);
        schema.insert("anyOf".into(), json!([{"required": ["view"]}, {"required": ["camera"]}]));
        schema.insert("not".into(), json!({"required": ["view", "camera"]}));
        schema
    }
}

/// Which face `view.frame` sets: `front` or `top`, in lower case.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrameFaceParam(pub solidcraft_viewport::FrameFace);

impl<'de> Deserialize<'de> for FrameFaceParam {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match Value::deserialize(d)?.as_str() {
            Some("front") => Ok(FrameFaceParam(solidcraft_viewport::FrameFace::Front)),
            Some("top") => Ok(FrameFaceParam(solidcraft_viewport::FrameFace::Top)),
            _ => Err(D::Error::custom("must be front or top")),
        }
    }
}

impl JsonSchema for FrameFaceParam {
    fn schema_name() -> Cow<'static, str> {
        "FrameFace".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({"description": "The face to set: front or top.", "type": "string", "enum": ["front", "top"]})
    }
}

/// The current view `view.frame` reads (`cmd::browser::frame_camera_form`): a camera of finite
/// numbers with a positive distance, and whether it says which frame its angles are in (a `frame`
/// key, `null` included; a bad `frame` is refused).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FrameCamera {
    pub camera: solidcraft_viewport::Camera,
    pub framed: bool,
}

impl<'de> Deserialize<'de> for FrameCamera {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        crate::cmd::browser::frame_camera_form(&Value::deserialize(d)?)
            .map(|(camera, framed)| FrameCamera { camera, framed })
            .map_err(|why| D::Error::custom(whole(why)))
    }
}

/// Give the design its own FRONT and TOP, or go back to the up axis preference. The principal
/// axis nearest the view becomes the face that is set; the other face stays where it was when it
/// is at right angles to it, else it becomes the axis nearest the screen's up. The standard views,
/// Home and the orbit follow the design's frame; geometry doesn't move. Saved with the design; one
/// undo step. The viewport turns to the face that was set (Home after a reset). Give `set` or
/// `reset: true`, not both.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct ViewFrameParams {
    /// The face the view becomes: front or top. Needs `camera`. Refused while the view is midway
    /// between two principal axes.
    #[serde(default)]
    pub set: Option<FrameFaceParam>,
    /// The current view, as `ui.camera` and the view commands give it. Required with `set`. With
    /// `reset`, the viewport keeps its projection; without one, it starts from Home.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "ViewCamera")]
    pub camera: Option<FrameCamera>,
    /// true: the design drops its own frame and follows the up axis preference again. Default:
    /// false.
    #[serde(default)]
    pub reset: Option<bool>,
}

/// What `view.frame` returns: the design's frame now, and the camera the viewport turned to.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum ViewFrameResult {
    /// After `set`: the design's own frame.
    Set {
        /// Out of the FRONT face, a world axis: [x, y, z].
        front: [f64; 3],
        /// Out of the TOP face, a world axis: [x, y, z].
        top: [f64; 3],
        /// The camera now, looking at the face that was set.
        #[schemars(with = "CameraParam")]
        #[serde(serialize_with = "solidcraft_viewport::serialize_captured")]
        camera: solidcraft_viewport::Camera,
        /// In the warn parameter-check mode: what the call's parameters got wrong.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        param_warnings: Vec<String>,
    },
    /// After `reset`: no frame of its own.
    Reset {
        /// Always null: the design follows the up axis preference.
        frame: (),
        /// The camera now, at Home.
        #[schemars(with = "CameraParam")]
        #[serde(serialize_with = "solidcraft_viewport::serialize_captured")]
        camera: solidcraft_viewport::Camera,
        /// In the warn parameter-check mode: what the call's parameters got wrong.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        param_warnings: Vec<String>,
    },
}

/// A sketch by id or name, as `sketch.redefine` reads `sketch`.
#[derive(Clone, Debug, PartialEq)]
pub struct SketchKey(pub String);

impl<'de> Deserialize<'de> for SketchKey {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match Value::deserialize(d)? {
            Value::Number(n) => Ok(SketchKey(n.to_string())),
            Value::String(s) => Ok(SketchKey(s)),
            _ => Err(D::Error::custom(whole("`sketch` must be an id or name"))),
        }
    }
}

impl JsonSchema for SketchKey {
    fn schema_name() -> Cow<'static, str> {
        "SketchKey".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({"description": "A sketch's feature id (a number) or its name.", "type": ["number", "string"]})
    }
}

fn some_sketch<'de, D: Deserializer<'de>>(d: D) -> Result<Option<SketchKey>, D::Error> {
    SketchKey::deserialize(d).map(Some)
}

/// The coordinates an explicit plane `{origin, x_dir, y_dir}` is given in: `world` or
/// `component`, the component's own. (No doc on the variants: they would make the schema a
/// `oneOf` of constants instead of a plain `enum`.)
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum PlaneFrame {
    World,
    Component,
}

impl PlaneFrame {
    /// The frame a handler names, as `world` or `component`.
    pub fn from_name(name: &str) -> Option<PlaneFrame> {
        match name {
            "world" => Some(PlaneFrame::World),
            "component" => Some(PlaneFrame::Component),
            _ => None,
        }
    }
}

impl<'de> Deserialize<'de> for PlaneFrame {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match Value::deserialize(d)? {
            Value::String(f) if f == "world" => Ok(PlaneFrame::World),
            Value::String(f) if f == "component" => Ok(PlaneFrame::Component),
            _ => Err(D::Error::custom(whole("`frame` must be \"world\" or \"component\""))),
        }
    }
}

/// The occurrence ids of the placement a sketch is authored in, from the outermost down, as
/// `sketch.redefine` reads `author_path`: at most 64 nonzero whole numbers.
#[derive(Clone, Debug, PartialEq)]
pub struct AuthorPath(pub Vec<u64>);

impl<'de> Deserialize<'de> for AuthorPath {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match Value::deserialize(d)? {
            Value::Array(path) if path.len() <= MAX_PATH => path
                .iter()
                .map(|id| id.as_u64().filter(|id| *id != 0).ok_or_else(|| D::Error::custom(whole("invalid author_path id"))))
                .collect::<Result<_, _>>()
                .map(AuthorPath),
            _ => Err(D::Error::custom(whole("author_path must contain at most64 ids"))),
        }
    }
}

impl JsonSchema for AuthorPath {
    fn schema_name() -> Cow<'static, str> {
        "AuthorPath".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "Occurrence ids, outermost first: at most 64 whole numbers above 0.",
            "type": "array",
            "items": {"type": "integer", "minimum": 1},
            "maxItems": MAX_PATH
        })
    }
}

/// Move a sketch to another plane, keeping its geometry and its dimension names: an origin or
/// construction plane, an explicit plane, or a planar face of the model. A face it follows is
/// refused where the sketch's own geometry would depend on later features. One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = sketch_and_plane_required)]
pub struct RedefineSketchParams {
    // Optional in the type and required in the schema (`sketch_and_plane_required`): left out,
    // the handler refuses it with its own message.
    /// The sketch to move, by feature id or name.
    #[serde(default, deserialize_with = "some_sketch", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "SketchKey")]
    pub sketch: Option<SketchKey>,
    /// The new plane, as `sketch.create` takes it. A picked face is read as it reads one.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "CanvasPlane")]
    pub plane: Option<CanvasPlane>,
    /// Move the plane this far along its normal (mm or a length expression). Default: 0.
    #[serde(default)]
    pub offset: Option<LengthExpr>,
    /// The placement the sketch is authored in, as occurrence ids from the outermost down. Default: the
    /// sketch's saved one, else the active occurrence, else the component's only placement; a
    /// component sketch in a design with several placements needs it.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "AuthorPath")]
    pub author_path: Option<AuthorPath>,
    /// For an explicit plane `{origin, x_dir, y_dir}`: whether it is in the world's or the
    /// component's own coordinates. Default: world. A named plane or a face takes none.
    #[serde(default)]
    pub frame: Option<PlaneFrame>,
    /// Not on a face: `true`, `"x"` or `"y"` turns the new plane half way about that in-plane axis
    /// (as `sketch.create`'s `flip`), `false` keeps the new plane's own side. Default: when the new
    /// plane faces the other way, it is turned so the sketch keeps facing the way it did and stays
    /// upright (the reply's `flip` says about which axis).
    #[serde(default)]
    pub flip: Option<SketchFlip>,
}

/// A sketch plane's half turn: `true` or either in-plane axis.
#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum SketchFlip {
    Flag(bool),
    Axis(FlipAxis),
}

/// The in-plane axis a half turn is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum FlipAxis {
    X,
    Y,
}

/// How a redefined sketch is attached to its plane: `exact_face` (to a face of a body, which it
/// follows) or `fixed` (where it is: an origin, construction or explicit plane).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RedefineAttachment {
    ExactFace,
    Fixed,
}

/// What `sketch.redefine` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RedefineSketchResult {
    /// The sketch's feature id.
    pub sketch: u64,
    /// How it is attached now.
    pub attachment: Option<RedefineAttachment>,
    /// When the new plane was turned half way: the in-plane axis it was turned about.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flip: Option<FlipAxis>,
    /// For an explicit plane: the coordinates it was read in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame: Option<PlaneFrame>,
    /// For a world plane put into a component that is moved or turned: how it was stored.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// What the session reports for every sketch command: the ids of the points, curves,
    /// constraints and dimensions the sketch gained, `{points, curves, constraints, dimensions}`.
    /// The handler leaves it out; the session adds it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created: Option<Value>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// One body `body.rename` renamed with `bodies`.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RenamedBody {
    /// Its name before.
    pub body: String,
    /// Its name now.
    pub name: String,
}

/// Search the Browser by name, as its search field does. Give `text`, `kinds` or both. Read-only.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct FindParams {
    /// What the names hold. Default: every name of the `kinds` given.
    #[serde(default)]
    pub text: Option<FindText>,
    /// The kinds of thing to list. Default: every kind.
    #[serde(default)]
    pub kinds: Option<FindKinds>,
}

/// `text`, read by the handler's own reader: `None` when blank.
#[derive(Debug)]
pub struct FindText(pub Option<Pattern>);

impl<'de> Deserialize<'de> for FindText {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        crate::cmd::find_text(Some(&Value::deserialize(d)?)).map(FindText).map_err(|e| D::Error::custom(whole(e)))
    }
}

impl JsonSchema for FindText {
    fn schema_name() -> Cow<'static, str> {
        "FindText".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "Text anywhere in the name, ignoring case. With `*` (any text) or `?` (any one character) it must match the whole name instead: `*:1` is every name that ends in `:1`. Spaces around it don't count, and blank text counts as none.",
            "type": "string",
            "maxLength": MAX_PATTERN_CHARS
        })
    }
}

/// `kinds`, read by the handler's own reader.
#[derive(Debug)]
pub struct FindKinds(pub Vec<Kind>);

impl<'de> Deserialize<'de> for FindKinds {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        crate::cmd::find_kinds(Some(&Value::deserialize(d)?)).map(FindKinds).map_err(|e| D::Error::custom(whole(e)))
    }
}

impl JsonSchema for FindKinds {
    fn schema_name() -> Cow<'static, str> {
        "FindKinds".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        let ids: Vec<&str> = Kind::ALL.iter().map(|k| k.id()).collect();
        json_schema!({
            "description": "A list of kinds: a placement of a component, a body, a sketch, a construction plane, axis or point, a joint, a canvas, a feature, or a group. An empty list means every kind.",
            "type": "array",
            "items": {"enum": ids},
            "maxItems": Kind::ALL.len()
        })
    }
}

/// What `browser.find` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct FindResult {
    #[serde(flatten)]
    pub search: Search,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
