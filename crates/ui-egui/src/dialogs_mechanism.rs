//! The dialogs that make a whole mechanism in one step: Gear Pair (`joint.gear_pair`), two parts
//! that turn where they stand and the link between them. What it makes are ordinary joints and an
//! ordinary motion link, edited in their own dialogs afterwards. Play turns the first gear so the
//! pair shows its motion before OK.

use crate::dialogs::tool_body::ToolBody;
use crate::dialogs_assembly::{Asm, SNAPS, occurrence_of_body, snap_in};
use crate::dialogs_coupling::trim;
use crate::selection::{BODIES, SelInput};
use crate::tool_form::Field;
use serde_json::{Value, json};
use solidcraft_engine::doc::expr::Kind as ValueKind;
use solidcraft_engine::{Sel, Session};
use solidcraft_ui_intent::NodeId;
use solidcraft_ui_intent::form::registration::{Input, Registration, Route, Visit};
use solidcraft_ui_intent::form::{Accessory, GeometryPick, PickOutcome};

use crate::SolveApp;

/// The angle a pair starts with.
const NO_TURN: &str = "0 deg";

#[derive(Clone, Debug)]
pub struct MechanismForm {
    /// `joint.gear_pair`.
    pub command: &'static str,
    /// The two gears' pitch radii.
    pub sizes: [String; 2],
    /// The faces the sizes were last taken from, so a pick fills its size once.
    pub picked: [Option<Sel>; 2],
    pub internal: bool,
    pub reverse: bool,
    /// The angle gear 2 starts turned by.
    pub phase: String,
    /// Limits of the first gear's turn: whether it has any, the least and the most.
    pub limits: (bool, String, String),
    pub animate: bool,
    /// Animation phase, 0…1.
    pub played: f64,
}

impl MechanismForm {
    fn new(command: &'static str, sizes: [String; 2]) -> Self {
        Self {
            command,
            sizes,
            picked: [None, None],
            internal: false,
            reverse: false,
            phase: NO_TURN.into(),
            limits: (false, "-90 deg".into(), "90 deg".into()),
            animate: false,
            played: 0.0,
        }
    }
}

pub fn start(app: &SolveApp, id: &str) -> Option<(Asm, Vec<SelInput>)> {
    if id != "joint.gear_pair" {
        return None;
    }
    let length = |mm: &str| crate::dialogs::length_default(&app.session, mm);
    let f = MechanismForm::new("joint.gear_pair", [length("10"), length("20")]);
    let inputs = vec![
        SelInput::new("coupling.gear_1", SNAPS, false),
        SelInput::new("coupling.gear_2", SNAPS, false),
        SelInput::new("mechanism.frame_pick", BODIES, false),
    ];
    Some((Asm::Mechanism(Box::new(f)), inputs))
}

fn first(inputs: &[SelInput], i: usize) -> Option<&Sel> {
    inputs.get(i)?.items.first()
}

/// The radius of the round face or edge picked in input `i`, in mm.
fn picked_radius(s: &Session, inputs: &[SelInput], i: usize) -> Option<f64> {
    let (Sel::Face { body, point, .. } | Sel::Edge { body, point, .. }) = first(inputs, i)? else { return None };
    let st = crate::open_meshing::session_world(s);
    solidcraft_engine::kernel::cylinder_face_at(&st.body(body)?.body, *point).map(|c| c.radius)
}

/// Size `i` in mm.
fn size(s: &Session, f: &MechanismForm, i: usize) -> Option<f64> {
    crate::length_input::eval(&s.doc, f.sizes.get(i)?, ValueKind::Length).ok().filter(|v| v.is_finite() && *v > 0.0)
}

/// The dialog's rows; true when Enter was pressed in a value.
pub fn rows<H: ToolBody>(app: &mut SolveApp, host: &mut H, f: &mut MechanismForm, inputs: &[SelInput]) -> bool {
    // A round face picked on a gear gives its radius as a start, once; what is typed after stays.
    for i in 0..f.sizes.len() {
        let pick = first(inputs, i).cloned();
        if f.picked.get(i) == Some(&pick) {
            continue;
        }
        if let (Some(radius), Some(slot)) = (picked_radius(&app.session, inputs, i), f.sizes.get_mut(i)) {
            *slot = crate::length_input::model(&app.session.doc, radius);
        }
        if let Some(was) = f.picked.get_mut(i) {
            *was = pick;
        }
    }
    let sign = |neg: bool| if neg { -1.0 } else { 1.0 };
    let ratio = size(&app.session, f, 0)
        .zip(size(&app.session, f, 1))
        .map(|(ra, rb)| format!("{} deg / deg", trim(ra / rb * sign(!f.internal) * sign(f.reverse))));
    let mut toggled = false;
    let enter = fields(host, f, ratio.as_deref().unwrap_or("-"), &mut toggled);
    if toggled {
        f.animate = !f.animate;
    }
    if f.animate {
        crate::dialogs_assembly::play_on(app, host, &mut f.played, 4.0, 48.0);
    }
    enter
}

