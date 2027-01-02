//! What the window of Split at Knot takes from the user, for the registry test of the commands that
//! open a tool ([`crate::tools::REGISTRATIONS`]): every input of the command, by the row it is set
//! in. The rows themselves are [`crate::dialogs_split_at_knot::rows`].

use solidcraft_ui_intent::NodeId;
use solidcraft_ui_intent::form::registration::{Input, Registration, Route, Visit};
use solidcraft_ui_intent::form::{Accessory, Field, GeometryPick, PickOutcome};

use crate::face_knots::DIRECTIONS;

/// What the picked face may be written as.
const FACE: [&str; 5] = ["face[]", "face.x", "face.y", "face.z", "face.name"];

/// What every feature command takes besides its own inputs.
const COMMON: [&str; 6] = ["name", "body_name", "body_names", "body_names[]", "participants", "participants[]"];

fn node(path: &str) -> Result<NodeId, String> {
    NodeId::new(path).map_err(|e| format!("{path}: {e}"))
}

/// The window of Split at Knot.
pub(crate) fn window() -> Result<Registration, String> {
    let boundary = node("surface_split_at_knot")?;
    let face = node("surface_split_at_knot/face")?;
    let pick = GeometryPick {
        label: "Face",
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
    let (mut picked, mut direction, mut position) = (PickOutcome::default(), 0, String::new());
    let labels = DIRECTIONS.map(|(label, _)| label);
    let rows =
        [Field::segments("split_direction", "Direction", &mut direction, &labels, &[]), Field::text("split_position", "Position", &mut position, "")];
    let mut inputs = vec![
        Input { parameter: None, route: Route::PickGroup { field: face.clone(), role: node("face")?, parameters: &FACE } },
        Input { parameter: Some("body"), route: Route::System { reason: "the body of the picked face" } },
        Input { parameter: Some("direction"), route: Route::Panel(node("surface_split_at_knot/split_direction")?) },
        Input { parameter: Some("value"), route: Route::Panel(node("surface_split_at_knot/split_position")?) },
    ];
    inputs.extend(COMMON.map(|key| Input { parameter: Some(key), route: Route::System { reason: "the feature's own, as every feature has" } }));
    let mode = Visit::new(boundary.clone())
        .resolved_pick(face, &Field::accessory("face", Accessory::GeometryPick(&pick, &mut picked)))?
        .batch(&rows)?
        .finish(node("face")?, &inputs, None)?;
    Ok(Registration::Interactive { command: "surface.split_at_knot", boundary, modes: vec![mode], inventory: None })
}
