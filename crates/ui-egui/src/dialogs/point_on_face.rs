//! The rows of Point Projected To Face (#36619), and its definition for the tool registry.

use crate::tool_form::{Accessory, Field};
use solidcraft_ui_intent::NodeId;
use solidcraft_ui_intent::form::registration::{Input, Mode, Registration, Route};
use solidcraft_ui_intent::form::{GeometryPick, PickOutcome};
use solidcraft_ui_text::tr;

const COMMAND: &str = "construct.point.on_face";
const PROJECT: &str = "construct_project";
/// The row a point at a crossing has too.
const PLACE: &str = "construct_crossing";
/// The pick rows, named as the dialog numbers its inputs.
const PICKS: [(&str, &str); 2] = [("pick_0", "point"), ("pick_1", "face")];
/// Each way a reference to geometry can be given.
const REFERENCE: [&str; 9] = ["", ".type", ".sketch", ".curve", ".point", ".plane", ".plane.normal[]", ".axis", ".construct_point"];
/// The points and directions among them, each an array or `x`, `y` and `z`.
const VECTORS: [&str; 8] = [".face", ".edge", ".vertex", ".point", ".plane.origin", ".plane.x_dir", ".plane.y_dir", ".plane.normal"];
/// A saved place, besides its number.
const SAVED_PLACE: [&str; 6] = ["crossing.at[]", "crossing.along[]", "crossing.across[]", "crossing.place", "crossing.of", "crossing.facing[][]"];

pub(super) fn ways() -> [&'static str; 2] {
    [tr!("ui.construct_place.nearest"), tr!("ui.construct_place.sketch_normal")]
}

/// To the nearest place, or along the normal of the point's sketch.
pub(super) fn project_field<'a>(way: &'a mut usize, ways: &'a [&'a str]) -> Field<'a> {
    Field::choice(PROJECT, tr!("ui.construct_place.direction"), way, ways)
}

/// Which of the places on the face, or of the crossings of two picks.
pub(super) fn place_field<'a>(on_face: bool, place: &'a mut usize, places: &'a [&'a str]) -> Field<'a> {
    Field::choice(PLACE, if on_face { tr!("ui.construct_place") } else { tr!("ui.construct_crossing") }, place, places)
}

/// The inputs a pick can stand for.
fn reference(parameter: &str) -> Vec<String> {
    let whole = REFERENCE.iter().map(|part| format!("{parameter}{part}"));
    let vectors = VECTORS.iter().flat_map(|part| ["[]", ".x", ".y", ".z"].map(|component| format!("{parameter}{part}{component}")));
    let mut all: Vec<String> = whole.chain(vectors).collect();
    all.sort_unstable();
    all.dedup();
    all
}

pub(crate) fn definition() -> Result<Registration, String> {
    let id = |path: &str| NodeId::new(path).map_err(|e| e.to_string());
    let field = |name: &str| id(&format!("tool/{name}"));
    let boundary = id("tool")?;
    let picks = PICKS.map(|(_, label)| GeometryPick {
        label,
        prompt: "",
        help: "",
        active: false,
        filled: false,
        available: true,
        clearable: false,
        expanded: None,
        chain: None,
        listed: None,
        colour: None,
    });
    let mut outcomes = [PickOutcome::default(), PickOutcome::default()];
    let (mut way, mut place, mut name) = (0, 0, String::new());
    let (ways, places) = (ways(), [tr!("ui.construct_place.nearest")]);
    let mut fields = Vec::new();
    for (((row, _), pick), outcome) in PICKS.iter().zip(&picks).zip(&mut outcomes) {
        fields.push(Field::accessory(row, Accessory::GeometryPick(pick, outcome)));
    }
    fields.push(project_field(&mut way, &ways));
    fields.push(place_field(true, &mut place, &places));
    fields.push(Field::text("name", "Name", &mut name, ""));

    let references = PICKS.map(|(_, parameter)| reference(parameter));
    let references: Vec<Vec<&str>> = references.iter().map(|all| all.iter().map(String::as_str).collect()).collect();
    let mut inputs = Vec::new();
    for ((row, parameter), parameters) in PICKS.iter().zip(&references) {
        inputs.push(Input { parameter: None, route: Route::PickGroup { field: field(row)?, role: id(parameter)?, parameters } });
    }
    for (parameter, row) in [("along_normal", PROJECT), ("crossing", PLACE), ("name", "name")] {
        inputs.push(Input { parameter: Some(parameter), route: Route::Panel(field(row)?) });
    }
    let system = |parameter, reason| Input { parameter: Some(parameter), route: Route::System { reason } };
    inputs.extend(SAVED_PLACE.map(|part| system(part, "the place as saved, which an edit passes on until another is chosen")));
    inputs.extend(["participants", "participants[]"].map(|part| system(part, "a construction feature changes no body")));
    let mode = Mode::bind(id("project")?, &boundary, &fields, &inputs, None)?;
    Ok(Registration::Interactive { command: COMMAND, boundary, modes: vec![mode], inventory: None })
}