/// The form's own fields, with the `ratio` they give; `toggled` when Play or Stop was pressed.
fn fields<H: ToolBody>(host: &mut H, f: &mut MechanismForm, ratio: &str, toggled: &mut bool) -> bool {
    let [ra, rb] = &mut f.sizes;
    let mut enter = host.show([
        Field::expr("radius_1", tr!("coupling.radius_1"), ra, ""),
        Field::expr("radius_2", tr!("coupling.radius_2"), rb, ""),
        Field::expr("phase", tr!("mechanism.phase"), &mut f.phase, ""),
    ]);
    enter |= host.show([Field::section(
        "coupling_options",
        tr!("ui.options"),
        true,
        vec![Field::toggle("internal", tr!("coupling.internal"), &mut f.internal), Field::toggle("reverse", tr!("ui.dome_reverse"), &mut f.reverse)],
    )]);
    let (limited, least, most) = &mut f.limits;
    let shown = *limited;
    let mut limits = vec![Field::toggle("limits_1", tr!("mechanism.limits"), limited)];
    if shown {
        limits.push(Field::expr("limits_min", "  Minimum", least, ""));
        limits.push(Field::expr("limits_max", "  Maximum", most, ""));
    }
    enter |= host.show(limits);
    host.show([Field::value("ratio", "Ratio", ratio)]);
    let label = if f.animate { tr!("ui.joint_stop") } else { tr!("ui.joint_play") };
    host.show([Field::labeled_action("animate", "Animate", label, true, toggled)
        .target("dialog:Animate")
        .with_help(solidcraft_ui_text::tr_label("Play the joint's motion in the view"))]);
    enter
}

/// The forms of an axis, as its schema lists them (`PartAxisArg`): all from one pick.
const AXIS_INPUTS: &[&str] = &[
    "",
    ".occurrence",
    ".body",
    ".circle",
    ".circle[]",
    ".circle.x",
    ".circle.y",
    ".circle.z",
    ".face",
    ".face[]",
    ".face.x",
    ".face.y",
    ".face.z",
    ".edge[]",
    ".edge.x",
    ".edge.y",
    ".edge.z",
    ".point[]",
    ".point.x",
    ".point.y",
    ".point.z",
    ".z[]",
    ".z.x",
    ".z.y",
    ".z.z",
    ".plane",
    ".axis",
];

/// The definition of Gear Pair for `tools::REGISTRATIONS`, from the fields the form shows.
pub(crate) fn gear_pair_definition() -> Result<Registration, String> {
    const STARTS: &str = "a value of the joint it makes, which Drive Joints and a drag of the part change in the view";
    const RATIO: &str = "sets how far one part moves the other; nothing in the view has this size";
    definition(
        "joint.gear_pair",
        &["gear1", "gear2"],
        &[
            ("ra", "radius_1", RATIO),
            ("rb", "radius_2", RATIO),
            ("phase", "phase", STARTS),
            ("limits[][0]", "limits_min", STARTS),
            ("limits[][1]", "limits_max", STARTS),
        ],
        &[("internal", "coupling_options/internal"), ("reverse", "coupling_options/reverse"), ("", "limits_1")],
    )
}

