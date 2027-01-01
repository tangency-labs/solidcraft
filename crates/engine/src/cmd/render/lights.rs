//! Read-only light inspection. No host, geometry evaluation, camera or design mutation.

use cad_values::Vec3;
use serde_json::Value;
use solidcraft_doc::render_settings::{RenderSettings, RenderSetup};

use crate::params::bad;
use crate::render_lights::place;
use crate::schema::render_lights::{EditParams, EditResult, Geometry, Light, LightIdRemap};
use crate::schema::render_lights::{ListParams, ListResult, PlaceOperation, PlaceParams, PlaceResult};
use crate::{Result, Session};

pub(super) fn list(s: &mut Session, params: &Value) -> Result<Value> {
    let cmd = "render.lights.list";
    if !params.is_object() {
        return Err(bad(cmd, "expected an object"));
    }
    let request: ListParams = serde_json::from_value(params.clone()).map_err(|e| bad(cmd, e.to_string()))?;
    if params.get("setup").is_some_and(Value::is_null) || params.get("settings").is_some_and(Value::is_null) {
        return Err(bad(cmd, "setup and settings cannot be null"));
    }
    let setup = match (request.setup, request.settings) {
        (Some(_), Some(_)) => return Err(bad(cmd, "choose setup or settings, not both")),
        (Some(name), None) => {
            RenderSettings::validate_name(&name).map_err(|e| bad(cmd, e.to_string()))?;
            s.doc.render.setups.get(&name).cloned().ok_or_else(|| bad(cmd, "no saved render setup with that name"))?
        }
        (None, Some(settings)) => {
            if !settings.is_object() {
                return Err(bad(cmd, "settings must be an object"));
            }
            serde_json::from_value(settings).map_err(|e| bad(cmd, e.to_string()))?
        }
        (None, None) => RenderSetup::default(),
    };
    setup.validate().map_err(|e| bad(cmd, e.to_string()))?;
    serde_json::to_value(ListResult { lights: crate::render_lights::inspect(&setup).map_err(|e| bad(cmd, e))? }).map_err(|e| bad(cmd, e.to_string()))
}

fn canonical_id(setup: &RenderSetup, lights: &[Light], index: usize) -> Option<String> {
    lights.get(index).map(|light| {
        let kind = light.geometry.kind();
        let finite_directional = matches!(
            setup.job,
            Some(solidcraft_doc::render_settings::RenderJob::GpuPath { .. } | solidcraft_doc::render_settings::RenderJob::CpuRaytrace { .. })
        ) && kind == "directional";
        let slot = if finite_directional {
            if matches!(light.geometry, Geometry::Directional { angular_radius_rad: Some(_), .. }) {
                0
            } else {
                usize::from(lights.iter().any(|l| matches!(l.geometry, Geometry::Directional { angular_radius_rad: Some(_), .. })))
                    + lights.iter().take(index).filter(|l| matches!(l.geometry, Geometry::Directional { angular_radius_rad: None, .. })).count()
            }
        } else {
            lights
                .iter()
                .take(index)
                .filter(|prior| {
                    if matches!(kind, "point" | "spot") { matches!(prior.geometry.kind(), "point" | "spot") } else { prior.geometry.kind() == kind }
                })
                .count()
        };
        format!("{kind}:{slot}")
    })
}

fn change(s: &mut Session, params: &Value, operation: &str) -> Result<Value> {
    let command = format!("render.lights.{operation}");
    if !params.is_object() {
        return Err(bad(&command, "expected an object"));
    }
    let input: EditParams = serde_json::from_value(params.clone()).map_err(|e| bad(&command, e.to_string()))?;
    let setup = starting_setup(s, &command, &input.name, input.expected_revision, input.settings.as_ref())?;
    let edited = edit(s, &command, operation, setup, input)?;
    serde_json::to_value(edited).map_err(|e| bad(&command, e.to_string()))
}

/// The setup an edit starts from: the unsaved one given, the saved one, or the default.
fn starting_setup(s: &Session, command: &str, name: &str, expected_revision: Option<u64>, settings: Option<&Value>) -> Result<RenderSetup> {
    RenderSettings::validate_name(name).map_err(|e| bad(command, e.to_string()))?;
    if expected_revision.is_some_and(|revision| revision != s.revision) {
        return Err(bad(command, "light settings changed; refresh before editing"));
    }
    match settings {
        Some(value) if value.is_object() => serde_json::from_value::<RenderSetup>(value.clone()).map_err(|e| bad(command, e.to_string())),
        Some(_) => Err(bad(command, "settings must be an object")),
        None => Ok(s.doc.render.setups.get(name).cloned().unwrap_or_default()),
    }
}

