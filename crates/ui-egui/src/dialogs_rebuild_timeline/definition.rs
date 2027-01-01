//! The fields of the window and the parameter of the command each sets, for the registry of tools
//! (`tools::REGISTRATIONS`).

use solidcraft_ui_intent::NodeId;
use solidcraft_ui_intent::form::registration::{Input, Mode, Registration, Route};
use solidcraft_ui_intent::form::{Accessory, Field, GeometryPick, PickOutcome};

/// The window: what it shows for a turned or a straight part, and for one made of features.
pub(crate) fn definition() -> Result<Registration, String> {
    let boundary = id("rebuild_timeline")?;
    let modes = vec![section(&boundary)?, features(&boundary)?];
    Ok(Registration::Interactive { command: super::COMMAND, boundary, modes, inventory: None })
}

fn id(name: &str) -> Result<NodeId, String> {
    NodeId::new(name).map_err(|e| format!("{name}: {e}"))
}

const A_VALUE: &str = "A value of a step that is not made yet: nothing in the design has it to drag";
const A_TRIAL: &str = "A value tried on a copy beside the window";
const THE_STEP: &str = "A face of the step whose card it is";
const OF_STEPS: &str = "Only what is read as steps can be read more than one way";

/// What the command takes of an axis and of points on faces, and the window does not write.
const AS_GIVEN: &[&str] = &[
    "axis.origin.x",
    "axis.origin.y",
    "axis.origin.z",
    "axis.origin[]",
    "axis.dir.x",
    "axis.dir.y",
    "axis.dir.z",
    "axis.dir[]",
    "axis.edge.x",
    "axis.edge.y",
    "axis.edge.z",
    "axis.face.x",
    "axis.face.y",
    "axis.face.z",
    "axis.face[]",
];

fn system<'a>(parameter: &'a str, reason: &'a str) -> Input<'a> {
    Input { parameter: Some(parameter), route: Route::System { reason } }
}

fn pick<'a>(label: &'a str, clearable: bool) -> GeometryPick<'a> {
    GeometryPick {
        label,
        prompt: "",
        help: "",
        active: false,
        filled: false,
        available: true,
        clearable,
        expanded: None,
        chain: None,
        listed: None,
        colour: None,
    }
}

/// `own` fields of a mode with those every mode has.
fn mode(boundary: &NodeId, key: &str, own: Vec<Field<'_>>, routes: Vec<Input<'_>>) -> Result<Mode, String> {
    let (part, axis, onto) = (pick("Body", false), pick("Axis", true), pick(super::EARLIER, true));
    let mut picked: [PickOutcome; 3] = Default::default();
    let [in_part, in_axis, in_onto] = &mut picked;
    let (mut trying, mut tried, mut hold, mut into) = (0, String::new(), false, 0);
    let mut fields = vec![
        Field::accessory("body", Accessory::GeometryPick(&part, in_part)),
        Field::accessory("axis", Accessory::GeometryPick(&axis, in_axis)),
        Field::accessory("onto", Accessory::GeometryPick(&onto, in_onto)),
    ];
    fields.extend(own);
    fields.extend([
        Field::choice("rebuild_try", "", &mut trying, &[]),
        Field::positive("rebuild_try_value", "", &mut tried, ""),
        Field::toggle("rebuild_hold_box", "", &mut hold),
        Field::segments("rebuild_into", "", &mut into, &[], &[]),
    ]);
    let at = |name: &str| boundary.child(name).map_err(|e| format!("{name}: {e}"));
    let mut inputs = vec![
        Input { parameter: Some("body"), route: Route::Pick(at("body")?) },
        Input {
            parameter: None,
            route: Route::PickGroup { field: at("axis")?, role: id("axis")?, parameters: &["axis", "axis.edge[]", "faces[][]"] },
        },
        Input { parameter: Some("onto"), route: Route::Pick(at("onto")?) },
        Input { parameter: Some("here"), route: Route::Panel(at("rebuild_into")?) },
        Input { parameter: None, route: Route::Panel(at("rebuild_try")?) },
        Input { parameter: None, route: Route::NonSpatial { field: at("rebuild_try_value")?, reason: A_TRIAL } },
        Input { parameter: None, route: Route::Panel(at("rebuild_hold_box")?) },
        system("path", "The new design opens in a tab and has no file until it is saved"),
        system("overwrite", "No file is written"),
        system("kinds[]", "The body is read as the first kind that explains it"),
        system("tolerance", "That of an exact body or of a converted mesh"),
        system("plan", "The window reads the body itself"),
        system("digest", "Of the body the window has read"),
    ];
    inputs.extend(AS_GIVEN.iter().map(|name| system(name, "The axis picked is given by its name, or a point on an edge or on faces")));
    inputs.extend(["faces[].x", "faces[].y", "faces[].z"].map(|name| system(name, "A point picked is given as a list")));
    inputs.extend(routes);
    Mode::bind(id(key)?, boundary, &fields, &inputs, None)
}

