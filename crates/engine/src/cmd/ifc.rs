//! IFC: a building model opened from an IFC file, what it says about its elements, and the
//! model written back.
//!
//! `doc.open` reads an IFC file ([`add_ifc`]): its elements become bodies under the storeys'
//! components, and the design keeps the file's building model (`solidcraft_doc::ifc`), each
//! element naming the bodies that show it. `ifc.model` reads the model's structure, `ifc.element`
//! what it says about one element (its class, storey, material, layers, property sets and
//! quantities), found by a body or by its GlobalId, and `ifc.property.set` sets, changes or
//! removes a property. `file.export` writes the design as an IFC file ([`export_ifc`]): every
//! element with the shape its bodies have now.

use std::collections::{BTreeMap, HashMap, HashSet};

use serde_json::{Value, json};
use solidcraft_doc::FeatureKind;
use solidcraft_doc::ifc::IfcData;
use solidcraft_ifc::{Element, IfcVersion, PValue};
use solidcraft_io::IfcBodies;

use super::CommandSpec;
use super::file::import;
use crate::params::{bad, bool_, str_};
use crate::schema::ifc::{
    IfcElementParams, IfcElementResult, IfcElementRow, IfcLayer, IfcModelParams, IfcModelResult, IfcOpened, IfcPropertySetParams,
    IfcPropertySetResult, IfcQuantities, IfcStorey,
};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

const MODEL_CONTRACT: TypedContract<IfcModelParams> = TypedContract::new();
const ELEMENT_CONTRACT: TypedContract<IfcElementParams> = TypedContract::new();
const PROPERTY_SET_CONTRACT: TypedContract<IfcPropertySetParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("ifc.model", "IFC Model", crate::checked!("ifc.model", model))
        .icon("settings")
        .noundo()
        .doc_only()
        .contract(&MODEL_CONTRACT)
        .output(output_schema_for::<IfcModelResult>)
        .params(
            "elements?: bool (default false; true lists every element) → project, site, buildings: [names], storeys: [{name, elevation (mm), \
         building, elements}], materials: [names], classes: {class: count}, count, without_bodies, elements?: [{id, name, class, storey?, \
         bodies}]. The building model a design opened from an IFC file keeps; refused for a design without one",
        ),
    CommandSpec::new("ifc.element", "IFC Properties", crate::checked!("ifc.element", element))
        .icon("settings")
        .noundo()
        .doc_only()
        .contract(&ELEMENT_CONTRACT)
        .output(output_schema_for::<IfcElementResult>)
        .params(
            "body: a body's name (the element it shows) | id: the element's IFC GlobalId → id, name, class, predefined_type?, storey?, \
         held_by? (`site` or a building's name, for one on no storey), part_of?, material?, layers?: [{material, thickness}], bodies, \
         missing_bodies?, openings, properties: {set: {property: value}}, quantities?: {length?, area?, volume?, mass?}, \
         quantity_sets?: {set: {quantity: value}} (mm, mm², mm³, g; counts unitless)",
        ),
    CommandSpec::new("ifc.property.set", "Change IFC Property", crate::checked!("ifc.property.set", property_set))
        .icon("settings")
        .doc_only()
        .contract(&PROPERTY_SET_CONTRACT)
        .output(output_schema_for::<IfcPropertySetResult>)
        .params(
            "body | id (the element, as ifc.element takes it); set: the property set (made if the element has none of that name); name: the \
         property; value: true|false, a number or text (null removes the property, and its set once empty). One undo step; a value already \
         there makes none → id, set, name, value, changed",
        ),
];

/// Longest property set or property name, in characters (an IFC label's limit).
const MAX_NAME_CHARS: usize = 255;
/// Longest text value, in bytes.
const MAX_TEXT_BYTES: usize = 4096;
/// Most property sets an element holds, and most properties a set does.
const MAX_SETS: usize = 256;
const MAX_PROPERTIES: usize = 1024;

