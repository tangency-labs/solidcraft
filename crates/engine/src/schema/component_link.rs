//! Contracts and result types for the linked-component commands in `cmd/component_link.rs`:
//! `component.insert_design`, `component.update_links`, `component.relink`,
//! `component.break_link`, `component.links` and, from `cmd/component_extract.rs`,
//! `component.extract`, `component.copies` and `component.replace_with_link` (#12277).
//!
//! The handlers read their parameters from the raw JSON, so each key here reads as its handler
//! reads it and fails with the handler's message. Whether a component, a design file or a link
//! exists stays the handler's to check. A key the handler refuses when it is left out (a
//! component, a path) is optional in the type and required in the schema, so that the handler's
//! message, not the check's "is required", is what a caller sees.

use std::borrow::Cow;

use cad_values::Vec3;
use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Value, json};
use solidcraft_geom::Vec3Geom as _;

use super::check::{located, whole};
use super::config::RowRef;
use super::types::{Direction3, not_blank_pattern, present};
use crate::cmd::LinkState;
use crate::params;
use crate::schema::component::{ExprMatrixParam, MatrixTolerance, MoveAngle};
use crate::schema::types::Point3;

/// The most components `component.update_links` and `component.replace_with_link` read from a
/// list, as the handlers do.
const MAX_UPDATE: usize = 10_000;
pub(crate) const MAX_REPLACE: usize = 1_000;

/// A component by its id (a number) or its name, as `component_key` reads it.
#[derive(Clone, Debug, PartialEq)]
pub struct ComponentRef(pub String);

impl<'de> Deserialize<'de> for ComponentRef {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match Value::deserialize(d)? {
            Value::Number(n) => Ok(ComponentRef(n.to_string())),
            Value::String(s) => Ok(ComponentRef(s)),
            _ => Err(D::Error::custom("must be a component id or name")),
        }
    }
}

impl JsonSchema for ComponentRef {
    fn schema_name() -> Cow<'static, str> {
        "ComponentRef".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({"description": "A component's id (a number) or its name.", "type": ["number", "string"]})
    }
}

/// `key`, a component's id or name, with the handler's message for anything else, `null`
/// included.
pub(super) fn component_key<'de, D: Deserializer<'de>>(d: D, key: &str) -> Result<Option<ComponentRef>, D::Error> {
    match Value::deserialize(d)? {
        Value::Number(n) => Ok(Some(ComponentRef(n.to_string()))),
        Value::String(s) => Ok(Some(ComponentRef(s))),
        _ => Err(D::Error::custom(whole(format!("`{key}` must be a component id or name")))),
    }
}

fn component<'de, D: Deserializer<'de>>(d: D) -> Result<Option<ComponentRef>, D::Error> {
    component_key(d, "component")
}

/// `occurrence`, a placement by its id, with the handler's message for anything else.
fn placement<'de, D: Deserializer<'de>>(d: D) -> Result<Option<u64>, D::Error> {
    Value::deserialize(d)?.as_u64().map(Some).ok_or_else(|| D::Error::custom(whole("`occurrence` must be a placement id")))
}

fn parent<'de, D: Deserializer<'de>>(d: D) -> Result<Option<ComponentRef>, D::Error> {
    component_key(d, "parent")
}

fn with<'de, D: Deserializer<'de>>(d: D) -> Result<Option<ComponentRef>, D::Error> {
    component_key(d, "with")
}

/// A design file's path as the handlers read `path`: text with something in it, under 4096
/// bytes. `message` is the handler's, for anything else, `null` included.
fn design_path<'de, D: Deserializer<'de>>(d: D, message: &str) -> Result<Option<String>, D::Error> {
    match Value::deserialize(d)? {
        Value::String(s) if !s.trim().is_empty() && s.len() < 4096 => Ok(Some(s)),
        _ => Err(D::Error::custom(whole(message))),
    }
}

fn path_required<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    design_path(d, "`path` is required")
}

/// A design the caller holds in memory, as its JSON text: a design open in the session that has
/// no file yet (#16829). The handler's message for anything else.
fn design_document<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    match Value::deserialize(d)? {
        Value::String(s) if !s.trim().is_empty() => Ok(Some(s)),
        _ => Err(D::Error::custom(whole("`document` must be the design's JSON"))),
    }
}

fn with_or_path<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    design_path(d, "`with` or `path` is required")
}

fn path_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"type": "string", "pattern": not_blank_pattern(), "maxLength": 4095})
}

/// The design the caller holds in memory, as its JSON text.
fn document_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"type": "string", "pattern": not_blank_pattern(), "minLength": 1})
}

/// Adds `key` to the schema's `required` list: for a key the type has optional so that the
/// handler, not the check, refuses it when it's left out.
pub(super) fn require(schema: &mut Schema, key: &str) {
    match schema.get_mut("required") {
        Some(Value::Array(required)) => {
            if !required.iter().any(|k| k == key) {
                required.push(key.into());
            }
        }
        _ => {
            schema.insert("required".into(), Value::Array(vec![key.into()]));
        }
    }
}

fn component_required(schema: &mut Schema) {
    require(schema, "component");
}

fn component_and_parameters_required(schema: &mut Schema) {
    require(schema, "component");
    require(schema, "parameters");
}

fn component_and_path_required(schema: &mut Schema) {
    require(schema, "component");
    require(schema, "path");
}

/// The schema asks for `path` or `document` (`path_or_document_required`): the design to link is
/// a file or one the caller holds in memory.
fn path_or_document_required(schema: &mut Schema) {
    schema.insert("anyOf".into(), json!([{"required": ["path"]}, {"required": ["document"]}]));
    explicit_configuration_for_identity(schema);
}

fn explicit_configuration_for_identity(schema: &mut Schema) {
    schema.insert(
        "allOf".into(),
        json!([{"anyOf": [
            {"not": {"required": ["configuration_identity"]}},
            {"required": ["configuration"], "properties": {"configuration": {"not": {"type": "null"}}}}
        ]}]),
    );
}

fn relink_schema(schema: &mut Schema) {
    component_and_path_required(schema);
    explicit_configuration_for_identity(schema);
}

