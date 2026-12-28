//! A second presentation of canonical fields. Only the owning module can edit them.
//! Version one keeps the fields in the fallback group, so even a host with no
//! spatial input can address exactly the same NodeIds.

use crate::{Availability, CanvasKind, Node, NodeId, NodeKind, ValueData, ValueType};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

mod edit;
pub mod selection;
pub mod surface;
pub use edit::{Candidate, Capture, Edit, EditSession, PairEdit, PreviewTag};

pub const VERSION: u16 = 1;
pub const SURFACE_VERSION: u16 = 2;
const MAX_ENTRIES: usize = 256;

pub fn supports_version(host: Option<u16>, payload: u16) -> bool {
    matches!((host, payload), (Some(VERSION | SURFACE_VERSION), VERSION) | (Some(SURFACE_VERSION), SURFACE_VERSION))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Unit {
    Millimetres,
    Radians,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Authority {
    Input,
    Linked { driver: NodeId },
    Result,
}

/// The canonical Value node supplies revision, availability, value and commit policy.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Binding {
    pub field: NodeId,
    pub unit: Unit,
    pub authority: Authority,
    pub min: Option<f64>,
    pub max: Option<f64>,
}

impl Binding {
    pub fn accepts(&self, value: f64) -> bool {
        value.is_finite() && self.min.is_none_or(|min| min.is_finite() && value >= min) && self.max.is_none_or(|max| max.is_finite() && value <= max)
    }

    pub fn length(field: NodeId) -> Self {
        Self { field, unit: Unit::Millimetres, authority: Authority::Input, min: None, max: None }
    }

    pub fn angle(field: NodeId) -> Self {
        Self { unit: Unit::Radians, ..Self::length(field) }
    }
}

/// Named frame evaluated by the tool. A support does not become a world axis
/// just because its orientation happens to coincide with one.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Frame {
    World,
    Support(NodeId),
    Construction(NodeId),
    Joint(NodeId),
    View,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Datum {
    pub reference: NodeId,
    pub frame: Frame,
    pub origin_mm: [f64; 3],
}

impl Datum {
    /// A joint's own reference anchors both its rest offsets and its motion.
    pub fn joint(reference: NodeId, origin_mm: [f64; 3]) -> Self {
        Self { frame: Frame::Joint(reference.clone()), reference, origin_mm }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TurnDomain {
    Sweep,
    Orientation,
    Accumulated,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Motion {
    Span { length: NodeId, direction: [f64; 3] },
    Turn { angle: NodeId, axis: [f64; 3], domain: TurnDomain },
    Surface(Box<surface::Motion>),
    Translate { offsets: [NodeId; 2], directions: [[f64; 3]; 2] },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Operation {
    pub id: NodeId,
    pub datum: Datum,
    pub motion: Motion,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ManipulationSet {
    #[schemars(range(min = 1, max = 2))]
    pub version: u16,
    #[schemars(length(min = 1, max = 256))]
    pub bindings: Vec<Binding>,
    #[schemars(length(min = 1, max = 256))]
    pub operations: Vec<Operation>,
}

impl ManipulationSet {
    pub fn driver(&self, field: &NodeId, unit: Unit) -> Option<&Binding> {
        self.bindings.iter().find(|b| &b.field == field && b.unit == unit && b.authority == Authority::Input)
    }

    pub fn new(bindings: Vec<Binding>, operations: Vec<Operation>) -> Self {
        let version = if operations.iter().any(|op| matches!(op.motion, Motion::Surface(_))) { SURFACE_VERSION } else { VERSION };
        Self { version, bindings, operations }
    }

    pub fn canvas(self, fallback: Node) -> Result<NodeKind, String> {
        self.check(&fallback)?;
        let data = serde_json::to_value(self).map_err(|e| e.to_string())?;
        Ok(NodeKind::Canvas { kind: CanvasKind::ManipulationSet, data, fallback: Box::new(fallback) })
    }

    /// Check wire data against its actual fallback before exposing any writable target.
    pub fn decode(data: &serde_json::Value, fallback: &Node) -> Result<Self, String> {
        for key in ["bindings", "operations"] {
            if data[key].as_array().is_none_or(|items| items.len() > MAX_ENTRIES) {
                return Err(format!("invalid {key} list"));
            }
        }
        let set = Self::deserialize(data).map_err(|e| e.to_string())?;
        set.check(fallback)?;
        Ok(set)
    }

    /// Validate identities that only become available on the enclosing canvas.
    pub fn decode_canvas(canvas: &NodeId, data: &serde_json::Value, fallback: &Node) -> Result<Self, String> {
        let set = Self::decode(data, fallback)?;
        if canvas == &fallback.id || fallback.children().any(|child| &child.id == canvas) || set.operations.iter().any(|op| &op.id == canvas) {
            return Err(format!("duplicate canvas ID {canvas}"));
        }
        Ok(set)
    }

    fn check(&self, fallback: &Node) -> Result<(), String> {
        if !matches!(self.version, VERSION | SURFACE_VERSION)
            || !(1..=MAX_ENTRIES).contains(&self.bindings.len())
            || !(1..=MAX_ENTRIES).contains(&self.operations.len())
        {
            return Err("unsupported manipulation version or size".into());
        }
        let NodeKind::Group { children, .. } = &fallback.kind else {
            return Err("expected a fallback field group".into());
        };
        let bindings = checked_fields(&self.bindings, children)?;
        let mut ids = BTreeSet::from([&fallback.id]);
        for child in children {
            if !ids.insert(&child.id) {
                return Err(format!("duplicate field {}", child.id));
            }
        }
        let mut writes = BTreeSet::new();
        let mut exact_actions = BTreeSet::new();
        for op in &self.operations {
            if !ids.insert(&op.id) {
                return Err(format!("duplicate operation {}", op.id));
            }
            if !op.datum.origin_mm.iter().all(|v| v.is_finite()) {
                return Err(format!("invalid origin at {}", op.id));
            }
            let mut driver = |field: &NodeId, unit: Unit, direction: &[f64; 3]| {
                if !direction.iter().all(|v| v.is_finite()) || *direction == [0.0; 3] {
                    return Err(format!("invalid direction at {}", op.id));
                }
                if !bindings.get(field).is_some_and(|b| b.binding.unit == unit && b.binding.authority == Authority::Input)
                    || !writes.insert(field.clone())
                {
                    return Err(format!("missing, incompatible or repeated driver {field}"));
                }
                Ok(())
            };
            match &op.motion {
                Motion::Span { length, direction } => driver(length, Unit::Millimetres, direction)?,
                Motion::Turn { angle, axis, .. } => driver(angle, Unit::Radians, axis)?,
                Motion::Surface(surface) => {
                    let field = &surface.binding.support;
                    let pick = children.iter().find(|child| &child.id == field);
                    let actions = surface.binding.actions(surface.recipe.revision.draft).map_err(|e| e.to_string())?;
                    if actions[0] == actions[1]
                        || !actions.iter().all(|id| {
                            id.first_segment() == op.id.first_segment()
                                && exact_actions.insert(id.clone())
                                && children.iter().any(|child| {
                                    &child.id == id
                                        && matches!(&child.kind, NodeKind::Action(action) if action.availability == Availability::Enabled
                                            && !action.busy && matches!(action.action, crate::ActionRef::Ui(_)))
                                })
                        })
                    {
                        return Err(format!("invalid exact surface actions at {}", op.id));
                    }
                    if self.version != SURFACE_VERSION
                        || !surface.is_valid()
                        || !matches!(&op.datum.frame, Frame::Support(face) if face == &surface.recipe.support.face)
                        || field.first_segment() != op.id.first_segment()
                        || !matches!(pick.map(|node| &node.kind), Some(NodeKind::Value(value))
                            if value.label.is_some()
                                && value.revision == surface.recipe.revision.draft
                                && value.availability == Availability::Enabled
                                && matches!(&value.ty, ValueType::Choice { options, cardinality: crate::Cardinality::One }
                                    if options.len() == surface.transitions.len() + 1
                                        && options.iter().enumerate().all(|(i, opt)| opt.id == i.to_string() && opt.availability == Availability::Enabled))
                                && matches!(&value.value, ValueData::Choice(ids) if ids.as_slice() == ["0"]))
                    {
                        return Err(format!("invalid surface binding at {}", op.id));
                    }
                    for coordinate in &surface.binding.coordinates {
                        driver(coordinate, Unit::Millimetres, &[1., 0., 0.])?;
                        let Some(NodeKind::Value(value)) = children.iter().find(|node| &node.id == coordinate).map(|node| &node.kind) else {
                            return Err(format!("missing surface coordinate {coordinate}"));
                        };
                        if value.revision != surface.recipe.revision.draft {
                            return Err(format!("stale surface coordinate {coordinate}"));
                        }
                    }
                    if !writes.insert(field.clone()) {
                        return Err(format!("repeated support picker {field}"));
                    }
                }
                Motion::Translate { offsets, directions } => {
                    driver(&offsets[0], Unit::Millimetres, &directions[0])?;
                    driver(&offsets[1], Unit::Millimetres, &directions[1])?;
                    // Use the resolver's basis test before advertising a plane to any host.
                    let [Some(u), Some(v)] = directions.map(cad_geom::affine::directed_unit) else {
                        return Err(format!("invalid basis at {}", op.id));
                    };
                    if cad_geom::frame::frame(u, v).is_none() {
                        return Err(format!("collinear translation axes at {}", op.id));
                    }
                }
            }
        }
        Ok(())
    }
}

#[derive(Clone, Copy)]
struct Bound<'a> {
    binding: &'a Binding,
    node: &'a Node,
    driver: Option<&'a Node>,
}

/// A selection may show only readouts, without a manipulation operation.
/// Both projections must agree on field identity, units and write authority.
fn checked_fields<'a>(bindings: &'a [Binding], children: &'a [Node]) -> Result<BTreeMap<&'a NodeId, Bound<'a>>, String> {
    let mut fields = BTreeMap::new();
    for child in children {
        if fields.insert(&child.id, child).is_some() {
            return Err(format!("duplicate field {}", child.id));
        }
    }
    let mut revision = None;
    let mut index = BTreeMap::new();
    for binding in bindings {
        let id = &binding.field;
        let node = *fields.get(id).ok_or_else(|| format!("missing field {id}"))?;
        let NodeKind::Value(value) = &node.kind else { return Err(format!("missing field {id}")) };
        let driver = (binding.authority == Authority::Input).then_some(node);
        if index.insert(id, Bound { binding, node, driver }).is_some() {
            return Err(format!("duplicate binding {id}"));
        }
        let current = match (binding.unit, &value.ty, &value.value) {
            (Unit::Millimetres, ValueType::Length, ValueData::Length(n)) | (Unit::Radians, ValueType::Angle, ValueData::Angle(n)) => *n,
            _ => return Err(format!("wrong unit for {id}")),
        };
        if value.label.is_none()
            || !matches!(
                (&binding.authority, &value.availability),
                (Authority::Input, Availability::Enabled) | (Authority::Linked { .. } | Authority::Result, Availability::Disabled(_))
            )
        {
            return Err(format!("unlabelled or incompatible fallback for {id}"));
        }
        if binding.authority == Authority::Input && revision.replace(value.revision).is_some_and(|r| r != value.revision) {
            return Err("inconsistent driver revisions".into());
        }
        if !binding.accepts(current) {
            return Err(format!("invalid limits for {id}"));
        }
    }
    // Resolve each chain once. A large sketch may share a driver across
    // many intervals. A repeated link cannot exceed the number of fields.
    let mut path = Vec::new();
    for binding in bindings {
        if !matches!(binding.authority, Authority::Linked { .. }) {
            continue;
        }
        let mut id = &binding.field;
        let driver = loop {
            let current = *index.get(id).ok_or_else(|| format!("missing driver {id}"))?;
            if current.binding.unit != binding.unit || current.binding.authority == Authority::Result {
                return Err(format!("invalid driver {id}"));
            }
            if let Some(driver) = current.driver {
                break driver;
            }
            if path.len() >= index.len() {
                return Err(format!("cyclic link at {id}"));
            }
            path.push(id);
            let Authority::Linked { driver } = &current.binding.authority else { return Err(format!("missing driver {id}")) };
            id = driver;
        };
        for link in path.drain(..) {
            if let Some(current) = index.get_mut(link) {
                current.driver = Some(driver);
            }
        }
    }
    Ok(index)
}
