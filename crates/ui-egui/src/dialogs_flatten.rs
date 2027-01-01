//! The Flatten Surface dialog (#29493): `sketch.flatten_surface` from the SKETCH tab's REFERENCE
//! panel while a sketch is being edited. Picks: the face (where it is clicked is the point that
//! stays at its place in the sketch) and, optionally, an edge or axis along the face that becomes
//! the sketch's x direction. Values: whether the face is seen from inside the body, and whether it
//! may be stretched to lie flat, with the stretch the preview took. The flat curves are previewed live; the command's refusals show in the dialog and leave the sketch as it was.
//! The dialog computes nothing.

use serde_json::{Value, json};
use solidcraft_engine::Sel;
use solidcraft_ui_intent::NodeId;
use solidcraft_ui_intent::form::registration::{Input, Mode, Registration, Route};
use solidcraft_ui_intent::form::{Accessory, GeometryPick, PickOutcome};

use crate::SolveApp;
use crate::dialogs::tool_body::{ToolBody, render};
use crate::selection::{AXES, EDGES, FACES, SelInput, items};
use crate::tool_form::Field;

/// The command the dialog runs.
pub const COMMAND: &str = "sketch.flatten_surface";

/// The dialog's value.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FlattenOpts {
    /// The face as seen from inside the body.
    pub inside: bool,
    /// A face that curves both ways may be stretched to lie flat.
    pub stretch: bool,
}

/// The picks: the face, and what gives the sketch's x direction.
pub fn inputs() -> Vec<SelInput> {
    vec![
        SelInput::new("Face", FACES, false).tip("ui.flatten_face_tip"),
        SelInput::new("Direction", AXES | EDGES, false).tip("ui.flatten_direction_tip"),
    ]
}

/// The row after the picks.
fn inside(o: &mut FlattenOpts) -> Field<'_> {
    Field::toggle("flatten_inside", tr!("ui.flatten_inside"), &mut o.inside).with_help(tr!("ui.flatten_inside_tip"))
}

/// The row that lets a face stretch.
fn stretch(o: &mut FlattenOpts) -> Field<'_> {
    Field::toggle("flatten_stretch", tr!("ui.flatten_stretch"), &mut o.stretch).with_help(tr!("ui.flatten_stretch_tip"))
}

/// The stretch the preview's flat took, in words; `None` for a face that lies flat as it is.
fn stretched(reply: Option<&Value>) -> Option<String> {
    let of = |key: &str| reply?.get("stretch")?.get(key)?.as_f64().map(percent);
    let (least, most, area) = (of("least")?, of("most")?, of("area")?);
    Some(tr!("ui.flatten_stretched", least = &least, most = &most, area = &area).to_string())
}

/// A ratio as the change it is, in percent to one place.
fn percent(ratio: f64) -> String {
    let tenths = ((ratio - 1.0) * 1000.0).round();
    if tenths == 0.0 { "0.0 %".into() } else { format!("{:+.1} %", tenths / 10.0) }
}

/// The dialog's rows after the picks.
pub(crate) fn rows(host: &mut impl ToolBody, o: &mut FlattenOpts) {
    render(host, [inside(o)]);
    render(host, [stretch(o)]);
}

/// Under the rows, the stretch the previewed flat took (`reply`, the preview's).
pub(crate) fn report(host: &mut impl ToolBody, o: &FlattenOpts, reply: Option<&Value>) {
    if let Some(line) = stretched(reply).filter(|_| o.stretch) {
        render(host, [Field::status("flatten_stretched", &line)]);
    }
}

/// What the dialog gives of the command's parameters, for the check that a new tool leaves none out
/// ([`crate::tools::REGISTRATIONS`]).
pub(crate) fn registration() -> Result<Registration, String> {
    let id = |path: &str| NodeId::new(path).map_err(|e| e.to_string());
    let (mut o, mut p, mut shows) = (FlattenOpts::default(), FlattenOpts::default(), [PickOutcome::default(), PickOutcome::default()]);
    let [face, direction] = &mut shows;
    let pick = GeometryPick {
        label: "",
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
    let fields = [
        Field::accessory("face", Accessory::GeometryPick(&pick, face)),
        Field::accessory("direction", Accessory::GeometryPick(&pick, direction)),
        inside(&mut o),
        stretch(&mut p),
    ];
    let routes = [
        Input {
            parameter: None,
            route: Route::PickGroup { field: id("flatten/face")?, role: id("face")?, parameters: &["face[]", "face.x", "face.y", "face.z", "body"] },
        },
        Input {
            parameter: None,
            route: Route::PickGroup {
                field: id("flatten/direction")?,
                role: id("direction")?,
                parameters: &["direction[]", "direction.x", "direction.y", "direction.z"],
            },
        },
        Input { parameter: Some("inside"), route: Route::Panel(id("flatten/flatten_inside")?) },
        Input { parameter: Some("stretch"), route: Route::Panel(id("flatten/flatten_stretch")?) },
    ];
    let boundary = id("flatten")?;
    let mode = Mode::bind(id("flatten")?, &boundary, &fields, &routes, None)?;
    Ok(Registration::Interactive { command: COMMAND, boundary, modes: vec![mode], inventory: None })
}

/// `sketch.flatten_surface`'s parameters from the dialog.
pub fn command(app: &SolveApp, o: &FlattenOpts, inputs: &[SelInput]) -> Result<(&'static str, Value), String> {
    let Some(Sel::Face { body, point, .. }) = items(inputs, 0).first() else {
        return Err(tr!("ui.flatten_pick_face").to_string());
    };
    let mut p = json!({"face": [point.x, point.y, point.z], "body": body});
    if let Some(pick) = items(inputs, 1).first() {
        let (_, d) = crate::dialogs::axis_of(app, pick).ok_or_else(|| tr!("ui.flatten_pick_direction").to_string())?;
        p["direction"] = json!([d.x, d.y, d.z]);
    }
    if o.inside {
        p["inside"] = json!(true);
    }
    if o.stretch {
        p["stretch"] = json!(true);
    }
    Ok((COMMAND, p))
}
