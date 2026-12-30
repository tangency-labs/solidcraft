//! Contracts and result types for the command in `cmd/delete.rs`: `selection.delete`.
//!
//! The handler reads its parameters from the raw JSON, so each key here reads as the handler
//! reads it and fails with the handler's message: `items` and `joints` with their own words, the
//! four lists of ids or names (`components`, `occurrences`, `canvases`, `point_clouds`) are read
//! as the handler reads them: what it ignores is ignored, never refused. Whether an item, a joint, an occurrence or a component exists stays the handler's to
//! check. A call with several problems may get a different one first in strict than with the check
//! off (the check goes key by key, the handler in its own order).

use std::borrow::Cow;

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Value, json};

use super::check::whole;
use crate::Sel;

/// The most items or ids a list takes (the handler's limit).
const MAX_LIST: usize = 10_000;

/// Delete what is selected, in one undo step: sketch entities (while sketching), timeline features
/// and sketches (with the features that depend on them), construction planes and axes, bodies (a
/// Remove feature from here on in the timeline), occurrences and components, canvases, point
/// clouds and joints. `dry_run` reports what would go and what would fail without changing
/// anything. Give something to delete in `items` or one of the lists; otherwise the call is
/// refused. With a drawing open, `items` may instead name its views, dimensions, balloons,
/// notes, tables, placed symbols and placed images (`{"type": "drawing", "drawing": id, "object": id}`),
/// deleted apart from the model.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct SelectionDeleteParams {
    /// Keep identifiable surviving projection edges linked when deleting sketch geometry. Default: false, break the remaining link.
    #[serde(default)]
    pub preserve_projection_link: bool,
    /// What to delete, as selection items: `{"type": "feature", "id": 3}`, `{"type": "body",
    /// "name": "Body1"}`, `{"type": "joint_origin", "name": "Seat"}` and so on. At most 10000. Items
    /// that can't be deleted (an origin plane, an edge or vertex, a profile outside the sketch
    /// being edited) are named in `skipped`.
    #[serde(default)]
    pub items: Option<SelectionItems>,
    /// Delete every shown body as well, by scope rather than by name: what Select All selected
    /// (`selection.get` reports it as `all_bodies`). Locked bodies stay. Default: false.
    #[serde(default)]
    pub all_bodies: Option<bool>,
    /// `delete`: a view in `items` also takes the views projected or cut from it, which are
    /// otherwise refused, naming them. Read only for a drawing's objects.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "contents_schema")]
    pub contents: Option<Value>,
    /// Components to delete, by id or name (not the design itself). Only the first 10000 are
    /// read.
    #[serde(default)]
    pub components: Option<IdList>,
    /// Occurrences to delete, by id or name. One goes alone while its component has others; the
    /// last one takes the component. Only the first 10000 are read.
    #[serde(default)]
    pub occurrences: Option<IdList>,
    /// Canvases and decals to delete, by id or name. Only the first 10000 are read.
    #[serde(default)]
    pub canvases: Option<IdList>,
    /// Point clouds to delete, by id or name. Only the first 10000 are read.
    #[serde(default)]
    pub point_clouds: Option<IdList>,
    /// Joints to delete, by id or name (at most 10000).
    #[serde(default)]
    pub joints: Option<JointList>,
    /// Timeline folders to delete with everything in them, by id (at most 10000).
    #[serde(default)]
    pub groups: Option<Vec<u64>>,
    /// Also delete the features, joints and mates that would fail without what is deleted, and
    /// those that fail without them in turn, until none does, in the same undo step. What is still
    /// failing after 32 rounds stays, in `would_fail`. Default: false, they stay and fail.
    #[serde(default)]
    pub with_failing: Option<bool>,
    /// Only report what would be deleted and what would fail, and change nothing. Default:
    /// false.
    #[serde(default)]
    pub dry_run: Option<bool>,
}

fn contents_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"type": "string", "enum": ["delete"]})
}

/// `items`, as the handler reads it: a list of at most 10000 selection items, each as [`Sel`]
/// reads it. Kept as parsed, for the handler to read again.
#[derive(Clone, Debug, PartialEq)]
pub struct SelectionItems(pub Vec<Sel>);

impl<'de> Deserialize<'de> for SelectionItems {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match Value::deserialize(d)? {
            Value::Array(a) if a.len() <= MAX_LIST => a
                .into_iter()
                .map(|v| serde_json::from_value(v.clone()).map_err(|e| D::Error::custom(whole(format!("bad item {v}: {e}")))))
                .collect::<Result<_, _>>()
                .map(SelectionItems),
            _ => Err(D::Error::custom(whole("`items` must be a list of selection items"))),
        }
    }
}