/// Select a source configuration row, or follow the saved source state with `null`.
fn configuration<'de, D: Deserializer<'de>>(d: D) -> Result<Option<RowRef>, D::Error> {
    match Value::deserialize(d)? {
        Value::Null => Ok(None),
        Value::String(name) => Ok(Some(RowRef::Name(name))),
        Value::Number(n) => {
            n.as_u64().map(|id| Some(RowRef::Id(id))).ok_or_else(|| D::Error::custom(whole("`configuration` must be a row name, id, or null")))
        }
        _ => Err(D::Error::custom(whole("`configuration` must be a row name, id, or null"))),
    }
}

/// An expected row creation identity: absent is unchecked; null names a legacy row.
fn configuration_identity<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Option<u64>>, D::Error> {
    match Value::deserialize(d)? {
        Value::Null => Ok(Some(None)),
        value => value
            .as_u64()
            .map(|identity| Some(Some(identity)))
            .ok_or_else(|| D::Error::custom(whole("`configuration_identity` must be an unsigned integer or null"))),
    }
}

/// A component's `translate` as `component.insert_design` reads it: `[x, y, z]` or `{x, y, z}`
/// in mm, finite and under 1e9 in length.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Translation(pub Vec3);

impl<'de> Deserialize<'de> for Translation {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        params::move3(&Value::deserialize(d)?)
            .filter(|t| t.is_finite() && t.len() < 1e9)
            .map(Translation)
            .ok_or_else(|| D::Error::custom(whole("`translate` must be [x, y, z] in mm")))
    }
}

impl JsonSchema for Translation {
    fn schema_name() -> Cow<'static, str> {
        "Translation".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        let c = json!({"type": "number", "exclusiveMinimum": -1e9, "exclusiveMaximum": 1e9});
        json_schema!({
            "description": "A distance in mm, as [x, y, z] or {\"x\", \"y\", \"z\"}.",
            "anyOf": [
                {"type": "array", "items": c, "minItems": 3, "maxItems": 3},
                {"type": "object", "properties": {"x": c, "y": c, "z": c}, "required": ["x", "y", "z"]}
            ]
        })
    }
}

/// Insert a design file as a new component linked to it: its solid bodies as placed in that
/// design, and a copy of its design properties. The link remembers the file, so
/// `component.update_links` can read it again. One undo step. With `reuse`, a design already
/// linked gets another occurrence instead of another link.
///
/// A design that has components of its own (an assembly) comes in as a subassembly: its
/// components and their occurrences are kept as components inside the new one, each with its
/// part properties, so a bill of materials counts them. They stay where that design has them
/// and the subassembly moves as one, also by a joint made to one of its components. With
/// `flexible`, the design's own joints are joints here too, for the occurrence made.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = path_or_document_required)]
pub struct InsertDesignKeys {
    // Optional in the type and required in the schema (`path_or_document_required`).
    /// The design (`.sc`) to link, by file path.
    #[serde(default, deserialize_with = "path_required", skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "path_schema")]
    pub path: Option<String>,
    /// The design itself, as its JSON: a design open in the session that has no file yet. Its
    /// bodies come in as they are, and the link names no file.
    #[serde(default, deserialize_with = "design_document", skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "document_schema")]
    pub document: Option<String>,
    /// Source configuration row, by name or stable id. Omitted or null follows the source's
    /// saved state. The link stores the resolved id, so renaming the row keeps the selection.
    #[serde(default, deserialize_with = "configuration")]
    pub configuration: Option<RowRef>,
    /// Expected creation identity of the selected configuration. An unsigned integer must
    /// match its identity; null requires a legacy row without one. Omitted does not check.
    /// Requires an explicit, non-null `configuration`.
    #[serde(default, deserialize_with = "configuration_identity")]
    #[schemars(with = "Option<u64>")]
    pub configuration_identity: Option<Option<u64>>,
    /// Values to build the design with on top of the selected row: its parameter names to
    /// expressions (`{"length": "600 mm"}`; a number is in the design's unit). The link keeps
    /// them, so Update Links builds the part with them again. A value outside the limits the
    /// design declares (a range or allowed-values rule) is refused, naming the rule. Not with a
    /// file an importer reads.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parameters: Option<serde_json::Map<String, Value>>,
    /// The component's name. Default: the design's name.
    #[serde(default)]
    pub name: Option<String>,
    /// The component to put it in, by id or name. Default: the active one.
    #[serde(default, deserialize_with = "parent", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "ComponentRef")]
    pub parent: Option<ComponentRef>,
    /// Where to place it, in mm from the parent's origin. Default: [0, 0, 0], also with `reuse`.
    /// Not with `matrix` or `to_matrix`.
    #[serde(default)]
    pub translate: Option<Translation>,
    /// The axis to turn about. Default: [0, 0, 1]. Not with `matrix` or `to_matrix`.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Direction3")]
    pub axis: Option<Direction3>,
    /// The turn about `axis`: radians (a number; the reply adds `angle_note` saying so) or an
    /// angle expression such as "90 deg". Default: 0. Not with `matrix` or `to_matrix`.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "MoveAngle")]
    pub angle: Option<MoveAngle>,
    /// The point the turn is about, in mm. Default: [0, 0, 0]. Not with `matrix` or `to_matrix`.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Point3")]
    pub origin: Option<Point3>,
    /// A rigid placement as a row-major 3x4 or 4x4 matrix, flat or as rows, its translation column
    /// numbers or length expressions. Not with `translate`, `axis`, `angle`, `origin` or `to_matrix`.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "ExprMatrixParam")]
    pub matrix: Option<ExprMatrixParam>,
    /// Absolute rigid placement as a row-major 3x4 or 4x4 matrix, flat or as rows, its translation column
    /// numbers or length expressions. Not with `translate`, `axis`, `angle`, `origin` or `matrix`.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "ExprMatrixParam")]
    pub to_matrix: Option<ExprMatrixParam>,
    /// With `matrix` or `to_matrix`: largest accepted |RᵀR − I| per entry (default 1e-9, at most 1e-3).
    #[serde(default)]
    pub tolerance: Option<MatrixTolerance>,
    /// Reuse an existing link to the same file and configuration when there is one, placing
    /// another occurrence of it. Default: false.
    #[serde(default)]
    pub reuse: Option<bool>,
    /// User parameters of the design that follow this design, by name: each an expression over
    /// this design's parameters (text or a number), as `component.link_parameters` sets them.
    /// The design is built with what they work out to, and again whenever that changes.
    /// Default: none.
    #[serde(default)]
    pub parameter_expressions: Option<std::collections::BTreeMap<String, Value>>,
    /// Also set every user parameter of the design that has the name of one of this design's
    /// user parameters to that parameter; one in `parameter_expressions` wins. Default: false.
    #[serde(default)]
    pub by_name: Option<bool>,
    /// User parameters of the design that keep their own value although this design has one
    /// with the same name (`by_name` leaves them out). Default: none.
    #[serde(default)]
    pub keep: Option<Vec<String>>,
    /// An installed importer plugin's `plugin.entry`, to read `path` with it instead of as a
    /// design (default: the importer that claims the file's extension, when `path` is not a
    /// design). The link keeps the plugin's id and version, so Update Links reads the file again
    /// with it. Not with `configuration`.
    #[serde(default)]
    pub format: Option<String>,
    /// The importer's declared options, as `file.import` takes them. Kept with the link.
    #[serde(default)]
    pub options: Option<serde_json::Map<String, Value>>,
    /// Keep the design's own components as components inside the new one (a linked
    /// subassembly). Default: false: every body goes into the one new component, whatever
    /// components the design has. `flexible` keeps them too.
    #[serde(default)]
    pub structure: Option<bool>,
    /// Flexible: the design's own joints are joints here too, on this occurrence's own copy of
    /// its components, so they move by them. Default: false, which is rigid: they stay as the
    /// design was saved and it moves as one. Each occurrence is one or the other on its own
    /// (also with `reuse`). It keeps the design's components as `structure` does, and can't go
    /// with `structure: false`.
    #[serde(default)]
    pub flexible: Option<bool>,
}