/// Apply `operation` to `setup`'s lights and save it in the document, all or nothing.
fn edit(s: &mut Session, command: &str, operation: &str, mut setup: RenderSetup, input: EditParams) -> Result<EditResult> {
    let mut lights = crate::render_lights::inspect(&setup).map_err(|e| bad(command, e))?;
    let original_lights = lights.clone();
    let target = [setup.camera.target.x, setup.camera.target.y, setup.camera.target.z];
    let mut selected = None;
    match operation {
        "add" => {
            if input.id.is_some() {
                return Err(bad(command, "add does not accept an id"));
            }
            let mut patch = input.set.unwrap_or_default();
            if patch.kind.is_none() {
                patch.kind = Some("area".into());
            }
            let [x, y, z] = target;
            let mut light = Light {
                id: String::new(),
                name: String::new(),
                name_key: String::new(),
                number: 0,
                implicit: false,
                intensity: 1.0,
                colour: [1.0; 3],
                geometry: Geometry::Area { position_mm: [x, y - 100.0, z + 100.0], edge_u_mm: [10.0, 0.0, 0.0], edge_v_mm: [0.0, -10.0, 0.0] },
            };
            crate::render_lights::patch(&mut light, &patch, target, setup.camera.distance).map_err(|e| bad(command, e))?;
            lights.push(light);
            selected = lights.len().checked_sub(1);
        }
        "set" | "duplicate" | "remove" => {
            let id = input.id.as_deref().ok_or_else(|| bad(command, "id is required"))?;
            crate::render_lights::parse_id(id).map_err(|e| bad(command, e))?;
            let index = lights.iter().position(|light| light.id == id).ok_or_else(|| bad(command, "light no longer exists"))?;
            if operation == "remove" {
                if input.set.is_some() {
                    return Err(bad(command, "remove does not accept set"));
                }
                lights.retain(|light| light.id != id);
            } else if operation == "duplicate" {
                if input.set.is_some() {
                    return Err(bad(command, "duplicate does not accept set"));
                }
                let mut light = lights.get(index).cloned().ok_or_else(|| bad(command, "missing light"))?;
                // A new source, even when every numerical value equals its parent.
                light.id.clear();
                lights.push(light);
                selected = lights.len().checked_sub(1);
            } else {
                let patch = input.set.ok_or_else(|| bad(command, "set is required"))?;
                let light = lights.get_mut(index).ok_or_else(|| bad(command, "missing light"))?;
                if matches!(&setup.job, Some(solidcraft_doc::render_settings::RenderJob::CpuRaytrace { options, .. }) if options.path.is_none())
                    && light.geometry.kind() == "directional"
                    && patch.softness.is_some()
                {
                    return Err(bad(command, "CPU directional lights have hard shadows; softness is not supported"));
                }
                crate::render_lights::patch(light, &patch, target, setup.camera.distance).map_err(|e| bad(command, e))?;
                selected = Some(index);
            }
        }
        _ => return Err(bad(command, "unknown light operation")),
    }
    let id = selected.and_then(|index| canonical_id(&setup, &lights, index));
    let id_remap = lights
        .iter()
        .enumerate()
        .filter_map(|(index, light)| {
            original_lights
                .iter()
                .find(|before| !light.id.is_empty() && before.id == light.id)
                .and_then(|before| canonical_id(&setup, &lights, index).map(|after_id| LightIdRemap { before: before.clone(), after_id }))
        })
        .collect();
    crate::render_lights::write(&mut setup, &lights).map_err(|e| bad(command, e))?;
    let mut settings = (*s.doc.render).clone();
    settings.setups.insert(input.name.clone(), setup.clone());
    settings.validate().map_err(|e| bad(command, e.to_string()))?;
    if *s.doc.render != settings {
        s.doc_mut().render = std::sync::Arc::new(settings);
    }
    Ok(EditResult { id, id_remap, name: input.name, setup: serde_json::to_value(setup).map_err(|e| bad(command, e.to_string()))? })
}