/// Open an IFC file into the design: its elements as bodies in a new component named after the
/// file, the storeys (and elements with parts) as components below it, and the file's building
/// model kept in the design. With [`IfcBodies::Solids`] the elements the kernel can build exactly
/// are an Import feature's solids beside the mesh feature.
pub(super) fn add_ifc(s: &mut Session, path: &str, bodies: IfcBodies) -> Result<Value> {
    let named = |e: &dyn std::fmt::Display| EngineError::Other(format!("{path}: {e}"));
    let bytes = solidcraft_io::limits::read(path, solidcraft_io::limits::Kind::Step).map_err(|e| named(&e))?;
    let solidcraft_io::IfcImport { feature, mut plan, looks, step, mut solids, mut model } =
        solidcraft_io::read_ifc(&bytes, path, bodies).map_err(|e| named(&e))?;
    if !import::mesh_plan_fits(&plan) {
        // Every body in the file's own component, where it already is.
        plan.slots.clear();
        plan.places.clear();
        plan.bodies.iter_mut().for_each(|slot| *slot = None);
        solids.iter_mut().for_each(|solid| solid.slot = None);
    }
    let feature_name = feature.name.clone();
    let component_name = import::component_name(path, None);
    let tree = if plan.places.is_empty() { import::Tree::Flat(None) } else { import::Tree::Mesh(&plan) };
    let step_file = format!("{feature_name}.step");

    // The feature that makes the components: the meshes', or the solids' when everything is a solid.
    let mesh_names = feature.body_names.clone();
    let (first, placed, mesh_bodies, solid_bodies) = match (mesh_names.is_empty(), step) {
        (true, Some(step)) => {
            let read = solidcraft_kernel::step_import_shared(&step).map_err(|e| EngineError::Other(format!("import: {e}")))?;
            let kind = FeatureKind::Import {
                file: step_file,
                step: step.into(),
                components: read.tree.clone(),
                skip: Vec::new(),
                records: None,
                body_index: None,
            };
            let (id, placed) = import::add_in_component(s, kind, &feature_name, Vec::new(), &[], &[], &component_name, tree)?;
            let built = super::file::created_bodies(s, id);
            (id, placed, Vec::new(), built)
        }
        (_, step) => {
            let (id, placed) = import::add_in_component(s, feature.kind, &feature_name, feature.body_names, &[], &[], &component_name, tree)?;
            let meshes = super::file::created_bodies(s, id);
            let built = match step {
                Some(step) => {
                    let solid = import::add_step_in_component(s, placed.component, &step_file, step, &feature_name)?;
                    super::file::created_bodies(s, solid)
                }
                None => Vec::new(),
            };
            (id, placed, meshes, built)
        }
    };

    // Each body as the design names it, with the component and the look the file gives it.
    let mut renamed: HashMap<String, String> = HashMap::new();
    let mut warnings = feature.warnings;
    if mesh_bodies.len() == mesh_names.len() {
        for ((built, wanted), look) in mesh_bodies.iter().zip(&mesh_names).zip(looks) {
            if built != wanted {
                renamed.insert(wanted.clone(), built.clone());
            }
            if let Some(look) = look {
                s.doc_mut().appearances.bodies.insert(built.clone(), look);
            }
        }
    }
    // The solids come back in the order they were written; one the kernel did not read back
    // leaves the others to be told by their names.
    let in_order = solid_bodies.len() == solids.len();
    let mut placed_solids = 0usize;
    for (at, built) in solid_bodies.iter().enumerate() {
        let solid = if in_order { solids.get(at) } else { solids.iter().find(|solid| &solid.name == built) };
        let Some(solid) = solid else { continue };
        placed_solids += 1;
        if &solid.name != built {
            renamed.insert(solid.name.clone(), built.clone());
        }
        if let Some(component) = solid.slot.and_then(|slot| placed.slots.get(slot)) {
            s.doc_mut().body_components.insert(built.clone(), *component);
        }
        if let Some(look) = solid.look.clone() {
            s.doc_mut().appearances.bodies.insert(built.clone(), look);
        }
    }
    if placed_solids < solids.len() {
        warnings.push(format!("{} solids could not be read back and were left out", solids.len() - placed_solids));
    }
    if !renamed.is_empty() {
        for element in &mut model.elements {
            if let Some(name) = renamed.get(&element.source) {
                element.source.clone_from(name);
            }
            for body in element.bodies.iter_mut().chain(&mut element.cavity_bodies) {
                if let Some(name) = renamed.get(body) {
                    body.clone_from(name);
                }
            }
        }
    }
    let opened = IfcOpened { elements: model.elements.len(), storeys: model.storeys.len(), meshes: mesh_bodies.len(), solids: placed_solids };
    s.doc_mut().ifc = IfcData::new(model);
    s.refresh();

    let bodies: Vec<String> = mesh_bodies.into_iter().chain(solid_bodies).collect();
    let mut out = json!({
        "path": path,
        "feature": first,
        "name": feature_name,
        "bodies": bodies,
        "created_bodies": bodies,
        "warnings": warnings,
        "component": placed.component,
        "component_name": placed.name,
        "occurrence": placed.occurrence,
        "ifc": opened,
    });
    if placed.components > 0 {
        out["subcomponents"] = json!(placed.components);
        out["rigid_group_members"] = json!(placed.rigid_group.map(|(_, members)| members).unwrap_or(0));
    }
    Ok(out)
}