impl JsonSchema for SelectionItems {
    fn schema_name() -> Cow<'static, str> {
        "SelectionItems".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        let point = json!({"type": "array", "items": {"type": "number"}, "minItems": 3, "maxItems": 3});
        let text = json!({"type": "string"});
        let count = json!({"type": "integer", "minimum": 0});
        let opt_count = json!({"type": ["integer", "null"], "minimum": 0});
        // One object per kind of item: `type` and the keys it needs.
        let item = |kind: &str, keys: &[(&str, &Value)], optional: &[(&str, &Value)]| {
            let mut properties = serde_json::Map::new();
            properties.insert("type".into(), json!({"type": "string", "enum": [kind]}));
            let mut required = vec![json!("type")];
            for (key, schema) in keys {
                properties.insert((*key).into(), (*schema).clone());
                required.push(json!(key));
            }
            for (key, schema) in optional {
                properties.insert((*key).into(), (*schema).clone());
            }
            json!({"type": "object", "properties": properties, "required": required})
        };
        let path = json!({"type": "array", "items": {"type": "integer", "minimum": 0}});
        let id = json!({"type": "string", "pattern": "^[0-9a-hjkmnp-tv-z]{13}$"});
        json_schema!({
            "description": "Selection items: objects with a `type` and the keys that type needs.",
            "type": "array",
            "maxItems": MAX_LIST,
            "items": {"anyOf": [
                item("occurrence", &[("path", &path)], &[]),
                item("body", &[("name", &text)], &[]),
                item("joint_origin", &[("name", &text)], &[]),
                item("edge", &[("body", &text), ("index", &count), ("point", &point)], &[]),
                item("face", &[("body", &text), ("index", &count), ("point", &point)], &[]),
                item("cut_face", &[("body", &text), ("plane", &count), ("point", &point)], &[]),
                item("cut_edge", &[("body", &text), ("plane", &count), ("point", &point)], &[]),
                item("cut_vertex", &[("body", &text), ("plane", &count), ("point", &point)], &[]),
                item("feature", &[("id", &count)], &[]),
                item("drawing", &[("drawing", &id), ("object", &id)], &[]),
                item("sketch_curve", &[("id", &text)], &[("sketch", &count)]),
                item("sketch_point", &[("id", &text)], &[("sketch", &opt_count)]),
                item("sketch_midpoint", &[("id", &text)], &[]),
                item("external_sketch_curve", &[("sketch", &count), ("id", &text)], &[]),
                item("external_sketch_point", &[("sketch", &count), ("id", &text)], &[]),
                item("sketch_constraint", &[("id", &text)], &[]),
                item("profile", &[("sketch", &count), ("index", &count)], &[]),
                item("plane", &[("name", &text)], &[]),
                item("construction_point", &[("name", &text)], &[]),
                item("axis", &[("name", &text)], &[]),
                item("vertex", &[("body", &text), ("point", &point)], &[])
            ]}
        })
    }
}

/// An id (a number from 0 up) or a name, as the handler's list reader takes one.
fn id_or_name<E: serde::de::Error>(v: Value, message: &str) -> Result<String, E> {
    match v {
        Value::Number(n) if n.is_u64() => Ok(n.to_string()),
        Value::String(s) => Ok(s),
        _ => Err(E::custom(message.to_string())),
    }
}

fn id_or_name_schema() -> Value {
    json!({"anyOf": [{"type": "string"}, {"type": "integer", "minimum": 0}]})
}

/// A list of ids or names, read as the handler's `keys()` reads `components`, `occurrences`,
/// `canvases` and `point_clouds`: anything but a list is left out, so are items that are neither a
/// name nor an id, and only the first 10000 count. Nothing is refused, as the handler refuses
/// nothing here.
#[derive(Clone, Debug, PartialEq)]
pub struct IdList(pub Vec<String>);

impl<'de> Deserialize<'de> for IdList {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let Value::Array(a) = Value::deserialize(d)? else {
            return Ok(IdList(Vec::new()));
        };
        Ok(IdList(a.into_iter().take(MAX_LIST).filter_map(|v| id_or_name::<D::Error>(v, "").ok()).collect()))
    }
}

impl JsonSchema for IdList {
    fn schema_name() -> Cow<'static, str> {
        "IdList".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({"description": "Ids (numbers) or names. Anything else is ignored.", "type": "array", "items": id_or_name_schema()})
    }
}

/// `joints`, as the handler reads it: a list of at most 10000 ids or names.
#[derive(Clone, Debug, PartialEq)]
pub struct JointList(pub Vec<String>);

impl<'de> Deserialize<'de> for JointList {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let Value::Array(a) = Value::deserialize(d)? else {
            return Err(D::Error::custom(whole("`joints` must be a list of ids or names")));
        };
        let message = whole("`joints` must contain at most 10000 ids or names");
        if a.len() > MAX_LIST {
            return Err(D::Error::custom(message));
        }
        a.into_iter().map(|v| id_or_name(v, &message)).collect::<Result<_, _>>().map(JointList)
    }
}