/// `component.insert_design` parameters: [`InsertDesignKeys`].
#[derive(Debug)]
pub struct InsertDesignParams(pub InsertDesignKeys);

impl<'de> Deserialize<'de> for InsertDesignParams {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(d)?;
        if value.get("matrix").is_some() && value.get("to_matrix").is_some() {
            return Err(D::Error::custom(whole("give either to_matrix or matrix, not both")));
        }
        if let Some(key) = ["to_matrix", "matrix"].into_iter().find(|k| value.get(*k).is_some())
            && let Some(k) = ["translate", "axis", "angle", "origin"].into_iter().find(|k| value.get(*k).is_some())
        {
            return Err(D::Error::custom(whole(format!("give either {key} or {k}, not both"))));
        }
        let keys: InsertDesignKeys = super::path_de::deserialize_value(&value).map_err(|e| D::Error::custom(located(&e)))?;
        if keys.configuration_identity.is_some() && keys.configuration.is_none() {
            return Err(D::Error::custom(whole("`configuration_identity` requires an explicit, non-null `configuration`")));
        }
        Ok(InsertDesignParams(keys))
    }
}

impl std::ops::Deref for InsertDesignParams {
    type Target = InsertDesignKeys;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl JsonSchema for InsertDesignParams {
    fn schema_name() -> Cow<'static, str> {
        "InsertDesignParams".into()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        InsertDesignKeys::json_schema(generator)
    }
}

/// What `component.insert_design` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct InsertDesignResult {
    #[serde(flatten)]
    pub inserted: DesignInserted,
    /// When `angle` was a plain number: that it was read as radians, the turn in degrees, and
    /// how to give degrees instead.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub angle_note: Option<String>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// What an insertion made.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum DesignInserted {
    /// With `reuse`, a link to the file existed: only a new placement of its component.
    Reused {
        /// The new placement, by id.
        occurrence: u64,
        /// The linked component, by id.
        component: u64,
        /// The design's joints made here for the new occurrence, when it was asked for flexible
        /// and the design has any.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        joints: Option<usize>,
        /// What of the call the link did not take, and what did not come across.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        warnings: Vec<String>,
    },
    /// A new component, linked to the file.
    New {
        /// The new component, by id.
        component: u64,
        /// Its placement, by id.
        occurrence: Option<u64>,
        /// The component's name.
        name: String,
        /// The Import feature that holds the bodies, by id.
        feature: u64,
        /// The file as the link stores it (relative to this design's folder when it is saved).
        /// Empty when the design came from the session and has no file yet.
        path: String,
        /// The bodies the link brought in.
        bodies: Vec<String>,
        /// The same bodies, as the commands that make bodies report them.
        created_bodies: Vec<String>,
        /// What the design file gave that did not come in (such as mesh bodies).
        warnings: Vec<String>,
        /// The user parameters of the design that the link sets, by name; absent when it sets
        /// none.
        #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
        parameters: std::collections::BTreeMap<String, LinkedParameter>,
        /// The components made inside the new one for the design's own components, when it
        /// has any.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        subcomponents: Option<usize>,
        /// The design's joints made here, when the link is flexible and the design has any.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        joints: Option<usize>,
    },
}

/// A list of components, as `component.update_links` reads `components`: one to 10000, each by
/// id or name.
#[derive(Clone, Debug, PartialEq)]
pub struct ComponentList(pub Vec<ComponentRef>);

impl<'de> Deserialize<'de> for ComponentList {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let item = |v: Value| match v {
            Value::Number(n) => Ok(ComponentRef(n.to_string())),
            Value::String(s) => Ok(ComponentRef(s)),
            _ => Err(D::Error::custom(whole("`component` must be a component id or name"))),
        };
        match Value::deserialize(d)? {
            Value::Array(list) if !list.is_empty() && list.len() <= MAX_UPDATE => {
                list.into_iter().map(item).collect::<Result<_, _>>().map(ComponentList)
            }
            _ => Err(D::Error::custom(whole("`components` must be a list of component ids or names"))),
        }
    }
}