/// A form's definition: the axes picked for `parts`, its `numbers` (input, field, why it stays in
/// the form) and its `switches` (input or none, field), checked against the fields it shows.
fn definition(
    command: &'static str,
    parts: &[&'static str],
    numbers: &[(&'static str, &'static str, &'static str)],
    switches: &[(&'static str, &'static str)],
) -> Result<Registration, String> {
    /// Takes the fields a form shows into a definition.
    struct Recorder(Result<Visit, String>);
    impl ToolBody for Recorder {
        fn picks(&mut self, _: crate::dialogs::tool_body::Picks<'_>) {}
        fn fields(&mut self, fields: Vec<Field<'_>>) {
            let visit = std::mem::replace(&mut self.0, Err(String::new()));
            self.0 = visit.and_then(|visit| visit.batch(&fields));
        }
    }
    let boundary = NodeId::new(command).map_err(|e| format!("{command}: {e}"))?;
    let id = |path: &str| path.split('/').try_fold(boundary.clone(), |at, name| at.child(name)).map_err(|e| format!("{command}: {path}: {e}"));
    let mut form = MechanismForm::new(command, ["10 mm".into(), "20 mm".into()]);
    // Every field, those a switch shows included.
    form.limits.0 = true;
    let mut recorder = Recorder(Ok(Visit::new(boundary.clone())));
    fields(&mut recorder, &mut form, "-", &mut false);
    let mut visit = recorder.0?;
    let mut inputs = vec![Input { parameter: None, route: Route::Derived(id("ratio")?) }];
    for name in parts.iter().copied().chain(["frame"]) {
        let pick = GeometryPick {
            label: name,
            prompt: "",
            help: "",
            active: true,
            filled: false,
            available: true,
            clearable: false,
            expanded: None,
            chain: None,
            listed: None,
            colour: None,
        };
        visit = visit.batch(&[Field::accessory(name, Accessory::GeometryPick(&pick, &mut PickOutcome::default()))])?;
    }
    let axes: Vec<Vec<String>> = parts.iter().map(|part| AXIS_INPUTS.iter().map(|form| format!("{part}{form}")).collect()).collect();
    let axes: Vec<Vec<&str>> = axes.iter().map(|all| all.iter().map(String::as_str).collect()).collect();
    for (part, parameters) in parts.iter().zip(&axes) {
        inputs.push(Input { parameter: None, route: Route::PickGroup { field: id(part)?, role: id(part)?, parameters } });
    }
    inputs.push(Input { parameter: Some("frame"), route: Route::Pick(id("frame")?) });
    let sizes: Vec<String> = numbers
        .iter()
        .filter(|(_, field, _)| field.starts_with("radius"))
        .flat_map(|(size, ..)| [".circle", ".circle[]", ".circle.x", ".circle.y", ".circle.z", ".occurrence"].map(|form| format!("{size}{form}")))
        .collect();
    for size in &sizes {
        inputs.push(Input { parameter: Some(size), route: Route::System { reason: "the form reads a picked face's radius as its text" } });
    }
    for (parameter, field, reason) in numbers {
        inputs.push(Input { parameter: Some(*parameter).filter(|p| !p.is_empty()), route: Route::NonSpatial { field: id(field)?, reason } });
    }
    for (parameter, field) in switches {
        inputs.push(Input { parameter: Some(*parameter).filter(|p| !p.is_empty()), route: Route::Panel(id(field)?) });
    }
    for (parameter, reason) in [("name", "the joints get the next free name"), ("quiet", "what the reply holds")] {
        inputs.push(Input { parameter: Some(parameter), route: Route::System { reason } });
    }
    let mode = visit.finish(id("parts")?, &inputs, None)?;
    Ok(Registration::Interactive { command, boundary, modes: vec![mode], inventory: None })
}

/// The command OK runs.
pub fn commands(app: &SolveApp, f: &MechanismForm, inputs: &[SelInput]) -> Result<Vec<(String, Value)>, String> {
    let origin = |i: usize| -> Result<Value, String> {
        let input = inputs.get(i).ok_or_else(|| tr!("mechanism.pick_gears").to_string())?;
        input.items.first().and_then(|x| snap_in(app, input, x)).map(|x| x.param).ok_or_else(|| tr!("mechanism.pick_gears").to_string())
    };
    let [ra, rb] = &f.sizes;
    let mut p = json!({
        "gear1": origin(0)?, "gear2": origin(1)?, "ra": ra.trim(), "rb": rb.trim(), "internal": f.internal, "reverse": f.reverse,
    });
    if let Some(Sel::Body { name, .. }) = first(inputs, 2)
        && let Some(frame) = occurrence_of_body(&app.session, name).filter(|o| *o != 0)
    {
        p["frame"] = json!(frame);
    }
    if !f.phase.trim().is_empty() && f.phase.trim() != NO_TURN {
        p["phase"] = json!(f.phase.trim());
    }
    if let (true, least, most) = &f.limits {
        p["limits"] = json!([[least.trim(), most.trim()]]);
    }
    Ok(vec![(f.command.to_string(), p)])
}

/// While animating, the preview turns the first gear a full turn, or back and forth between its
/// limits.
pub fn animate(s: &Session, f: &MechanismForm, cmds: &mut Vec<(String, Value)>) {
    if !f.animate {
        return;
    }
    let Some((_, p)) = cmds.first_mut() else { return };
    let name = solidcraft_engine::cmd::automatic_gear_pair_name(&s.doc);
    p["name"] = json!(name);
    let end = |text: &str| crate::length_input::eval(&s.doc, text, ValueKind::Angle).ok().map(f64::to_degrees);
    let (limited, least, most) = &f.limits;
    let turn = match end(least).zip(end(most)).filter(|_| *limited) {
        Some((lo, hi)) => crate::dialogs_assembly::back_and_forth(lo, hi, f.played),
        None => f.played * 360.0,
    };
    cmds.push(("joint.drive".into(), json!({"joint": format!("{name} gear 1"), "value": turn})));
}