/// The IFC export: the design's building model with the shapes its bodies have now, as placed
/// (a design without a model writes each body as a proxy). Written atomically, so a failed
/// write leaves a file already there as it was.
pub(super) fn export_ifc(s: &mut Session, path: &str, version: IfcVersion, quality: solidcraft_io::MeshQuality) -> Result<Value> {
    solidcraft_io::vfs::check(path).map_err(|e| EngineError::Other(format!("{path}: {e}")))?;
    let file_name = std::path::Path::new(path).file_name().map(|x| x.to_string_lossy().to_string()).unwrap_or_else(|| format!("{}.ifc", s.doc.name));
    let world = s.world_state()?;
    let mut doc = (*s.doc).clone();
    let (bytes, warnings) = solidcraft_io::export_ifc(&mut doc, &s.model.state(), &world, version, &file_name, quality)?;
    solidcraft_io::write_atomic(std::path::Path::new(path), &bytes, false).map_err(|e| EngineError::Other(format!("{path}: {e}")))?;
    if doc.ifc_proxy_ids != s.doc.ifc_proxy_ids {
        s.doc_mut().ifc_proxy_ids = doc.ifc_proxy_ids;
    }
    reply(
        "file.export",
        crate::schema::file::ExportResult {
            path: path.to_string(),
            bytes: bytes.len(),
            format: format!("{version:?}"),
            warnings,
            ..Default::default()
        },
    )
}

fn reply<T: serde::Serialize>(cmd: &str, result: T) -> Result<Value> {
    serde_json::to_value(result).map_err(|e| bad(cmd, e.to_string()))
}

/// Why a command that reads the building model has nothing to read.
fn no_model(cmd: &str) -> EngineError {
    bad(cmd, "the design has no IFC data: it was not opened from an IFC file")
}

/// The element a command names: the one `body` shows, or the one with the GlobalId `id`.
fn named_element<'a>(s: &'a Session, p: &Value, cmd: &str) -> Result<&'a Element> {
    if s.doc.ifc.is_empty() {
        return Err(no_model(cmd));
    }
    match (str_(p, "body"), str_(p, "id")) {
        (Some(body), None) => s.doc.ifc.element_of_body(body).ok_or_else(|| {
            let known = s.model.state().bodies.iter().any(|b| b.name == body);
            bad(cmd, if known { format!("body `{body}` shows no IFC element") } else { format!("no body `{body}`") })
        }),
        (None, Some(id)) => s.doc.ifc.element(id).ok_or_else(|| bad(cmd, format!("no IFC element with the GlobalId `{id}`"))),
        _ => Err(bad(cmd, "give `body` (a body's name) or `id` (an element's GlobalId), one of them")),
    }
}

/// A property's value as a command gives it.
fn value_of(value: &PValue) -> Value {
    match value {
        PValue::Text(text) => json!(text),
        PValue::Bool(flag) => json!(flag),
        PValue::Integer(n) => json!(n),
        // A number JSON can't hold (not finite) reads as null.
        PValue::Real(x) | PValue::LengthMm(x) | PValue::AreaMm2(x) | PValue::VolumeMm3(x) | PValue::MassG(x) => json!(x),
    }
}