impl JsonSchema for ComponentList {
    fn schema_name() -> Cow<'static, str> {
        "ComponentList".into()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let item = generator.subschema_for::<ComponentRef>();
        json_schema!({
            "description": "Components, each by id or name.",
            "type": "array",
            "items": item,
            "minItems": 1,
            "maxItems": MAX_UPDATE
        })
    }
}

/// Read the linked designs and STEP files again and replace the bodies of the components whose file changed,
/// as one undo step. Without `component` or `components`, every linked component is read. A
/// component that is not linked is refused.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct UpdateLinksKeys {
    /// One linked component, by id or name. Not with `components`.
    #[serde(default, deserialize_with = "component", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "ComponentRef")]
    pub component: Option<ComponentRef>,
    /// Linked components, by id or name. Not with `component`. With a list, or with neither key,
    /// an update goes on past a design or STEP file it cannot read: that component keeps its bodies, is named in `failed` and
    /// gets a warning.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "ComponentList")]
    pub components: Option<ComponentList>,
    /// Allow linked designs that currently have failing features to update using their surviving
    /// solid bodies instead of refusing them, reporting those failing features in `warnings`.
    /// Default `false`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allow_failing_features: Option<bool>,
    /// A STEP part saved by a version that read an inch as 1 mm where the file writes it as a
    /// complex instance (up to 0.73.0) keeps the size it was saved with, also where its file
    /// changed. Default `false`: it gets its real size, with a warning.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keep_units: Option<bool>,
    /// For a linked design that was itself saved without the bodies of its linked designs: which
    /// of those files are read for them. `all` (the default): every file the caller may read.
    /// `folder`: only files in this design's folder or the linked design's own; a linked design
    /// reaching further is not read, and is named in `failed` or refused.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "linked_bodies_schema")]
    pub linked_bodies: Option<String>,
}

fn linked_bodies_schema(_: &mut SchemaGenerator) -> Schema {
    schemars::json_schema!({"type": "string", "enum": ["all", "folder"]})
}

/// `component.update_links`' parameters: [`UpdateLinksKeys`], with `component` and `components`
/// together refused first, as the handler does.
#[derive(Debug)]
pub struct UpdateLinksParams(pub UpdateLinksKeys);

impl<'de> Deserialize<'de> for UpdateLinksParams {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(d)?;
        if value.get("component").is_some() && value.get("components").is_some() {
            return Err(D::Error::custom(whole("give `component` or `components`, not both")));
        }
        super::path_de::deserialize_value(&value).map(UpdateLinksParams).map_err(|e| D::Error::custom(located(&e)))
    }
}

impl JsonSchema for UpdateLinksParams {
    fn schema_name() -> Cow<'static, str> {
        "UpdateLinksParams".into()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let mut schema = UpdateLinksKeys::json_schema(generator);
        schema.insert("not".into(), json!({"required": ["component", "components"]}));
        schema
    }
}

/// What `component.update_links` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct UpdateLinksResult {
    /// The components whose bodies changed, by name.
    pub updated: Vec<String>,
    /// The components read whose bodies did not change, by name.
    pub unchanged: Vec<String>,
    /// What the update noticed, also joints whose faces are gone or that no longer solve.
    pub warnings: Vec<String>,
    /// With a `components` list: the designs that could not be read.
    pub failed: Vec<LinkFailure>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// A linked design `component.update_links` could not read: its component keeps its bodies.
#[derive(Debug, Serialize, JsonSchema)]
pub struct LinkFailure {
    /// The component, by id.
    pub component: u64,
    pub name: String,
    /// Why the design could not be read.
    pub error: String,
    /// If the update would form a cycle, the source paths in order, ending at the repeated file.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cycle: Option<Vec<String>>,
}

/// Replace the source of a linked component with another saved design, for all its occurrences,
/// keeping their identities and placements, or with `occurrence` for that one only. The design is
/// read and checked before anything changes; one undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = relink_schema)]
pub struct RelinkParams {
    // Optional in the type and required in the schema (`component_and_path_required`).
    /// The linked component, by id or name.
    #[serde(default, deserialize_with = "component", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "ComponentRef")]
    pub component: Option<ComponentRef>,
    /// The saved design to link instead, `.sc` or `.json`.
    #[serde(default, deserialize_with = "path_required", skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "path_schema")]
    pub path: Option<String>,
    /// Source configuration row, by name or stable id. Omitted preserves the selection for
    /// the same source file; a different file follows its saved state. Null clears the selection.
    #[serde(default, deserialize_with = "configuration")]
    pub configuration: Option<RowRef>,
    /// The selected row's expected creation identity, or null for a legacy row.
    #[serde(default, deserialize_with = "configuration_identity")]
    #[schemars(with = "Option<u64>")]
    pub configuration_identity: Option<Option<u64>>,
    /// Values to build the design with, as `component.insert_design` takes them. Omitted keeps
    /// the link's for the same source file; null clears them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parameters: Option<serde_json::Map<String, Value>>,
    /// One of its placements, by id. When the component has other placements, only this one
    /// comes to show the design, as a placement of the component already linked to it or of a
    /// new one under the same parent, keeping its position, grounding and joints.
    #[serde(default, deserialize_with = "placement", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "u64")]
    pub occurrence: Option<u64>,
    /// `keep` (the default) leaves the body names as relinking always did (replaced only when
    /// the new source has another number of bodies); `sync` takes the new source's body names,
    /// also in the materials, appearances and features that name those bodies, and gives the
    /// linked feature the source design's name when it still has its component's. The
    /// component's own name stays yours. Not used when `occurrence` relinks one of several
    /// placements: that placement then shows a component made from the new source.
    #[serde(default, deserialize_with = "names_mode", skip_serializing_if = "Option::is_none")]
    pub names: Option<RelinkNames>,
    /// Whether the link keeps the design's own components as components inside the linked one
    /// (see `component.insert_design`). Default: as the link is.
    #[serde(default)]
    pub structure: Option<bool>,
    /// Whether its occurrences are flexible (see `component.insert_design`). Default: each as
    /// it is.
    #[serde(default)]
    pub flexible: Option<bool>,
}