impl JsonSchema for JointList {
    fn schema_name() -> Cow<'static, str> {
        "JointList".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({"description": "Joint ids (numbers) or names.", "type": "array", "items": id_or_name_schema(), "maxItems": MAX_LIST})
    }
}

/// One occurrence a delete removed (or would remove).
#[derive(Debug, Serialize, JsonSchema)]
pub struct DeletedOccurrence {
    /// The occurrence, by id.
    pub occurrence: u64,
    /// Its name (`Bracket:2`).
    pub name: String,
}

/// What `selection.delete` returns. With `dry_run` it says what would happen.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SelectionDeleteResult {
    /// The names of the timeline features that went (or would go), the selected ones and those
    /// that depended on them.
    pub deleted: Vec<String>,
    /// The ids of the features in `deleted`, in the same order. Left out when none went.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub deleted_features: Vec<u64>,
    /// The names of the bodies that went (or would go) from the design as it is at the timeline's
    /// marker. Left out when none did.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub deleted_bodies: Vec<String>,
    /// The ids of sketches removed as they became empty when their ink strokes were deleted.
    /// These sketches are also included by name in `deleted`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub emptied_ink_sketches: Vec<u64>,
    /// The ids of the sketch patterns released because part of them went: the copies left are
    /// ordinary geometry now. Left out when there is none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub released_patterns: Vec<String>,
    /// The occurrences that went (or would go): the ones asked for, alone while their component
    /// has others, and those a deleted component took with it. Left out when none went.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub deleted_occurrences: Vec<DeletedOccurrence>,
    /// The ids of the joints that went (or would go): the ones asked for, and those on an
    /// occurrence deleted.
    pub deleted_joints: Vec<u64>,
    /// The names of the named joint origins that went (or would go): the ones asked for, and
    /// those on an occurrence deleted. Left out when none went.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub deleted_joint_origins: Vec<String>,
    /// The bodies still there that got a Remove feature, by name.
    pub bodies: Vec<String>,
    /// The names of the features that would fail (or now fail) to rebuild without what went,
    /// also those after a rolled-back marker.
    pub would_fail: Vec<String>,
    /// The ids of the features in `would_fail`, in the same order. Left out when none would.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub would_fail_features: Vec<u64>,
    /// The names of the joints and mates that solved before and cannot now (the face, edge or
    /// origin they hold would go or went). They stay in the design. Left out when none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub would_fail_joints: Vec<String>,
    /// The names of the canvases that take their size and place from a sketch that would go or
    /// went. They stay in the design, at the size and place set by hand. Left out when none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lost_canvases: Vec<String>,
    /// Why some items were not deleted (an origin plane, an edge or vertex, …), each reason once.
    pub skipped: Vec<String>,
    /// A drawing's delete: the ids of the views that went, asked for or with them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub views: Option<Vec<String>>,
    /// A drawing's delete: the ids of the dimensions that went, with their views or on their own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dimensions: Option<Vec<String>>,
    /// A drawing's delete: the ids of the balloons that went, with their views or on their own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub balloons: Option<Vec<String>>,
    /// A drawing's delete: the ids of the notes that went, with their views or on their own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<Vec<String>>,
    /// A drawing's delete: the ids of the tables that went.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tables: Option<Vec<String>>,
    /// A drawing's delete: the ids of the manual centre marks that went, with their views or on their own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub centre_marks: Option<Vec<String>>,
    /// A drawing's delete: the ids of the manual centre lines that went, with their views or on their own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub centre_lines: Option<Vec<String>>,
    /// A drawing's delete: the ids of the pitch circles that went, with their views or on their own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub centre_circles: Option<Vec<String>>,
    /// A drawing's delete: the ids of the revision tags that went. A tag sits on its sheet, so only
    /// those asked for go.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tags: Option<Vec<String>>,
    /// A drawing's delete: the ids of the placed symbols that went, with their views or on their own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placed_symbols: Option<Vec<String>>,
    /// A drawing's delete: the ids of the feature control frames that went, with their views or
    /// dimensions or on their own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub feature_frames: Option<Vec<String>>,
    /// A drawing's delete: the ids of the datum features that went. Frames naming their letters stay
    /// and need attention.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub datum_features: Option<Vec<String>>,
    /// A drawing's delete: the ids of the weld annotations that went, with their views or on their
    /// own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weld_annotations: Option<Vec<String>>,
    /// A drawing's delete: the ids of the sketches that went with their views.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sketches: Option<Vec<String>>,
    /// A drawing's delete: the ids of the fills that went with their views.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fills: Option<Vec<String>>,
    /// A drawing's delete: ids of placed images that went, when any were selected.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub images: Option<Vec<String>>,
    /// For each Delete Face it made that deleted faces beyond its pick, which (`GrownFaces::notice`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
