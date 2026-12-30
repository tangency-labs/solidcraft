//! The dialogs that make a whole mechanism in one step: Gear Pair (`joint.gear_pair`), two parts
//! that turn where they stand and the link between them, and Rack and Pinion Joint
//! (`joint.rack_pinion_joint`), one that turns and one that slides; and Threaded Joint
//! (`joint.threaded`), one part that does both. What it makes are ordinary joints and an
//! ordinary motion link, edited in their own dialogs afterwards. Play turns the first part so
//! the mechanism shows its motion before OK.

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
    /// `joint.gear_pair`, `joint.rack_pinion_joint` or `joint.threaded`.
    pub command: &'static str,
    /// The two gears' pitch radii, the pinion's alone, or a thread's pitch.
    pub sizes: [String; 2],
    /// The faces the sizes were last taken from, so a pick fills its size once.
    pub picked: [Option<Sel>; 2],
    pub internal: bool,
    pub reverse: bool,
    /// The angle gear 2, the pinion or the threaded part starts turned by.
    pub phase: String,
    /// The distance the rack or the threaded part starts moved by.
    pub position: String,
    /// Limits of the first part's turn, and of the travel: whether there are any, the least
    /// and the most.
    pub limits: [(bool, String, String); 2],
    pub animate: bool,
    /// Animation phase, 0…1.
    pub played: f64,
}

impl MechanismForm {
    /// `length` writes a length in mm as the design's units have it.
    fn new(command: &'static str, sizes: [String; 2], length: impl Fn(&str) -> String) -> Self {
        Self {
            command,
            sizes,
            picked: [None, None],
            internal: false,
            reverse: false,
            phase: NO_TURN.into(),
            position: length("0"),
            limits: [(false, "-90 deg".into(), "90 deg".into()), (false, length("-10"), length("10"))],
            animate: false,
            played: 0.0,
        }
    }

    pub fn title(&self) -> &'static str {
        match self.command {
            "joint.rack_pinion_joint" => "cmd.joint_rack_pinion_joint",
            "joint.threaded" => "cmd.joint_threaded",
            _ => "cmd.joint_gear_pair",
        }
    }

    fn is_rack(&self) -> bool {
        self.command == "joint.rack_pinion_joint"
    }

    fn is_thread(&self) -> bool {
        self.command == "joint.threaded"
    }

    /// Whether something in it slides: the rack, or the threaded part.
    fn slides(&self) -> bool {
        self.is_rack() || self.is_thread()
    }

    /// The fields that hold a length.
    pub fn lengths(&mut self) -> Vec<&mut String> {
        if !self.slides() {
            return self.sizes.iter_mut().collect();
        }
        let [radius, _] = &mut self.sizes;
        let [_, (limited, least, most)] = &mut self.limits;
        let mut out = vec![radius, &mut self.position];
        if *limited {
            out.extend([least, most]);
        }
        out
    }
}