/// Which names `component.relink` leaves on the linked bodies: `keep` (the names they have) or
/// `sync` (the new source's names). The variants carry no docs of their own, so the schema is a
/// plain `enum` of the two strings.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum RelinkNames {
    Keep,
    Sync,
}

/// `names`, `keep` or `sync`, with the handler's message for anything else.
fn names_mode<'de, D: Deserializer<'de>>(d: D) -> Result<Option<RelinkNames>, D::Error> {
    match Value::deserialize(d)? {
        Value::String(s) if s == "keep" => Ok(Some(RelinkNames::Keep)),
        Value::String(s) if s == "sync" => Ok(Some(RelinkNames::Sync)),
        _ => Err(D::Error::custom(whole("`names` must be \"keep\" or \"sync\""))),
    }
}

/// Change how a link keeps its linked design, reading that design again: as one component
/// (`structure: false`), or as a subassembly (its components kept) whose occurrences are each
/// rigid (moving as one, as the design was saved) or flexible (the design's joints are joints
/// here too, on that occurrence's own copy of its components). Making an occurrence rigid needs
/// no reading of the linked design; anything else reads it again. One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = component_required)]
pub struct LinkModeParams {
    // Optional in the type and required in the schema (`component_required`).
    /// The linked component, by id or name.
    #[serde(default, deserialize_with = "component", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "ComponentRef")]
    pub component: Option<ComponentRef>,
    /// One of its occurrences, by id or name: `flexible` is then for that occurrence only.
    /// Default: every occurrence.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "super::component::OccurrenceRef")]
    pub occurrence: Option<super::component::OccurrenceRef>,
    /// Keep the linked design's own components as components inside the linked one. Default:
    /// as the link is.
    #[serde(default)]
    pub structure: Option<bool>,
    /// Flexible (true) or rigid (false). Default: each occurrence as it is. Flexible needs
    /// `structure`.
    #[serde(default)]
    pub flexible: Option<bool>,
}

/// What `component.link_mode` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct LinkModeResult {
    /// The linked component, by id.
    pub component: u64,
    /// Whether the link now keeps the design's components.
    pub structure: bool,
    /// Its occurrences that are flexible now, by id. The others are rigid.
    pub flexible: Vec<u64>,
    /// The components it keeps inside the linked one.
    pub subcomponents: usize,
    /// The linked design's joints that each flexible occurrence has: 0 when none is flexible.
    pub joints: usize,
    /// What did not come across, and joints that no longer solve.
    pub warnings: Vec<String>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// What `component.relink` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RelinkResult {
    /// The component, by id: with `occurrence`, the one that placement shows now.
    pub component: u64,
    /// With `occurrence`: the component the placement showed before, by id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous_component: Option<u64>,
    /// With `occurrence`: the placement, by id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub occurrence: Option<u64>,
    /// The Import feature that holds the linked bodies, by id.
    pub feature: u64,
    /// The new file, as the link stores it.
    pub path: String,
    /// The file the link had.
    pub previous_path: String,
    /// Whether the linked bodies are not the ones the link had.
    pub geometry_changed: bool,
    /// What the new design gave that did not come in, and joints to check.
    pub warnings: Vec<String>,
    /// Joints that no longer solve, or whose resolved face became incompatible after the relink.
    pub joint_errors: Vec<JointDiagnostic>,
    /// Joints that conflict with others.
    pub joint_conflicts: Vec<JointDiagnostic>,
    /// Joints on the relinked component whose resolved origin shifted or rotated.
    pub joint_deviations: Vec<JointDeviation>,
    /// Occurrences whose solved world pose moved after the relink.
    pub moved_occurrences: Vec<MovedOccurrence>,
    /// Joints the relink removed (their part is gone, or the linked design no longer has them),
    /// with why.
    pub removed_joints: Vec<JointDiagnostic>,
    /// Motion links (couplings between two joints) the relink removed, with why.
    pub removed_motion_links: Vec<RemovedMotionLink>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// A motion link a relink removed: the two joints it coupled, by id and name, and the value of
/// each it tied (two links between the same joints tie different values).
#[derive(Debug, Serialize, JsonSchema)]
pub struct RemovedMotionLink {
    /// The driving joint, by id.
    pub a: u64,
    /// The driving value's index, as `joint.list` gives it for the link.
    pub ia: usize,
    pub a_name: String,
    /// The driven joint, by id.
    pub b: u64,
    /// The driven value's index, as `joint.list` gives it for the link.
    pub ib: usize,
    pub b_name: String,
    pub why: String,
}

/// A joint the solver reports after a relink.
#[derive(Debug, Serialize, JsonSchema)]
pub struct JointDiagnostic {
    /// The joint, by id.
    pub joint: u64,
    pub name: String,
    pub why: String,
}

/// A joint origin whose resolved face or frame moved or rotated after a relink.
#[derive(Debug, Serialize, JsonSchema)]
pub struct JointDeviation {
    /// The joint, by id.
    pub joint: u64,
    pub name: String,
    /// Which side of the joint deviated (`"a"` or `"b"`).
    pub side: String,
    /// Persistent face name on that side, when the origin references a named face.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub face: Option<String>,
    /// Distance in mm between the resolved origin before and after the relink.
    pub origin_shift_mm: f64,
    /// Angle in degrees between the resolved frame's Z axis (face normal or round axis) before and after.
    pub normal_angle_deg: f64,
    /// Whether the resolved normal/axis rotated sharply (>= 45°), indicating a likely re-binding
    /// to a different face.
    pub incompatible: bool,
}

/// An occurrence whose solved world pose changed as a result of a relink.
#[derive(Debug, Serialize, JsonSchema)]
pub struct MovedOccurrence {
    /// The occurrence, by id.
    pub occurrence: u64,
    pub name: String,
    /// World-space translation shift of the occurrence origin in mm.
    pub translation_mm: f64,
    /// World-space rotation change of the occurrence frame in degrees.
    pub rotation_deg: f64,
}

