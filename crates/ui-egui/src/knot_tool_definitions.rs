//! What the windows of Insert Knot and Remove Knots take from the user, for the registry test of
//! the commands that open a tool ([`crate::tools::REGISTRATIONS`]): every input of the command, by
//! the row it is set in. The rows themselves are [`crate::dialogs_knots::rows`].

use solidcraft_ui_intent::NodeId;
use solidcraft_ui_intent::form::registration::{Input, Mode, Registration, Route, Visit};
use solidcraft_ui_intent::form::{Accessory, Field, GeometryPick, Numeric, PickOutcome};

use crate::dialogs_knots::{CONTINUITY, TIMES};
use crate::face_knots::DIRECTIONS;

/// What the picked face may be written as.
const FACE: [&str; 5] = ["face[]", "face.x", "face.y", "face.z", "face.name"];

/// What every feature command takes besides its own inputs.
const COMMON: [&str; 6] = ["name", "body_name", "body_names", "body_names[]", "participants", "participants[]"];

/// What a knot to remove is written as.
const KNOT: [&str; 3] = ["knots[].direction", "knots[].value", "knots[].times"];

fn node(path: &str) -> Result<NodeId, String> {
    NodeId::new(path).map_err(|e| format!("{path}: {e}"))
}

fn set<'a>(parameter: &'a str, route: Route<'static>) -> Input<'a> {
    Input { parameter: Some(parameter), route }
}

/// One mode of the window `boundary`: the Face box, its `rows`, and where each of the command's
/// own inputs is set.
fn mode(key: &str, boundary: &NodeId, rows: &[Field<'_>], own: Vec<Input<'_>>) -> Result<Mode, String> {
    let face = node(&format!("{}/face", boundary.as_str()))?;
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
    let mut picked = PickOutcome::default();
    let mut inputs = vec![
        Input { parameter: None, route: Route::PickGroup { field: face.clone(), role: node("face")?, parameters: &FACE } },
        set("body", Route::System { reason: "the body of the picked face" }),
    ];
    inputs.extend(COMMON.map(|key| set(key, Route::System { reason: "the feature's own, as every feature has" })));
    inputs.extend(own);
    Visit::new(boundary.clone()).resolved_pick(face, &Field::accessory("face", Accessory::GeometryPick(&pick, &mut picked)))?.batch(rows)?.finish(
        node(key)?,
        &inputs,
        None,
    )
}

/// The window of Insert Knot.
pub(crate) fn insert() -> Result<Registration, String> {
    let boundary = node("surface_insert_knot")?;
    let (mut direction, mut position, mut times) = (0, String::new(), 1);
    let labels = DIRECTIONS.map(|(label, _)| label);
    let rows = [
        Field::segments("knot_direction", "Direction", &mut direction, &labels, &[]),
        Field::text("knot_position", "Position", &mut position, ""),
        Field::advanced("knot_advanced", vec![Field::numeric("knot_times", Numeric::Unsigned("ui.knot_times", &mut times, TIMES, 1.0, ""))]),
    ];
    let own = vec![
        set("direction", Route::Panel(node("surface_insert_knot/knot_direction")?)),
        set("value", Route::Panel(node("surface_insert_knot/knot_position")?)),
        set("times", Route::Panel(node("surface_insert_knot/knot_advanced/knot_times")?)),
    ];
    let mode = mode("face", &boundary, &rows, own)?;
    Ok(Registration::Interactive { command: "surface.insert_knot", boundary, modes: vec![mode], inventory: None })
}

/// The window of Remove Knots: every knot the tolerance allows, or the ones chosen, one card each.
pub(crate) fn remove() -> Result<Registration, String> {
    let boundary = node("surface_remove_knots")?;
    let continuities = CONTINUITY.map(|(label, _)| label);
    let mut modes = Vec::new();
    for chosen in [false, true] {
        let (mut tolerance, mut continuity, mut which) = (String::new(), 0, usize::from(chosen));
        let (mut knot, mut times) = (0, 1);
        let mut rows = vec![
            Field::positive("tolerance", "Tolerance", &mut tolerance, ""),
            Field::choice("knot_continuity", "Continuity", &mut continuity, &continuities),
            Field::choice("knot_which", "ui.knot_which", &mut which, &["ui.knot_which_all", "ui.knot_which_chosen"]),
        ];
        let mut own = vec![
            set(
                "tolerance",
                Route::NonSpatial { field: node("surface_remove_knots/tolerance")?, reason: "how far the face may move, not a size of the model" },
            ),
            set("continuity", Route::Panel(node("surface_remove_knots/knot_continuity")?)),
            Input { parameter: None, route: Route::Panel(node("surface_remove_knots/knot_which")?) },
        ];
        if chosen {
            // One card stands for all of them.
            let card = vec![
                Field::choice("knot_0_which", "ui.knot", &mut knot, &["U 1"]),
                Field::numeric("knot_0_times", Numeric::Unsigned("ui.knot_times", &mut times, TIMES, 1.0, "")),
            ];
            let cards = vec![Field::reference_card("knot_0", "U 1", "surface_remove_knots", true, card)];
            rows.push(Field::accessory("knots_chosen", Accessory::Scroll { visible_rows: 10, children: cards }));
            own.extend([
                set("knots[].value", Route::Panel(node("surface_remove_knots/knots_chosen/knot_0/knot_0_which")?)),
                set("knots[].times", Route::Panel(node("surface_remove_knots/knots_chosen/knot_0/knot_0_times")?)),
                set("knots[].direction", Route::System { reason: "comes with the knot chosen in the card" }),
            ]);
        } else {
            own.extend(KNOT.map(|key| set(key, Route::System { reason: "not sent: every knot the tolerance allows is removed" })));
        }
        modes.push(mode(if chosen { "chosen" } else { "all" }, &boundary, &rows, own)?);
    }
    Ok(Registration::Interactive { command: "surface.remove_knots", boundary, modes, inventory: None })
}
