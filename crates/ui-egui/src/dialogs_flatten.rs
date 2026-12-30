//! The Flatten Surface dialog (#29493): `sketch.flatten_surface` from the SKETCH tab's REFERENCE
//! panel while a sketch is being edited. Picks: the face (where it is clicked is the point that
//! stays at its place in the sketch) and, optionally, an edge or axis along the face that becomes
//! the sketch's x direction. Values: whether the face is seen from inside the body, and whether it
//! may be stretched to lie flat, with the stretch the preview took. The flat curves are previewed live; the command's refusals show in the
//! dialog and leave the sketch as it was. A stretched face is coloured by where it stretches while the
//! dialog is open, with a legend. The dialog computes nothing.

use cad_values::Vec3;
use serde_json::{Value, json};
use solidcraft_engine::Sel;
use solidcraft_engine::kernel::developables::StretchPiece;
use solidcraft_ui_intent::NodeId;
use solidcraft_ui_intent::form::registration::{Input, Mode, Registration, Route};
use solidcraft_ui_intent::form::{Accessory, GeometryPick, PickOutcome};

use crate::SolveApp;
use crate::dialogs::tool_body::{ToolBody, render};
use crate::selection::{AXES, EDGES, FACES, SelInput, items};
use crate::tool_form::Field;
use crate::ui_kit::{DetailKey, Details};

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

/// The scale of a map of the stretch: the change of area at the end of its colours, and whether some
/// place changes by more.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Scale {
    /// The change of area as a part of it: 0.05 runs from 5 % less to 5 % more.
    pub end: f64,
    /// Some piece lies past the end, and has the end's colour.
    pub past: bool,
}

/// The steps of colour to each side of no change.
const STEPS: i32 = 16;
/// The least and the largest [`Scale::end`]: a finer one would colour rounding, a coarser one would
/// leave all but a face's tightest spot in one colour.
const ENDS: [f64; 2] = [0.005, 0.25];

/// The colour at `t` on a ramp from -1 (less in the flat) through 0 to 1 (more).
fn ramp([low, middle, high]: [[f32; 3]; 3], t: f64) -> [u8; 4] {
    let (end, part) = if t < 0.0 { (low, -t) } else { (high, t) };
    let mix = |k: usize| {
        let at = |c: [f32; 3]| c.get(k).copied().unwrap_or(0.0);
        ((at(middle) + (at(end) - at(middle)) * part.min(1.0) as f32) * 255.0).round() as u8
    };
    [mix(0), mix(1), mix(2), 255]
}

/// The stretched face's `pieces`, drawn into the preview over the face as `frame` places it, each in
/// the colour of its change of area on the ramp `colours`. The scale they are drawn on.
pub(crate) fn map(
    sc: &mut crate::gpu::GpuScene,
    pieces: &[StretchPiece],
    frame: Option<&solidcraft_engine::doc::Mat>,
    colours: [[f32; 3]; 3],
) -> Option<Scale> {
    let most = pieces.iter().map(|p| (p.area - 1.0).abs()).filter(|c| c.is_finite()).fold(0.0, f64::max);
    if pieces.is_empty() {
        return None;
    }
    let end = most.clamp(ENDS[0], ENDS[1]);
    let colours: Vec<_> = (-STEPS..=STEPS).map(|k| sc.color(ramp(colours, f64::from(k) / f64::from(STEPS)))).collect();
    let place = |p: Vec3| frame.map_or(p, |m| solidcraft_engine::doc::apply_point(m, p)).to_f32();
    let turn = |n: Vec3| frame.map_or(n, |m| solidcraft_engine::doc::apply_vector(m, n)).to_f32();
    for p in pieces {
        let step = ((p.area - 1.0) / end).clamp(-1.0, 1.0) * f64::from(STEPS);
        let Some(colour) = colours.get((step.round() as i32 + STEPS) as usize) else { continue };
        for (at, n) in p.corners.iter().zip(&p.normals) {
            sc.tri(place(*at), turn(*n), *colour);
        }
    }
    Some(Scale { end, past: most > end })
}

/// The scale of the map the open dialog's preview draws over the picked face, while it does.
pub(crate) fn mapped(app: &SolveApp) -> Option<Scale> {
    let open = matches!(app.dialog.as_ref()?.kind, crate::dialogs::Kind::Surface(crate::dialogs_surface::Surf::Flatten(_)));
    app.preview.stretch_map.filter(|_| open && app.preview.active && !app.preview.rolled_back)
}

/// The legend of that map.
pub(crate) fn legend(app: &SolveApp) -> Option<Details> {
    let scale = mapped(app)?;
    let row = |t: f64, bound: &str| {
        let [r, g, b, _] = ramp(solidcraft_theme::Tokens::get().analysis.curvature, t);
        DetailKey {
            colour: egui::Color32::from_rgb(r, g, b),
            pattern: false,
            label: format!("{}{}", if scale.past { bound } else { "" }, percent(1.0 + t * scale.end)),
            value: String::new(),
            numeric: true,
            pattern_colour: None,
        }
    };
    Some(Details {
        caption: Some(tr!("ui.flatten_map").to_string()), key: vec![row(-1.0, "≤ "), row(0.0, ""), row(1.0, "≥ ")], ..Default::default()
    })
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