/// Break a component's link to its design file: the design's history comes in and becomes the
/// component's own (a STEP or importer link, or a design that can't be read, keeps its bodies as
/// they are, without history, and says why). One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = component_required)]
pub struct BreakLinkParams {
    // Optional in the type and required in the schema (`component_required`).
    /// The linked component, by id or name.
    #[serde(default, deserialize_with = "component", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "ComponentRef")]
    pub component: Option<ComponentRef>,
}

/// What `component.break_link` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct BreakLinkResult {
    /// The component, by id.
    pub component: u64,
    /// The file it was linked to, as the link stored it.
    pub path: String,
    /// Whether the linked design's history came in. False: the component keeps the bodies it had,
    /// without history, and `warnings` or `notices` say why.
    pub history: bool,
    /// The features that came in, by name, in timeline order.
    pub features: Vec<String>,
    /// How many subcomponents of the linked design came in with them.
    pub components: usize,
    /// The user parameters that came in, by the name they have here.
    pub parameters: Vec<String>,
    /// Those of them renamed because this design already had their name.
    pub renamed_parameters: Vec<RenamedParameter>,
    /// The links inside the linked design that were broken the same way, by file.
    pub nested_links: Vec<String>,
    /// What stayed behind or came in as it was: joints to the linked design's own bodies, STEP
    /// links that have no history.
    pub notices: Vec<String>,
    /// What went wrong or was lost: a linked file that could not be read, so its history did not
    /// come in; the joints a flexible occurrence had from its design, which Break Link removes;
    /// components the link held that can now move on their own.
    pub warnings: Vec<String>,
    /// Those of `warnings` that say a link's history did not come in (File → Package reports
    /// them apart). Not part of the reply.
    #[serde(skip)]
    #[schemars(skip)]
    pub missed: Vec<String>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// Set or clear user parameters of a linked component's design, each an expression over this
/// design's parameters. The linked bodies are worked out again with those values, and again
/// whenever one of the expressions changes value. One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = component_required)]
pub struct LinkParametersParams {
    // Optional in the type and required in the schema (`component_required`).
    /// The linked component, by id or name.
    #[serde(default, deserialize_with = "component", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "ComponentRef")]
    pub component: Option<ComponentRef>,
    /// Each user parameter of the linked design to set, by name: an expression over this
    /// design's parameters (text or a number), or `null` to give it back to the linked design.
    /// Parameters not named keep what the link gives them. Left out: nothing changes, and the
    /// reply lists what the link sets.
    #[serde(default)]
    pub set: Option<std::collections::BTreeMap<String, Value>>,
    /// Also set every user parameter of the linked design that has the name of one of this
    /// design's user parameters to that parameter; a parameter in `set` wins. Left out: as it was.
    #[serde(default)]
    pub by_name: Option<bool>,
    /// User parameters of the linked design that keep their own value although this design has
    /// one with the same name (`by_name` leaves them out); this list replaces the one the link
    /// has, `[]` keeps none. A name can't be both kept and in `set`. Left out: as it was.
    #[serde(default)]
    pub keep: Option<Vec<String>>,
    /// Take in the linked file as it is now with these settings, as Update Links does, in the
    /// same step: for a file that changed since this design read it (a parameter renamed there
    /// can't be updated with the settings the link has). Left out or false: a changed file is
    /// refused.
    #[serde(default)]
    pub update: Option<bool>,
}

/// `path` when given: a design file's path, with the handler's message for anything else.
fn path_given<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    design_path(d, "`path` must be the path of a design")
}

/// The user parameters a saved design has that a link could set, for a design about to be
/// inserted (`path`) or the design a linked component links (`component`). Reads the file;
/// changes nothing.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct DesignParametersParams {
    /// The design (`.sc`) by file path. Give this or `component`.
    #[serde(default, deserialize_with = "path_given", skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "path_schema")]
    pub path: Option<String>,
    /// A linked component, by id or name: its design, and what the link passes it now.
    #[serde(default, deserialize_with = "component", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "ComponentRef")]
    pub component: Option<ComponentRef>,
}

/// One user parameter of the design, as `component.design_parameters` lists it.
#[derive(Debug, Serialize, JsonSchema)]
pub struct DesignParameter {
    /// Its name.
    pub name: String,
    /// Its expression in the design.
    pub expression: String,
    /// Its unit (`mm`, `deg`, `in`, empty for a plain number).
    pub unit: String,
    /// Its value in the design, in mm for a length, degrees for an angle; `null` when its
    /// expression doesn't work out.
    pub value: Option<f64>,
    /// The same value in its own unit, as the Parameters window shows it.
    pub display_value: Option<f64>,
    /// Its comment.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub comment: String,
    /// The value this design would give it by name (`by_name`), in mm or degrees: absent when
    /// this design has no user parameter of that name and kind.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub here: Option<f64>,
    /// The plain value the link gives it (`component.set_link_parameters`), as stored: absent
    /// when the link gives none, or works its value out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub given: Option<String>,
}

/// What `component.design_parameters` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct DesignParametersResult {
    /// The design file read.
    pub file: String,
    /// Its number user parameters, in its own order.
    pub parameters: Vec<DesignParameter>,
    /// With `component`: whether the link takes values by name.
    pub by_name: bool,
    /// With `component`: the link's own expressions, by parameter name.
    pub set: std::collections::BTreeMap<String, String>,
    /// With `component`: the parameters it keeps at the design's own value.
    pub keep: Vec<String>,
    /// With `component`: the file changed since this design last read it, so the parameters
    /// listed are the file's as it is now, and setting them takes it in
    /// (`component.link_parameters` with `update`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub changed: bool,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// One parameter a link sets: the expression and the value it gives the linked design.
#[derive(Debug, Serialize, JsonSchema)]
pub struct LinkedParameter {
    /// The expression, over this design's parameters.
    pub expression: String,
    /// The value it gives, in mm for a length, degrees for an angle; `null` before the link
    /// was worked out with it.
    pub value: Option<f64>,
    /// Whether the link sets it by its name (`by_name`), not by an expression of its own.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub by_name: bool,
}

