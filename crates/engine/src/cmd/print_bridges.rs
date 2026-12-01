//! Print bridges (#21070): the one-layer floors that let a slicer bridge a hole that would
//! print unsupported, found on the exact geometry along the design's print direction and kept
//! as print intent: apart from the features, so no body ever changes. An export of STL or 3MF
//! adds them to its own copy of the bodies ([`with_bridges`]); STEP and the design file never
//! hold them.
//!
//! - `intent.print_bridges.detect`: the holes the search finds now (read-only).
//! - `intent.print_bridges.list`: those, and the saved choices whose hole is gone (read-only).
//! - `intent.print_bridges.set`: one hole to auto, on, off, or the next of those.
//! - `intent.print_settings.set`: the print direction and the layer height.

use serde_json::Value;
use solidcraft_doc::{BridgeFinding, BridgeState, ModelBody, ModelState, PrintIntent};
use solidcraft_kernel::api::hole_stacks::Kind;

use super::CommandSpec;
use crate::params::{bad, string_list};
use crate::schema::print_bridges::{BridgeKindOut, BridgeOut, BridgesResult, SetResult, SettingsResult};
use crate::{EngineError, Result, Session};

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("intent.print_bridges.detect", "Find Print Bridges", crate::checked!("intent.print_bridges.detect", detect))
        .icon("print_face")
        .noundo()
        .read_only()
        .contract(&DETECT_CONTRACT)
        .output(crate::schema::output_schema_for::<BridgesResult>)
        .params("bodies?: name | [names] (default every solid body) → {direction, layer_height, bridges: [{body, kind: step|roof, face?, wall, state: auto|on|off, detected, active, at?, radius_mm?}], active}: the holes that would print unsupported along the design's print direction, on the exact geometry: a planar step facing down with a smaller hole continuing upward from it (a counterbore printed upside down, a hole opening onto a ledge above), and the round roof of a horizontal hole. Each is held by the persistent name of its hole wall; state is the user's choice (intent.print_bridges.set), active is whether an STL or 3MF export adds its one-layer floor. Read-only"),
    CommandSpec::new("intent.print_bridges.list", "List Print Bridges", crate::checked!("intent.print_bridges.list", list))
        .icon("print_face")
        .noundo()
        .read_only()
        .contract(&LIST_CONTRACT)
        .output(crate::schema::output_schema_for::<BridgesResult>)
        .params("→ as intent.print_bridges.detect for every body, and the saved choices whose hole is no longer found (detected: false, active: false: the face is gone, or no longer needs a floor). Read-only"),
    CommandSpec::new("intent.print_bridges.set", "Print Bridges", crate::checked!("intent.print_bridges.set", set))
        .icon("print_face")
        .at("SOLID", "INSPECT")
        .contract(&SET_CONTRACT)
        .output(crate::schema::output_schema_for::<SetResult>)
        .params("body; wall?: the hole wall's persistent name | point?: [x, y, z] on the hole's wall, its step face or the circle between them, in mm; state?: auto | on | off | toggle (default toggle: auto, off, on, auto) → {bridge}: auto follows the search, on adds the floor wherever the search finds the hole, off never adds it. Saved in the design as print intent, held by the exact face name so it follows edits that keep the face. The body's shape never changes. Undoable"),
    CommandSpec::new("intent.print_settings.set", "Print Settings", crate::checked!("intent.print_settings.set", settings))
        .icon("print_face")
        .contract(&SETTINGS_CONTRACT)
        .output(crate::schema::output_schema_for::<SettingsResult>)
        .params("direction?: [x, y, z] (the layers stack along it, up when printing; any non-zero length; default +Z for a new design); layer_height?: mm, 0.01 to 5 (default 0.2) → {direction, layer_height}: the print direction and the thickness of the floors an export adds. Saved in the design. Undoable"),
];

const DETECT_CONTRACT: crate::schema::TypedContract<crate::schema::print_bridges::DetectParams> = crate::schema::TypedContract::new();
const LIST_CONTRACT: crate::schema::TypedContract<crate::schema::print_bridges::ListParams> = crate::schema::TypedContract::new();
const SET_CONTRACT: crate::schema::TypedContract<crate::schema::print_bridges::SetParams> = crate::schema::TypedContract::new();
const SETTINGS_CONTRACT: crate::schema::TypedContract<crate::schema::print_bridges::SettingsParams> = crate::schema::TypedContract::new();