fn model(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "ifc.model";
    let model = s.doc.ifc.model().ok_or_else(|| no_model(cmd))?;
    let state = s.model.state();
    let built: HashSet<&str> = state.bodies.iter().map(|b| b.name.as_str()).collect();
    let shown = |e: &Element| -> Vec<String> { e.geometry_refs().into_iter().filter(|body| built.contains(body)).map(str::to_string).collect() };
    let mut classes: BTreeMap<String, usize> = BTreeMap::new();
    let mut on_storey: HashMap<&str, usize> = HashMap::new();
    let mut without_bodies = 0;
    for e in &model.elements {
        *classes.entry(e.class.as_snake().to_string()).or_default() += 1;
        if let Some(storey) = e.storey.as_deref() {
            *on_storey.entry(storey).or_default() += 1;
        }
        if !e.geometry_refs().into_iter().any(|body| built.contains(body)) {
            without_bodies += 1;
        }
    }
    let building = |at: usize| model.buildings.get(at).map(|b| b.name.clone()).unwrap_or_default();
    let elements = bool_(p, "elements").unwrap_or(false).then(|| {
        model
            .elements
            .iter()
            .map(|e| IfcElementRow {
                id: e.global_id.as_str().to_string(),
                name: e.name.clone(),
                class: e.class.as_snake().to_string(),
                storey: e.storey.clone(),
                bodies: shown(e),
            })
            .collect()
    });
    reply(
        cmd,
        IfcModelResult {
            project: model.project.name.clone(),
            site: model.site.name.clone(),
            buildings: model.buildings.iter().map(|b| b.name.clone()).collect(),
            storeys: model
                .storeys
                .iter()
                .map(|storey| IfcStorey {
                    name: storey.name.clone(),
                    elevation: storey.elevation_mm,
                    building: building(storey.building),
                    elements: on_storey.get(storey.name.as_str()).copied().unwrap_or(0),
                })
                .collect(),
            materials: model.materials.iter().map(|m| m.name.clone()).collect(),
            classes,
            count: model.elements.len(),
            without_bodies,
            elements,
            param_warnings: Vec::new(),
        },
    )
}

fn element(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "ifc.element";
    let e = named_element(s, p, cmd)?;
    let state = s.model.state();
    let built: HashSet<&str> = state.bodies.iter().map(|b| b.name.as_str()).collect();
    let (bodies, missing_bodies): (Vec<String>, Vec<String>) =
        e.geometry_refs().into_iter().map(str::to_string).partition(|body| built.contains(body.as_str()));
    let layers = e
        .layer_set
        .as_deref()
        .and_then(|name| s.doc.ifc.model()?.layer_set_named(name))
        .map(|set| set.layers.iter().map(|layer| IfcLayer { material: layer.material.clone(), thickness: layer.thickness_mm }).collect())
        .unwrap_or_default();
    let properties = e
        .psets
        .iter()
        .map(|set| (set.name.clone(), set.properties.iter().map(|property| (property.name.clone(), value_of(&property.value))).collect()))
        .collect();
    reply(
        cmd,
        IfcElementResult {
            id: e.global_id.as_str().to_string(),
            name: e.name.clone(),
            class: e.class.as_snake().to_string(),
            predefined_type: e.predefined_type.clone(),
            storey: e.storey.clone(),
            held_by: e.holder.map(|holder| match holder {
                solidcraft_ifc::Holder::Site => "site".to_string(),
                solidcraft_ifc::Holder::Building(at) => {
                    s.doc.ifc.model().and_then(|model| model.buildings.get(at)).map_or_else(|| "building".to_string(), |b| b.name.clone())
                }
            }),
            part_of: e.parent.as_ref().map(|id| id.as_str().to_string()),
            material: e.material.clone(),
            layers,
            bodies,
            missing_bodies,
            openings: e.openings.len(),
            properties,
            quantities: e.quantities.map(|q| IfcQuantities { length: q.length_mm, area: q.area_mm2, volume: q.volume_mm3, mass: q.mass_g }),
            quantity_sets: e
                .quantity_sets
                .iter()
                .map(|set| {
                    (set.name.clone(), set.quantities.iter().map(|quantity| (quantity.name.clone(), json!(quantity.value.as_number()))).collect())
                })
                .collect(),
            param_warnings: Vec::new(),
        },
    )
}