/// What `component.link_parameters` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct LinkParametersResult {
    /// The component, by id.
    pub component: u64,
    /// The Import feature that holds the linked bodies, by id.
    pub feature: u64,
    /// Every parameter the link sets now, by name.
    pub parameters: std::collections::BTreeMap<String, LinkedParameter>,
    /// Whether the link sets the design's parameters named as this design's (`by_name`).
    pub by_name: bool,
    /// The design's parameters that keep their own value although named as one of this
    /// design's.
    pub keep: Vec<String>,
    /// Whether the linked bodies are not the ones the link had.
    pub geometry_changed: bool,
    /// What the linked design gave that did not come in.
    pub warnings: Vec<String>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// A user parameter Break Link brought in under another name.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RenamedParameter {
    /// Its name in the linked design.
    pub from: String,
    /// Its name here.
    pub to: String,
}

/// List the linked components, or find the design file one component is made in.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct LinksParams {
    /// Only the design file this component, by id or name, is made in. A linked component gives
    /// its own link. A component that a linked design keeps inside it gives the file of the
    /// design it is linked to there, at any depth, or of the design that holds it when it is no
    /// link there; `path` is then relative to this design, and `changed` is null. Any other
    /// component gives no link. Default: every linked component.
    #[serde(default, deserialize_with = "component", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "ComponentRef")]
    pub component: Option<ComponentRef>,
}

/// What `component.links` returns: every linked component and whether its file is there.
#[derive(Debug, Serialize, JsonSchema)]
pub struct LinksResult {
    pub links: Vec<LinkInfo>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// The reader a linked file comes through, as `component.links` lists it: what Update Links asks
/// to read the file again.
#[derive(Debug, Serialize, JsonSchema)]
pub struct LinkSource {
    /// `step` for the built-in STEP reader, else an importer plugin's `plugin.entry`.
    pub format: String,
    /// The importer plugin's id; left out for a built-in reader.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plugin: Option<String>,
    /// The version of the plugin that read the file last; left out for a built-in reader.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// Plugin only: whether the plugin is installed and on, so Update Links can read the file again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub available: Option<bool>,
    /// Plugin only: the version installed now, when it differs from `version` or the plugin is off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub installed_version: Option<String>,
    /// Plugin only, when it is not available: which plugin and version the link needs, and why it
    /// can't be used. The component keeps the bodies it has.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub needs: Option<String>,
}

/// One linked component. A file that is looked for has `found` and `changed`, and a `state` and
/// a `reason` when it can't be reached; a refused one is not looked for and has `found` null, a
/// `state` and a `reason`.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum LinkInfo {
    /// The file was looked for.
    Looked {
        /// The component, by id.
        component: u64,
        name: Option<String>,
        /// The link as stored.
        path: String,
        /// Selected source configuration row id; absent when following the saved source state.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        configuration: Option<u64>,
        /// The user parameters of the design that the link sets (`component.link_parameters`),
        /// by name; absent when it sets none.
        #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
        parameters: std::collections::BTreeMap<String, LinkedParameter>,
        /// Whether the link also sets the design's parameters named as this design's.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        parameters_by_name: bool,
        /// The design's parameters that keep their own value although named as one of this
        /// design's; absent when none.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        parameters_kept: Vec<String>,
        /// What read the linked file and would read it again: `step`, or an importer plugin.
        /// Left out for a linked design.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        importer: Option<LinkSource>,
        /// The file it resolves to.
        file: String,
        /// Whether the file is there; null when that can't be told.
        found: Option<bool>,
        /// Whether the file is no longer what this design last read (`component.update_links`
        /// reads it again); null when it is not found or the link is older than this record.
        /// True also for a link that has no bodies yet: the design was saved without them and
        /// has not read the file since it opened.
        changed: Option<bool>,
        /// Whether the link keeps the design's own components as components inside this one.
        structure: bool,
        /// Its occurrences that are flexible, by id: each moves by the design's joints, which
        /// are joints here too, on its own copy of the design's components. The others are rigid.
        flexible: Vec<u64>,
        /// Why the file can't be reached: `missing`, `unreadable` or `not_allowed`. Left out
        /// when it can be read.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        state: Option<LinkState>,
        /// What to show about it. Left out with `state`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reason: Option<String>,
    },
    /// The file is on a network location that is not allowed.
    Network {
        component: u64,
        name: Option<String>,
        path: String,
        /// Selected source configuration row id; absent when following the saved source state.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        configuration: Option<u64>,
        /// What read the linked file and would read it again: `step`, or an importer plugin.
        /// Left out for a linked design.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        importer: Option<LinkSource>,
        file: String,
        /// Always null: it is not looked for.
        found: Option<bool>,
        /// The network location.
        host: String,
        /// Always `not_allowed`.
        state: LinkState,
        reason: String,
    },
    /// The path names a device.
    Device {
        component: u64,
        name: Option<String>,
        path: String,
        /// Selected source configuration row id; absent when following the saved source state.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        configuration: Option<u64>,
        /// What read the linked file and would read it again: `step`, or an importer plugin.
        /// Left out for a linked design.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        importer: Option<LinkSource>,
        file: String,
        /// Always null: it is not looked for.
        found: Option<bool>,
        /// Always `unreadable`.
        state: LinkState,
        reason: String,
    },
}

/// Move a component's history, subcomponents and their joints into a design file of its own and
/// link the component to that file, as `component.insert_design` would have made it. The
/// component must not be linked already. Anything that crosses the component's boundary is
/// refused. One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = component_and_path_required)]
pub struct ExtractParams {
    // Optional in the type and required in the schema (`component_and_path_required`).
    /// The component to extract, by id or name.
    #[serde(default, deserialize_with = "component", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "ComponentRef")]
    pub component: Option<ComponentRef>,
    /// The design file to write, a `.sc`.
    #[serde(default, deserialize_with = "path_required", skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "path_schema")]
    pub path: Option<String>,
    /// Keep the component's own subcomponents as components inside it (a linked subassembly).
    /// Default: false: every body goes into the one linked component. With true the reply names
    /// no `copies`, which `component.replace_with_link` can't link to such a link.
    #[serde(default)]
    pub structure: Option<bool>,
}