/// Millimetres to a nanometre (and no negative zero): readable output.
fn round(x: f64) -> f64 {
    (x * 1e6).round() / 1e6 + 0.0
}

fn out(f: &BridgeFinding) -> BridgeOut {
    BridgeOut {
        body: f.instance.clone(),
        kind: f.shape.as_ref().map(|x| match x.kind {
            Kind::Step => BridgeKindOut::Step,
            Kind::Roof => BridgeKindOut::Roof,
        }),
        face: f.face.clone(),
        wall: f.wall.clone(),
        state: f.state.name().to_string(),
        detected: f.detected,
        active: f.active,
        at: f.shape.as_ref().map(|x| [round(x.plane.origin.x), round(x.plane.origin.y), round(x.plane.origin.z)]),
        radius_mm: f.shape.as_ref().map(|x| round(x.radius)),
    }
}

fn result(s: &Session, found: &[BridgeFinding]) -> BridgesResult {
    let intent = &s.doc.print_intent;
    BridgesResult {
        direction: intent.direction,
        layer_height: intent.layer_height,
        bridges: found.iter().map(out).collect(),
        active: found.iter().filter(|f| f.active).count(),
        param_warnings: Vec::new(),
    }
}

fn reply<T: serde::Serialize>(r: T) -> Result<Value> {
    serde_json::to_value(r).map_err(|e| EngineError::Other(e.to_string()))
}

fn report(s: &Session, cmd: &str, state: &ModelState) -> Result<Vec<BridgeFinding>> {
    s.doc.print_bridge_report(state).map_err(|e| bad(cmd, e.to_string()))
}

fn detect(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "intent.print_bridges.detect";
    let names = string_list(cmd, p, "bodies")?;
    let world = s.world_state()?;
    for name in &names {
        if world.body(name).is_none() {
            return Err(bad(cmd, format!("no body `{name}`")));
        }
    }
    let found: Vec<BridgeFinding> =
        report(s, cmd, &world)?.into_iter().filter(|f| f.detected && (names.is_empty() || names.contains(&f.instance))).collect();
    reply(result(s, &found))
}

fn list(s: &mut Session, _p: &Value) -> Result<Value> {
    let cmd = "intent.print_bridges.list";
    let world = s.world_state()?;
    let found = report(s, cmd, &world)?;
    reply(result(s, &found))
}

fn set(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "intent.print_bridges.set";
    let name = crate::params::str_(p, "body").ok_or_else(|| bad(cmd, "give `body`"))?;
    let world = s.world_state()?;
    let body = world.body(name).ok_or_else(|| bad(cmd, format!("no body `{name}`")))?;
    let key = body.definition_name().to_string();
    let found = report(s, cmd, &world)?;
    let wall = crate::params::str_(p, "wall");
    let at = match p.get("point") {
        None | Some(Value::Null) => None,
        Some(v) => Some(crate::params::vec3(v).ok_or_else(|| bad(cmd, "`point` must be [x, y, z] of numbers"))?),
    };
    let target = match (wall, at) {
        (Some(wall), None) => found.iter().find(|f| f.body == key && f.wall == wall),
        (None, Some(point)) => {
            // The faces that hold the point, decided on the exact faces: a pick on the circle where
            // the wall meets the step lands on both.
            let mut faces = solidcraft_doc::appearance::faces_within(body, point, 1e-3 * (1.0 + body.body.size()));
            faces.extend(solidcraft_doc::appearance::face_index_at(body, point));
            found.iter().find(|f| {
                f.instance == name && f.shape.as_ref().is_some_and(|x| faces.contains(&x.wall) || (x.kind == Kind::Step && faces.contains(&x.face)))
            })
        }
        _ => return Err(bad(cmd, "give `wall` or `point`, one of them")),
    }
    .ok_or_else(|| bad(cmd, "no print bridge there: the search finds no hole that would print unsupported at that face"))?;
    let next = match crate::params::str_(p, "state").unwrap_or("toggle") {
        "toggle" => target.state.next(),
        other => BridgeState::parse(other).ok_or_else(|| bad(cmd, "`state` must be auto, on, off or toggle"))?,
    };
    let (wall, face) = (target.wall.clone(), target.face.clone());
    s.doc_mut().set_print_bridge(&key, &wall, &face, next).map_err(|e| bad(cmd, e.to_string()))?;
    let world = s.world_state()?;
    let now = report(s, cmd, &world)?;
    let bridge = now.iter().find(|f| f.body == key && f.wall == wall).map(out).ok_or_else(|| bad(cmd, "the print bridge is gone"))?;
    reply(SetResult { bridge, param_warnings: Vec::new() })
}

