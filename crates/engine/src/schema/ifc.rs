//! Contracts and result types for the commands in `cmd/ifc.rs`: `ifc.model`, `ifc.element` and
//! `ifc.property.set`, and what `doc.open` adds to its reply for an IFC file.

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// What `doc.open` says about the building model of an IFC file.
#[derive(Clone, Debug, Default, Serialize, Deserialize, JsonSchema)]
pub struct IfcOpened {
    /// How many elements the model has.
    pub elements: usize,
    /// How many storeys.
    pub storeys: usize,
    /// How many bodies are meshes.
    pub meshes: usize,
    /// How many bodies are exact solids.
    pub solids: usize,
}

/// The building model the design keeps from an IFC file: its project, site, buildings and
/// storeys, and how many elements it has of each class.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct IfcModelParams {
    /// True lists every element too. Default: false.
    #[serde(default)]
    pub elements: Option<bool>,
}

/// A storey of the building model.
#[derive(Debug, Serialize, JsonSchema)]
pub struct IfcStorey {
    pub name: String,
    /// Its elevation above the building's datum, in millimetres.
    pub elevation: f64,
    /// The building it is a storey of, by name.
    pub building: String,
    /// How many elements it holds.
    pub elements: usize,
}

/// An element in the list `ifc.model` gives.
#[derive(Debug, Serialize, JsonSchema)]
pub struct IfcElementRow {
    /// Its IFC GlobalId.
    pub id: String,
    pub name: String,
    /// Its class: wall, column, beam, member, plate, slab, roof, footing, covering, fastener,
    /// railing, stair, window, door, curtain_wall, furniture, reinforcement, distribution,
    /// assembly, part or proxy.
    pub class: String,
    /// The storey it is on; absent for one on none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub storey: Option<String>,
    /// The bodies that show it, by name; empty for one without a shape.
    pub bodies: Vec<String>,
}

/// What `ifc.model` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct IfcModelResult {
    /// The project's name.
    pub project: String,
    /// The site's name.
    pub site: String,
    /// The buildings, by name.
    pub buildings: Vec<String>,
    pub storeys: Vec<IfcStorey>,
    /// The materials, by name.
    pub materials: Vec<String>,
    /// The layered build-ups, by name: what `ifc.class.set` takes as `layer_set`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub layer_sets: Vec<String>,
    /// How many elements there are of each class.
    pub classes: BTreeMap<String, usize>,
    /// How many elements there are.
    pub count: usize,
    /// How many of them no body shows.
    pub without_bodies: usize,
    /// With `elements` only: every element.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub elements: Option<Vec<IfcElementRow>>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// What the building model says about one element: the one a body shows, or the one with a
/// GlobalId. Give `body` or `id`.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct IfcElementParams {
    /// A body of the design, by name: the element it shows.
    #[serde(default)]
    pub body: Option<String>,
    /// The element's IFC GlobalId.
    #[serde(default)]
    pub id: Option<String>,
}

/// A layer of an element's build-up.
#[derive(Debug, Serialize, JsonSchema)]
pub struct IfcLayer {
    pub material: String,
    /// In millimetres.
    pub thickness: f64,
}

/// An element's measured quantities, as the file gives them.
#[derive(Debug, Serialize, JsonSchema)]
pub struct IfcQuantities {
    /// In millimetres.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub length: Option<f64>,
    /// In square millimetres.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub area: Option<f64>,
    /// In cubic millimetres.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub volume: Option<f64>,
    /// In grams.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mass: Option<f64>,
}

/// What `ifc.element` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct IfcElementResult {
    /// Its IFC GlobalId.
    pub id: String,
    pub name: String,
    /// Its class (see `ifc.model`).
    pub class: String,
    /// Exact occurrence (e.g. IfcPipeSegment), when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entity: Option<String>,
    /// Its IFC predefined type, such as `STUD` for a member.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub predefined_type: Option<String>,
    /// The storey it is on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub storey: Option<String>,
    /// What holds it when it is on no storey: `site`, or a building by name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub held_by: Option<String>,
    /// The GlobalId of the element it is a part of.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub part_of: Option<String>,
    /// Its material, by name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub material: Option<String>,
    /// Its layered build-up, by name (see `ifc.model`'s `layer_sets`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layer_set: Option<String>,
    /// Its layered build-up, outside to inside or bottom to top.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub layers: Vec<IfcLayer>,
    /// The bodies that show it, by name.
    pub bodies: Vec<String>,
    /// Those of them the design no longer has.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub missing_bodies: Vec<String>,
    /// How many openings it has.
    pub openings: usize,
    /// Its property sets: {set: {property: value}}, a value being true or false, a number or
    /// text. Lengths, areas and volumes are in millimetres, masses in grams.
    pub properties: BTreeMap<String, BTreeMap<String, Value>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quantities: Option<IfcQuantities>,
    /// Named quantity sets without collapsing NetVolume and GrossVolume into one dimension.
    /// Lengths, areas and volumes are in millimetres, masses in grams; counts are unitless.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub quantity_sets: BTreeMap<String, BTreeMap<String, Value>>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// Set, change or remove a property of an element of the building model, in one undo step. The
/// element is the one a body shows, or the one with a GlobalId: give `body` or `id`. A value
/// that is already there makes no undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct IfcPropertySetParams {
    /// A body of the design, by name: the element it shows.
    #[serde(default)]
    pub body: Option<String>,
    /// The element's IFC GlobalId.
    #[serde(default)]
    pub id: Option<String>,
    /// The property set, such as `Pset_WallCommon`; one the element doesn't have is made. At
    /// most 255 characters.
    pub set: String,
    /// The property's name, such as `FireRating`. At most 255 characters.
    pub name: String,
    /// True or false, a number, or text of at most 4096 bytes; null removes the property (and
    /// its set, once empty). A number given to a property that holds a length, an area, a volume
    /// or a mass stays one, in millimetres or grams. Required, including when removing a
    /// property: an omitted value is an error, not a deletion.
    pub value: Value,
}

/// What `ifc.property.set` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct IfcPropertySetResult {
    /// The element's IFC GlobalId.
    pub id: String,
    pub set: String,
    pub name: String,
    /// The property's value now; null when it was removed.
    pub value: Value,
    /// False when the property already was so.
    pub changed: bool,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// Atomically replace one element's classification. Optional subtype means the STEP field is unset.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct IfcClassSetParams {
    pub id: Option<String>,
    pub body: Option<String>,
    pub schema: String,
    pub entity: String,
    pub subtype: Option<String>,
    pub object_type: Option<String>,
    /// Schema-required numeric attributes, in the IFC model's canonical units.
    #[serde(default)]
    pub required_attributes: BTreeMap<String, f64>,
    /// A material to associate with the element instead of its layer set or material; one the
    /// model lacks is added to it.
    #[serde(default)]
    pub material: Option<String>,
    /// A layer set of the model to associate with the element instead of its material.
    #[serde(default)]
    pub layer_set: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct IfcClassSetResult {
    pub id: String,
    pub entity: String,
    pub subtype: Option<String>,
    pub changed: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

#[cfg(test)]
#[path = "ifc_tests.rs"]
mod tests;