pub fn start(app: &SolveApp, id: &str) -> Option<(Asm, Vec<SelInput>)> {
    let length = |mm: &str| crate::dialogs::length_default(&app.session, mm);
    let (command, picks, sizes) = match id {
        "joint.gear_pair" => ("joint.gear_pair", ["coupling.gear_1", "coupling.gear_2", "mechanism.frame_pick"], [length("10"), length("20")]),
        "joint.rack_pinion_joint" => {
            ("joint.rack_pinion_joint", ["coupling.pinion", "coupling.rack", "mechanism.frame_moves"], [length("10"), String::new()])
        }
        "joint.threaded" => ("joint.threaded", ["mechanism.threaded_part", "", "mechanism.frame_thread"], [length("1.5"), String::new()]),
        _ => return None,
    };
    let f = MechanismForm::new(command, sizes, length);
    let [one, two, frame] = picks;
    let mut inputs = vec![SelInput::new(one, SNAPS, false), SelInput::new(two, SNAPS, false), SelInput::new(frame, BODIES, false)];
    if f.is_thread() {
        inputs.remove(1);
    }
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
    let (rack, thread) = (f.is_rack(), f.is_thread());
    let radii = if thread {
        0
    } else if rack {
        1
    } else {
        f.sizes.len()
    };
    for i in 0..radii {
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
    let ratio = if thread {
        size(&app.session, f, 0).map(|pitch| format!("{} mm / deg", trim(pitch / 360.0)))
    } else if rack {
        size(&app.session, f, 0).map(|r| format!("{} mm / deg", trim(1f64.to_radians() * r)))
    } else {
        size(&app.session, f, 0)
            .zip(size(&app.session, f, 1))
            .map(|(ra, rb)| format!("{} deg / deg", trim(ra / rb * sign(!f.internal) * sign(f.reverse))))
    };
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
    let (rack, thread) = (f.is_rack(), f.is_thread());
    let [ra, rb] = &mut f.sizes;
    let mut enter = if thread {
        host.show([
            Field::expr("radius_1", tr!("coupling.pitch"), ra, ""),
            Field::expr("phase", tr!("mechanism.turn_part"), &mut f.phase, ""),
            Field::expr("position", tr!("mechanism.move_part"), &mut f.position, ""),
        ])
    } else if rack {
        host.show([
            Field::expr("radius_1", tr!("ui.radius"), ra, ""),
            Field::expr("phase", tr!("mechanism.angle"), &mut f.phase, ""),
            Field::expr("position", tr!("mechanism.position"), &mut f.position, ""),
        ])
    } else {
        host.show([
            Field::expr("radius_1", tr!("coupling.radius_1"), ra, ""),
            Field::expr("radius_2", tr!("coupling.radius_2"), rb, ""),
            Field::expr("phase", tr!("mechanism.phase"), &mut f.phase, ""),
        ])
    };
    let mut options = vec![Field::toggle("reverse", if thread { tr!("mechanism.left_hand") } else { tr!("ui.dome_reverse") }, &mut f.reverse)];
    if !rack && !thread {
        options.insert(0, Field::toggle("internal", tr!("coupling.internal"), &mut f.internal));
    }
    enter |= host.show([Field::section("coupling_options", tr!("ui.options"), true, options)]);
    let [turn, travel] = &mut f.limits;
    let (turns, travels) = if thread {
        (tr!("mechanism.limits_turn"), tr!("mechanism.limits_travel"))
    } else if rack {
        (tr!("mechanism.limits_pinion"), tr!("mechanism.limits_rack"))
    } else {
        (tr!("mechanism.limits"), "")
    };
    enter |= limit_rows(host, ["limits_1", "limits_min", "limits_max"], turns, turn);
    if rack || thread {
        enter |= limit_rows(host, ["limits_2", "travel_min", "travel_max"], travels, travel);
    }
    host.show([Field::value("ratio", "Ratio", ratio)]);
    let label = if f.animate { tr!("ui.joint_stop") } else { tr!("ui.joint_play") };
    host.show([Field::labeled_action("animate", "Animate", label, true, toggled)
        .target("dialog:Animate")
        .with_help(solidcraft_ui_text::tr_label("Play the joint's motion in the view"))]);
    enter
}

/// Why a form's numbers stay in it, instead of handles in the view.
const STARTS: &str = "a value of the joint it makes, which Drive Joints and a drag of the part change in the view";
/// The same, for the sizes that only set a ratio.
const RATIO: &str = "sets how far one part moves the other; nothing in the view has this size";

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

/// The definition of Rack and Pinion Joint, as [`gear_pair_definition`].
pub(crate) fn rack_and_pinion_definition() -> Result<Registration, String> {
    definition(
        "joint.rack_pinion_joint",
        &["pinion", "rack"],
        &[
            ("radius", "radius_1", RATIO),
            ("angle", "phase", STARTS),
            ("position", "position", STARTS),
            ("limits[][0]", "limits_min", STARTS),
            ("limits[][1]", "limits_max", STARTS),
            ("rack_limits[][0]", "travel_min", STARTS),
            ("rack_limits[][1]", "travel_max", STARTS),
        ],
        &[("reverse", "coupling_options/reverse"), ("", "limits_1"), ("", "limits_2")],
    )
}

/// The definition of Threaded Joint, as [`gear_pair_definition`]. One list in the command holds the
/// limits of the turn and of the travel.
pub(crate) fn threaded_definition() -> Result<Registration, String> {
    definition(
        "joint.threaded",
        &["part"],
        &[
            ("pitch", "radius_1", RATIO),
            ("angle", "phase", STARTS),
            ("position", "position", STARTS),
            ("limits[][0]", "limits_min", STARTS),
            ("limits[][1]", "limits_max", STARTS),
            ("", "travel_min", STARTS),
            ("", "travel_max", STARTS),
        ],
        &[("reverse", "coupling_options/reverse"), ("", "limits_1"), ("", "limits_2")],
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
    let mut form = MechanismForm::new(command, ["10 mm".into(), "20 mm".into()], |mm| format!("{mm} mm"));
    // Every field, those a switch shows included.
    form.limits[0].0 = true;
    form.limits[1].0 = true;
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

/// A switch for limits and, while it is on, its least and most.
fn limit_rows<H: ToolBody>(host: &mut H, ids: [&'static str; 3], label: &str, (limited, least, most): &mut (bool, String, String)) -> bool {
    let [switch, min, max] = ids;
    let shown = *limited;
    let mut fields = vec![Field::toggle(switch, label, limited)];
    if shown {
        fields.push(Field::expr(min, "  Minimum", least, ""));
        fields.push(Field::expr(max, "  Maximum", most, ""));
    }
    host.show(fields)
}

/// The command OK runs.
pub fn commands(app: &SolveApp, f: &MechanismForm, inputs: &[SelInput]) -> Result<Vec<(String, Value)>, String> {
    let rack = f.is_rack();
    let ask = || {
        match f.command {
            "joint.threaded" => tr!("mechanism.pick_threaded"),
            "joint.rack_pinion_joint" => tr!("mechanism.pick_rack"),
            _ => tr!("mechanism.pick_gears"),
        }
        .to_string()
    };
    let origin = |i: usize| -> Result<Value, String> {
        let input = inputs.get(i).ok_or_else(ask)?;
        input.items.first().and_then(|x| snap_in(app, input, x)).map(|x| x.param).ok_or_else(ask)
    };
    let [ra, rb] = &f.sizes;
    let mut p = if f.is_thread() {
        json!({"part": origin(0)?, "pitch": ra.trim(), "reverse": f.reverse})
    } else if rack {
        json!({"pinion": origin(0)?, "rack": origin(1)?, "radius": ra.trim(), "reverse": f.reverse})
    } else {
        json!({"gear1": origin(0)?, "gear2": origin(1)?, "ra": ra.trim(), "rb": rb.trim(), "internal": f.internal, "reverse": f.reverse})
    };
    if let Some(Sel::Body { name, .. }) = inputs.last().and_then(|input| input.items.first())
        && let Some(frame) = occurrence_of_body(&app.session, name).filter(|o| *o != 0)
    {
        p["frame"] = json!(frame);
    }
    if !f.phase.trim().is_empty() && f.phase.trim() != NO_TURN {
        p[if f.slides() { "angle" } else { "phase" }] = json!(f.phase.trim());
    }
    if f.slides() && !f.position.trim().is_empty() && f.position != crate::dialogs::length_default(&app.session, "0") {
        p["position"] = json!(f.position.trim());
    }
    let [turn, travel] = &f.limits;
    let pair = |(on, least, most): &(bool, String, String)| on.then(|| json!([least.trim(), most.trim()]));
    let (turn, travel) = (pair(turn), pair(travel));
    if f.is_thread() {
        if turn.is_some() || travel.is_some() {
            p["limits"] = json!([turn, travel]);
        }
    } else {
        if let Some(turn) = turn {
            p["limits"] = json!([turn]);
        }
        if let Some(travel) = travel.filter(|_| rack) {
            p["rack_limits"] = json!([travel]);
        }
    }
    Ok(vec![(f.command.to_string(), p)])
}

/// While animating, the preview turns the first part a full turn, or back and forth between its
/// limits.
pub fn animate(s: &Session, f: &MechanismForm, cmds: &mut Vec<(String, Value)>) {
    if !f.animate {
        return;
    }
    let Some((_, p)) = cmds.first_mut() else { return };
    let (name, first) = match f.command {
        "joint.threaded" => (solidcraft_engine::cmd::automatic_threaded_name(&s.doc), ""),
        "joint.rack_pinion_joint" => (solidcraft_engine::cmd::automatic_rack_and_pinion_name(&s.doc), " pinion"),
        _ => (solidcraft_engine::cmd::automatic_gear_pair_name(&s.doc), " gear 1"),
    };
    p["name"] = json!(name);
    let end = |text: &str, kind: ValueKind| crate::length_input::eval(&s.doc, text, kind).ok();
    let between = |(limited, least, most): &(bool, String, String), kind| end(least, kind).zip(end(most, kind)).filter(|_| *limited);
    let [turn, travel] = &f.limits;
    let full = std::f64::consts::TAU;
    let turns = between(turn, ValueKind::Angle).or_else(|| {
        // Travel limits stop the turn too: played as far as they let it, two turns at most.
        let (lo, hi) = between(travel, ValueKind::Length).filter(|_| f.slides())?;
        let (lo, hi) = if f.is_thread() {
            // The pitch for each turn.
            let each = size(s, f, 0)? / full * if f.reverse { -1.0 } else { 1.0 };
            ((lo / each).min(hi / each), (lo / each).max(hi / each))
        } else {
            // The radius for each radian; which way depends on the picks, so both ways alike.
            let far = lo.abs().max(hi.abs()) / size(s, f, 0)?;
            (-far, far)
        };
        (lo > 0.0 || hi < full).then(|| {
            let hi = hi.min(lo.max(-full) + 2.0 * full);
            (lo.max(hi - 2.0 * full), hi)
        })
    });
    let turn = match turns {
        Some((lo, hi)) => crate::dialogs_assembly::back_and_forth(lo.to_degrees(), hi.to_degrees(), f.played),
        None => f.played * 360.0,
    };
    cmds.push(("joint.drive".into(), json!({"joint": format!("{name}{first}"), "value": turn})));
}