/// A set's or a property's name as the model keeps it: not empty, not long, no control characters.
fn checked_name<'a>(p: &'a Value, key: &str, cmd: &str) -> Result<&'a str> {
    let name = str_(p, key).map(str::trim).filter(|name| !name.is_empty()).ok_or_else(|| bad(cmd, format!("`{key}` must be a name")))?;
    if name.chars().count() > MAX_NAME_CHARS || name.chars().any(char::is_control) {
        return Err(bad(cmd, format!("`{key}` must be at most {MAX_NAME_CHARS} characters, without control characters")));
    }
    Ok(name)
}

/// The value a property takes from a command's `value`; `None` removes it. A number given to a
/// property that holds a measure (`was`) stays that measure.
fn new_value(value: &Value, was: Option<&PValue>, cmd: &str) -> Result<Option<PValue>> {
    let number = |x: f64| match was {
        Some(PValue::LengthMm(_)) => PValue::LengthMm(x),
        Some(PValue::AreaMm2(_)) => PValue::AreaMm2(x),
        Some(PValue::VolumeMm3(_)) => PValue::VolumeMm3(x),
        Some(PValue::MassG(_)) => PValue::MassG(x),
        _ => PValue::Real(x),
    };
    Ok(Some(match value {
        Value::Null => return Ok(None),
        Value::Bool(flag) => PValue::Bool(*flag),
        Value::String(text) if text.len() <= MAX_TEXT_BYTES && !text.chars().any(|c| c.is_control() && c != '\n') => PValue::Text(text.clone()),
        Value::String(_) => return Err(bad(cmd, format!("`value` text must be at most {MAX_TEXT_BYTES} bytes, without control characters"))),
        Value::Number(n) => match (n.as_i64(), n.as_f64(), was) {
            (Some(whole), _, None | Some(PValue::Integer(_) | PValue::Text(_) | PValue::Bool(_))) => PValue::Integer(whole),
            (_, Some(x), _) if x.is_finite() => number(x),
            _ => return Err(bad(cmd, "`value` must be a finite number")),
        },
        _ => return Err(bad(cmd, "`value` must be true or false, a number, text, or null to remove the property")),
    }))
}

fn property_set(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "ifc.property.set";
    let value = p.get("value").ok_or_else(|| bad(cmd, "`value` is required"))?;
    let (set, name) = (checked_name(p, "set", cmd)?, checked_name(p, "name", cmd)?);
    let found = named_element(s, p, cmd)?;
    let id = found.global_id.as_str().to_string();
    let mut psets = found.psets.clone();
    let at = psets.iter().position(|pset| pset.name == set);
    let was = at.and_then(|at| psets.get(at)).and_then(|pset| pset.get(name)).cloned();
    let now = new_value(value, was.as_ref(), cmd)?;
    match (&now, at.and_then(|at| psets.get_mut(at))) {
        (Some(value), Some(pset)) => {
            if was.is_none() && pset.properties.len() >= MAX_PROPERTIES {
                return Err(bad(cmd, format!("a property set holds at most {MAX_PROPERTIES} properties")));
            }
            pset.set(name, value.clone());
        }
        (Some(value), None) => {
            if psets.len() >= MAX_SETS {
                return Err(bad(cmd, format!("an element holds at most {MAX_SETS} property sets")));
            }
            let mut pset = solidcraft_ifc::PropertySet::new(set);
            pset.set(name, value.clone());
            psets.push(pset);
        }
        (None, Some(pset)) => pset.properties.retain(|property| property.name != name),
        (None, None) => {}
    }
    if now.is_none() {
        psets.retain(|pset| pset.name != set || !pset.properties.is_empty());
    }
    // Only a real change touches the design (an undo step, unsaved changes).
    let changed = was != now;
    if changed && let Some(element) = s.doc_mut().ifc.element_mut(&id) {
        element.psets = psets;
    }
    reply(
        cmd,
        IfcPropertySetResult {
            id,
            set: set.to_string(),
            name: name.to_string(),
            value: now.as_ref().map_or(Value::Null, value_of),
            changed,
            param_warnings: Vec::new(),
        },
    )
}

#[cfg(test)]
#[path = "ifc_tests.rs"]
mod tests;