/// Place a light by a point of the model ([`crate::render_lights::place`]).
pub(super) fn place_light(s: &mut Session, params: &Value) -> Result<Value> {
    let command = "render.lights.place";
    if !params.is_object() {
        return Err(bad(command, "expected an object"));
    }
    let input: PlaceParams = serde_json::from_value(params.clone()).map_err(|e| bad(command, e.to_string()))?;
    let setup = starting_setup(s, command, &input.name, input.expected_revision, input.settings.as_ref())?;
    setup.validate().map_err(|e| bad(command, e.to_string()))?;
    crate::render_lights::parse_id(&input.id).map_err(|e| bad(command, e))?;
    let lights = crate::render_lights::inspect(&setup).map_err(|e| bad(command, e))?;
    let mut light = lights.into_iter().find(|light| light.id == input.id).ok_or_else(|| bad(command, "light no longer exists"))?;
    for (value, low, high) in [
        (input.distance_mm, 0.001, 1e6),
        (input.width_mm, 0.000002, 2e6),
        (input.height_mm, 0.000002, 2e6),
        (input.roll_deg, -360.0, 360.0),
        (input.angle_deg, -360.0, 360.0),
    ] {
        if value.is_some_and(|v| !(low..=high).contains(&v)) {
            return Err(bad(command, "a distance, size or angle exceeds its finite bounds"));
        }
    }
    let vector = |v: [f64; 3], name: &str| {
        if v.iter().all(|v| v.is_finite() && v.abs() <= 1e9) {
            Ok(Vec3::from(v))
        } else {
            Err(bad(command, format!("{name} exceeds its finite bounds")))
        }
    };
    if light.geometry.kind() != "area" && (input.roll_deg.is_some() || input.width_mm.is_some() || input.height_mm.is_some()) {
        return Err(bad(command, "roll_deg, width_mm and height_mm need an area light"));
    }
    if light.geometry.kind() == "directional" && input.distance_mm.is_some() {
        return Err(bad(command, "a directional light has no distance"));
    }
    let shape = place::Shape { roll: input.roll_deg.map(f64::to_radians), width: input.width_mm, height: input.height_mm };
    let orbit = input.operation == PlaceOperation::Orbit;
    let (patch, contact, target) = if orbit {
        if input.picture.is_some() || input.ray.is_some() || input.distance_mm.is_some() {
            return Err(bad(command, "orbit takes target_mm, axis and angle_deg, and keeps the distance"));
        }
        let (Some(target), Some(axis), Some(angle)) = (input.target_mm, input.axis, input.angle_deg) else {
            return Err(bad(command, "orbit needs target_mm, axis and angle_deg"));
        };
        let (target, axis) = (vector(target, "target_mm")?, vector(axis, "axis")?);
        (place::orbited(&light, target, axis, angle.to_radians(), shape).map_err(|e| bad(command, e))?, None, target)
    } else {
        if input.target_mm.is_some() || input.axis.is_some() || input.angle_deg.is_some() {
            return Err(bad(command, "target_mm, axis and angle_deg are orbit's"));
        }
        if input.operation == PlaceOperation::Aim && input.distance_mm.is_some() {
            return Err(bad(command, "aim keeps the light where it is, so it takes no distance_mm"));
        }
        let (origin, direction) = match (input.picture, input.ray) {
            (Some(at), None) if at.iter().all(|v| (0.0..=1.0).contains(v)) => {
                place::sight_line(s, &setup.camera, at, [f64::from(setup.width), f64::from(setup.height)])?
            }
            (Some(_), None) => return Err(bad(command, "picture must be [x, y], each from 0 to 1")),
            (None, Some(ray)) => (vector(ray.origin_mm, "origin_mm")?, vector(ray.direction, "direction")?),
            _ => return Err(bad(command, "give picture or ray, one of them")),
        };
        let contact = place::contact(s, origin, direction)?.map_err(|why| bad(command, why.to_string()))?;
        let patch = place::placed(&light, input.operation, &contact, input.distance_mm, shape).map_err(|e| bad(command, e))?;
        let target = contact.at.point();
        (patch, Some(contact), target)
    };
    // The same numbers on a copy first: what blocks the light is asked before anything is saved.
    crate::render_lights::patch(&mut light, &patch, target.into(), setup.camera.distance).map_err(|e| bad(command, e))?;
    let blocked_by = match &contact {
        Some(contact) => place::blocked(s, &contact.at, &light)?,
        None => None,
    };
    let placement = place::describe(&light, contact.as_ref(), target, blocked_by);
    let request = EditParams { name: input.name, id: Some(input.id), settings: None, set: Some(patch), expected_revision: None };
    let edit = edit(s, command, "set", setup, request)?;
    serde_json::to_value(PlaceResult { edit, placement }).map_err(|e| bad(command, e.to_string()))
}

pub(super) fn set(s: &mut Session, p: &Value) -> Result<Value> {
    change(s, p, "set")
}
pub(super) fn add(s: &mut Session, p: &Value) -> Result<Value> {
    change(s, p, "add")
}
pub(super) fn duplicate(s: &mut Session, p: &Value) -> Result<Value> {
    change(s, p, "duplicate")
}
pub(super) fn remove(s: &mut Session, p: &Value) -> Result<Value> {
    change(s, p, "remove")
}
