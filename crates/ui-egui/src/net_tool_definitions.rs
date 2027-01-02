//! What the windows of the control-net tools take from the user, for the registry test of the
//! commands that open a tool ([`crate::tools::REGISTRATIONS`]): every input of the command, by the
//! row it is set in.

use solidcraft_ui_intent::NodeId;
use solidcraft_ui_intent::form::registration::{Input, Registration, Route, Visit};
use solidcraft_ui_intent::form::{Accessory, Field, GeometryPick, PickOutcome};

/// What a face picked from a list of faces may be written as.
const FACES: [&str; 5] = ["faces[][]", "faces[].x", "faces[].y", "faces[].z", "faces[].name"];

/// What every feature command takes besides its own inputs.
const COMMON: [&str; 6] = ["name", "body_name", "body_names", "body_names[]", "participants", "participants[]"];

fn node(path: &str) -> Result<NodeId, String> {
    NodeId::new(path).map_err(|e| format!("{path}: {e}"))
}

/// The window of Convert to NURBS: the faces, and nothing to set.
pub(crate) fn convert() -> Result<Registration, String> {
    let boundary = node("surface_convert_to_nurbs")?;
    let faces = node("surface_convert_to_nurbs/faces")?;
    let pick = GeometryPick {
        label: "Faces",
        prompt: "",
        help: "",
        active: false,
        filled: false,
        available: true,
        clearable: true,
        expanded: None,
        chain: None,
        listed: None,
        colour: None,
    };
    let mut picked = PickOutcome::default();
    let mut inputs = vec![
        Input { parameter: None, route: Route::PickGroup { field: faces.clone(), role: node("faces")?, parameters: &FACES } },
        Input { parameter: Some("body"), route: Route::System { reason: "the body of the picked faces" } },
    ];
    inputs.extend(COMMON.map(|key| Input { parameter: Some(key), route: Route::System { reason: "the feature's own, as every feature has" } }));
    let mode = Visit::new(boundary.clone()).resolved_pick(faces, &Field::accessory("faces", Accessory::GeometryPick(&pick, &mut picked)))?.finish(
        node("faces")?,
        &inputs,
        None,
    )?;
    Ok(Registration::Interactive { command: "surface.convert_to_nurbs", boundary, modes: vec![mode], inventory: None })
}