/// A turned or a straight part: a value for each dimension, and which of two drives.
fn section(boundary: &NodeId) -> Result<Mode, String> {
    let at = |name: &str| boundary.child(name).map_err(|e| format!("{name}: {e}"));
    let (mut held, mut value, mut keep) = (0, String::new(), false);
    let own = vec![
        Field::segments("rebuild_held_width", "", &mut held, &[], &[]),
        Field::positive("rebuild_width", "", &mut value, ""),
        Field::toggle("rebuild_keep_width", "", &mut keep),
        Field::value("rebuild_width_straight", "", ""),
    ];
    let routes = vec![
        Input { parameter: Some("drive[]"), route: Route::Panel(at("rebuild_held_width")?) },
        Input { parameter: Some("values"), route: Route::NonSpatial { field: at("rebuild_width")?, reason: A_VALUE } },
        Input { parameter: Some("keep[]"), route: Route::Panel(at("rebuild_keep_width")?) },
        Input { parameter: None, route: Route::Derived(at("rebuild_width_straight")?) },
        system("choices.stock", OF_STEPS),
        system("choices.repeats", OF_STEPS),
        system("choices.leave[]", OF_STEPS),
        system("choices.first[]", OF_STEPS),
        system("choices.ends[].face", OF_STEPS),
        system("choices.ends[].end", OF_STEPS),
        system("choices.directions[].face", OF_STEPS),
        system("choices.directions[].out[]", OF_STEPS),
        system("choices.neutral[].face", OF_STEPS),
        system("choices.neutral[].at", OF_STEPS),
        system("partial", "A section explains the whole body"),
    ];
    mode(boundary, "section", own, routes)
}

/// A part made of features: a card for each step with its dimensions and its choices.
fn features(boundary: &NodeId) -> Result<Mode, String> {
    let card = boundary.child("rebuild_step_hole_1").map_err(|e| e.to_string())?;
    let at = |name: &str| boundary.child(name).map_err(|e| format!("{name}: {e}"));
    let on = |name: &str| card.child(name).map_err(|e| format!("{name}: {e}"));
    let (mut stock, mut repeats, mut value, mut end, mut from) = (0, 0, String::new(), 0, 0);
    let mut ticks = [false; 5];
    let [keep, show, early, leave, partial] = &mut ticks;
    let of_the_hole = vec![
        Field::value("rebuild_step_made_hole_1", "", ""),
        Field::value("rebuild_step_needs_hole_1", "", ""),
        Field::toggle("rebuild_step_show_hole_1", "", show),
        Field::positive("rebuild_hole_1", "", &mut value, ""),
        Field::toggle("rebuild_keep_hole_1", "", keep),
        Field::segments("rebuild_step_ends_hole_1", "", &mut end, &[], &[]),
        Field::choice("rebuild_step_from_hole_1", "", &mut from, &[]),
        Field::toggle("rebuild_step_early_hole_1", "", early),
        Field::toggle("rebuild_step_leave_hole_1", "", leave),
    ];
    // What only the card of a draft and that of a shell have.
    let (draft, shell) = ("rebuild_step_draft_1", "rebuild_step_shell_1");
    let (mut angle, mut neutral) = (String::new(), 0);
    let of_the_draft = vec![
        Field::positive("rebuild_draft_1", "", &mut angle, ""),
        Field::value("rebuild_step_direction_draft_1", "", ""),
        Field::segments("rebuild_step_neutral_draft_1", "", &mut neutral, &[], &[]),
    ];
    let of_the_shell = vec![Field::value("rebuild_step_open_shell_1", "", "")];
    let own = vec![
        Field::segments("rebuild_stock", "", &mut stock, &[], &[]),
        Field::segments("rebuild_repeats", "", &mut repeats, &[], &[]),
        Field::reference_card("rebuild_step_hole_1", "hole_1", "hole", false, of_the_hole),
        Field::reference_card(draft, "draft_1", "draft", false, of_the_draft),
        Field::reference_card(shell, "shell_1", "shell", false, of_the_shell),
        Field::toggle("rebuild_partial", "", partial),
    ];
    let mut routes = vec![
        Input { parameter: Some("choices.stock"), route: Route::Panel(at("rebuild_stock")?) },
        Input { parameter: Some("choices.repeats"), route: Route::Panel(at("rebuild_repeats")?) },
        Input { parameter: Some("values"), route: Route::NonSpatial { field: on("rebuild_hole_1")?, reason: A_VALUE } },
        Input { parameter: Some("keep[]"), route: Route::Panel(on("rebuild_keep_hole_1")?) },
        Input { parameter: Some("partial"), route: Route::Panel(at("rebuild_partial")?) },
        system("drive[]", "Only a straight part has two sizes of which one drives"),
        system("choices.ends[].face", THE_STEP),
        system("choices.directions[].face", THE_STEP),
        system("choices.neutral[].face", THE_STEP),
    ];
    for name in ["rebuild_step_made_hole_1", "rebuild_step_needs_hole_1"] {
        routes.push(Input { parameter: None, route: Route::Derived(on(name)?) });
    }
    let ticked = [
        ("show", None),
        ("ends", Some("choices.ends[].end")),
        ("from", Some("choices.directions[].out[]")),
        ("early", Some("choices.first[]")),
        ("leave", Some("choices.leave[]")),
    ];
    for (name, parameter) in ticked {
        routes.push(Input { parameter, route: Route::Panel(on(&format!("rebuild_step_{name}_hole_1"))?) });
    }
    let of = |card: &str, name: &str| at(card).and_then(|card| card.child(name).map_err(|e| format!("{name}: {e}")));
    routes.extend([
        Input { parameter: None, route: Route::NonSpatial { field: of(draft, "rebuild_draft_1")?, reason: A_VALUE } },
        Input { parameter: None, route: Route::Derived(of(draft, "rebuild_step_direction_draft_1")?) },
        Input { parameter: Some("choices.neutral[].at"), route: Route::Panel(of(draft, "rebuild_step_neutral_draft_1")?) },
        Input { parameter: None, route: Route::Derived(of(shell, "rebuild_step_open_shell_1")?) },
    ]);
    mode(boundary, "features", own, routes)
}