/// What `component.extract` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ExtractResult {
    /// The component, by id.
    pub component: u64,
    /// The Import feature that now holds its bodies, by id.
    pub feature: u64,
    /// The file as the link stores it.
    pub path: String,
    /// The file written.
    pub file: String,
    /// The component's bodies, by name.
    pub bodies: Vec<String>,
    /// What stays behind in this design.
    pub notices: Vec<String>,
    /// Joints to check.
    pub warnings: Vec<String>,
    /// Components that build the same bodies (see `component.replace_with_link`).
    pub copies: Vec<CopyInfo>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// A component, by id and name.
#[derive(Debug, Serialize, JsonSchema)]
pub struct CopyInfo {
    /// The component, by id.
    pub component: u64,
    pub name: Option<String>,
}

/// Find the components, not linked, whose own history builds the same bodies as a linked
/// component. The design is not changed.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = component_required)]
pub struct CopiesParams {
    // Optional in the type and required in the schema (`component_required`).
    /// The linked component, by id or name.
    #[serde(default, deserialize_with = "component", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "ComponentRef")]
    pub component: Option<ComponentRef>,
}

/// What `component.copies` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct CopiesResult {
    /// The components that build the same bodies, not linked.
    pub copies: Vec<CopyInfo>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// `component.replace_with_link`'s `components`: each by id or name; the handler reads the
/// first 1000 and ignores the rest.
#[derive(Clone, Debug, PartialEq)]
pub struct ReplaceTargets(pub Vec<ComponentRef>);

impl<'de> Deserialize<'de> for ReplaceTargets {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let item = |v: Value| match v {
            Value::Number(n) => Ok(ComponentRef(n.to_string())),
            Value::String(s) => Ok(ComponentRef(s)),
            _ => Err(D::Error::custom(whole("`component` must be a component id or name"))),
        };
        match Value::deserialize(d)? {
            Value::Array(list) => list.into_iter().take(MAX_REPLACE).map(item).collect::<Result<_, _>>().map(ReplaceTargets),
            _ => Err(D::Error::custom(whole("`components` must be a list of component ids or names"))),
        }
    }
}

impl JsonSchema for ReplaceTargets {
    fn schema_name() -> Cow<'static, str> {
        "ReplaceTargets".into()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let item = generator.subschema_for::<ComponentRef>();
        json_schema!({
            "description": "Components, each by id or name; only the first 1000 are used.",
            "type": "array",
            "items": item
        })
    }
}

/// Make components that are not linked, and build the same bodies as a linked component, more
/// placements of it: each one's history goes and its placements become placements of the linked
/// component. One is refused when its bodies are not the same as the link's. One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = replace_required)]
pub struct ReplaceWithLinkKeys {
    // The schema asks for `component` or `components`, and `with` or `path` (`replace_required`).
    /// One component to replace, by id or name.
    #[serde(default, deserialize_with = "component", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "ComponentRef")]
    pub component: Option<ComponentRef>,
    /// Components to replace, by id or name; used with `component`.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "ReplaceTargets")]
    pub components: Option<ReplaceTargets>,
    /// The linked component to place instead, by id or name.
    #[serde(default, deserialize_with = "with", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "ComponentRef")]
    pub with: Option<ComponentRef>,
    /// Without `with`: a design file (`.sc`). The component linked to it here, or else a new
    /// linked component.
    #[serde(default, deserialize_with = "with_or_path", skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "path_schema")]
    pub path: Option<String>,
}

/// `component.replace_with_link`'s parameters: [`ReplaceWithLinkKeys`], with `path` left unread
/// when `with` is given, as the handler leaves it.
#[derive(Debug)]
pub struct ReplaceWithLinkParams(pub ReplaceWithLinkKeys);

impl<'de> Deserialize<'de> for ReplaceWithLinkParams {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let mut value = Value::deserialize(d)?;
        if let Some(keys) = value.as_object_mut().filter(|o| o.contains_key("with")) {
            keys.remove("path");
        }
        super::path_de::deserialize_value(&value).map(ReplaceWithLinkParams).map_err(|e| D::Error::custom(located(&e)))
    }
}

impl JsonSchema for ReplaceWithLinkParams {
    fn schema_name() -> Cow<'static, str> {
        "ReplaceWithLinkParams".into()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        ReplaceWithLinkKeys::json_schema(generator)
    }
}

fn replace_required(schema: &mut Schema) {
    let at_least_one = |keys: [&str; 2]| json!({"anyOf": keys.map(|k| json!({"required": [k]}))});
    schema.insert("allOf".into(), json!([at_least_one(["component", "components"]), at_least_one(["with", "path"])]));
}

/// What `component.replace_with_link` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ReplaceWithLinkResult {
    /// The linked component that now has the placements, by id.
    pub component: u64,
    pub name: String,
    /// The components that went, by name.
    pub replaced: Vec<String>,
    /// Joints to check, and how many entries of an overlong `components` were ignored.
    pub warnings: Vec<String>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

#[cfg(test)]
#[path = "component_link_tests.rs"]
mod tests;

/// `component.set_link_parameters` parameters.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = component_and_parameters_required)]
pub struct SetLinkParametersParams {
    // Optional in the type and required in the schema (`component_and_parameters_required`).
    /// The linked component, by id or name.
    #[serde(default, deserialize_with = "component", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "ComponentRef")]
    pub component: Option<ComponentRef>,
    /// The new values: the design's parameter names to expressions (`{"length": "800 mm"}`).
    /// They replace the link's earlier ones; null or an empty object clears them. Values outside
    /// the limits the design declares are refused and nothing changes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parameters: Option<serde_json::Map<String, Value>>,
    /// Change only the parameters given and keep the link's other values (default false: the
    /// given ones replace them all). `parameters: {"length": "800 mm"}` with `merge: true` is a
    /// change of the part's length alone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merge: Option<bool>,
}

/// What `component.set_link_parameters` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SetLinkParametersResult {
    /// The component, by id.
    pub component: u64,
    /// The parameters the link keeps now.
    pub parameters: std::collections::BTreeMap<String, String>,
    /// What Update Links reported for the component.
    pub updated: Value,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