fn settings(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "intent.print_settings.set";
    let direction = match p.get("direction") {
        None | Some(Value::Null) => None,
        Some(v) => {
            let d = crate::params::vec3(v).ok_or_else(|| bad(cmd, "`direction` must be [x, y, z] of numbers"))?;
            Some([d.x, d.y, d.z])
        }
    };
    let layer = match p.get("layer_height") {
        None | Some(Value::Null) => None,
        Some(v) => Some(v.as_f64().and_then(crate::params::finite).ok_or_else(|| bad(cmd, "`layer_height` must be a number of mm"))?),
    };
    let was = s.doc.print_intent.clone();
    let (direction, layer) = (direction.unwrap_or(was.direction), layer.unwrap_or(was.layer_height));
    PrintIntent::check(direction, layer).map_err(|e| bad(cmd, e.to_string()))?;
    let intent = &mut s.doc_mut().print_intent;
    intent.direction = direction;
    intent.layer_height = layer;
    reply(SettingsResult { direction, layer_height: layer, param_warnings: Vec::new() })
}

/// What [`with_bridges`] did for an export.
#[derive(Debug, Default)]
pub(super) struct Added {
    /// The bodies the export now also writes: one floor each, in the file's own copy.
    pub names: Vec<String>,
    /// What was left out and why.
    pub warnings: Vec<String>,
}

/// Add the one-layer floors of the design's active print bridges to `state`, the export's own
/// copy of the model: a disc or strip of the layer height at each step or roof, as a body named
/// `Print bridge N`. `want` is the export's `print_bridges` option: `Some(false)` adds none,
/// `Some(true)` and `None` add the active ones (`None` is the default: a design with none active
/// gets nothing). `bodies` is the export's body list (empty: all); the floors of listed bodies are
/// added to it by the caller through [`Added::names`]. The design is not touched.
pub(super) fn with_bridges(s: &Session, state: &mut ModelState, bodies: &[String], want: Option<bool>) -> Result<Added> {
    let mut added = Added::default();
    if want == Some(false) {
        return Ok(added);
    }
    let found = s.doc.print_bridge_report(state).map_err(|e| EngineError::Other(e.to_string()))?;
    let layer = s.doc.print_intent.layer_height;
    let mut floors: Vec<(String, u64, solidcraft_kernel::Body)> = Vec::new();
    for f in found.iter().filter(|f| f.active && (bodies.is_empty() || bodies.contains(&f.instance))) {
        let Some(shape) = &f.shape else { continue };
        if shape.room.is_some_and(|room| layer >= room) {
            added.warnings.push(format!(
                "`{}`: no print bridge in the horizontal hole at `{}`: the layer height {layer} mm does not fit inside it ({} mm of room)",
                f.instance,
                f.wall,
                round(shape.room.unwrap_or_default())
            ));
            continue;
        }
        let feature = state.bodies.iter().find(|b| b.name == f.instance).map_or(0, |b| b.feature);
        match solidcraft_kernel::extrude(&shape.plane, std::slice::from_ref(&shape.profile), 0.0, layer) {
            Ok(made) => {
                for body in made {
                    floors.push((f.instance.clone(), feature, body));
                }
            }
            Err(e) => added.warnings.push(format!("`{}`: no print bridge at `{}`: {e}", f.instance, f.wall)),
        }
    }
    for (n, (_, feature, body)) in floors.into_iter().enumerate() {
        let name = format!("Print bridge {}", n + 1);
        added.names.push(name.clone());
        state.bodies.push(ModelBody::new(name, body, feature));
    }
    Ok(added)
}


#[cfg(test)]
#[path = "print_bridges_tests.rs"]
mod tests;
