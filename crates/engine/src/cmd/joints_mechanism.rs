//! Mechanisms made in one step: the joints two parts move on and the motion link between them
//! (Gear Pair, `joint.gear_pair`; Rack and Pinion Joint, `joint.rack_pinion_joint`; Threaded Joint,
//! `joint.threaded`). Nothing of its own is saved: a mechanism is ordinary joints and an ordinary
//! motion link, which the commands for those list, edit and delete.

use super::*;
use crate::schema::joints::{GearPairParams, MechanismResult, RackAndPinionParams, ThreadedParams};

pub(super) const GEAR_PAIR_CONTRACT: TypedContract<GearPairParams> = TypedContract::new();
pub(super) const RACK_AND_PINION_CONTRACT: TypedContract<RackAndPinionParams> = TypedContract::new();
pub(super) const THREADED_CONTRACT: TypedContract<ThreadedParams> = TypedContract::new();

/// A part of a mechanism on the joint made for it.
struct Moving {
    /// The occurrence that moves.
    part: u64,
    joint: u64,
    /// Its origin, and the way its axis points, in the world.
    at: Vec3,
    axis: Vec3,
    warnings: Vec<String>,
}

/// The occurrence a mechanism's parts move in: `frame`, or the design itself.
fn frame_param(s: &Session, p: &Value, cmd: &str) -> Result<u64> {
    match p.get("frame").filter(|v| !v.is_null()) {
        Some(v) => occurrence_id(s, Some(v), cmd),
        None => Ok(0),
    }
}

/// The name a gear pair gets when none is given: `Gear Pair` and the first number that no joint's
/// name starts with.
pub fn automatic_gear_pair_name(doc: &Document) -> String {
    automatic_name(doc, "Gear Pair")
}

fn automatic_name(doc: &Document, kind: &str) -> String {
    let joints = &doc.assembly.joints;
    let taken = |name: &str| joints.iter().any(|j| j.name.strip_prefix(name).is_some_and(|rest| rest.is_empty() || rest.starts_with(' ')));
    (1..=joints.len().saturating_add(1)).map(|n| format!("{kind}{n}")).find(|name| !taken(name)).unwrap_or_else(|| kind.to_string())
}

/// Put the part that origin `key` is on, where it stands, on a joint of `kind` to `frame`, about or
/// along the origin's axis, within the limits in `limits`.
fn moving_part(s: &mut Session, p: &Value, (key, limits): (&str, &str), frame: u64, kind: &str, name: &str, cmd: &str) -> Result<Moving> {
    let given = p.get(key).ok_or_else(|| bad(cmd, format!("`{key}` is required: a round face or another joint origin on the part")))?;
    let at = origin_param(s, Some(given), cmd)?;
    let part = at.occurrence;
    let still = |id: u64| id == 0 || s.doc.occurrences.iter().any(|o| o.id == id && o.grounded);
    if part == 0 {
        return Err(bad(cmd, format!("`{key}` is on no component: give the part a component of its own first (component.from_bodies)")));
    }
    if part == frame {
        return Err(bad(cmd, format!("`{key}` is on the frame itself, which holds the part: pick two different components")));
    }
    if still(part) && still(frame) {
        return Err(bad(cmd, format!("{} is grounded, so it can't move: unground it first", occurrence_name(s, part))));
    }
    let world = s.doc.origin_world(&s.model.state(), &at).map_err(|e| bad(cmd, e.to_string()))?;
    let mut joint = json!({"type": kind, "a": frame, "b": part, "at": given, "name": name, "quiet": true});
    if let Some(limits) = p.get(limits) {
        joint["limits"] = limits.clone();
    }
    let made = as_built_joint(s, &joint, cmd)?;
    let id = made.get("joint").and_then(Value::as_u64).ok_or_else(|| EngineError::Other("the joint was not made".into()))?;
    let warnings = made.get("warnings").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect();
    Ok(Moving {
        part,
        joint: id,
        at: solidcraft_doc::apply_point(&world, Vec3::ZERO),
        axis: Vec3::new(world[2][0], world[2][1], world[2][2]),
        warnings,
    })
}

/// What a drive of `joint` to its start says when a contact, a closed loop or a limit kept it from
/// getting there: the link is made for where it stands, not for the start asked for.
fn stopped_short(s: &Session, joint: u64, driven: &Value) -> Vec<String> {
    let name = s.doc.assembly.joints.iter().find(|j| j.id == joint).map_or("", |j| j.name.as_str());
    let held = driven.get("held").and_then(Value::as_array).into_iter().flatten();
    held.map(|h| {
        let shown = |key: &str| h[key].as_f64().unwrap_or_default();
        let (at, asked, unit) = (shown("value"), shown("requested"), h["unit"].as_str().unwrap_or(""));
        format!("`{name}` starts at {at} {unit}, not at {asked} {unit}: {}", h["why"].as_str().unwrap_or("it can't get there"))
    })
    .collect()
}

/// `joint.gear_pair`: two parts, where they stand, each turn about their own axis in `frame`, and
/// the second turns with the first as gears of pitch radii `ra` and `rb` do.
pub(super) fn gear_pair(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "joint.gear_pair";
    let frame = frame_param(s, p, cmd)?;
    // Read first, so that a radius that can't be read is refused by its own name.
    let (ra, rb) = (size_param(s, p, "ra", cmd)?, size_param(s, p, "rb", cmd)?);
    let name = given_name(s, p, automatic_gear_pair_name);
    let one = moving_part(s, p, ("gear1", "limits"), frame, "revolute", &format!("{name} gear 1"), cmd)?;
    let mut two = moving_part(s, p, ("gear2", ""), frame, "revolute", &format!("{name} gear 2"), cmd)?;
    if one.part == two.part {
        return Err(bad(cmd, "both gears are on the same component: pick two different ones"));
    }
    // Gear 2 starts turned by the phase; the link then keeps it there.
    start_at(s, p, "phase", &mut two, (0, true), cmd)?;
    // Two axes picked from opposite ends point against each other, and a turn about one is then
    // the other way round about the other: gears still turn as gears do.
    let against = cad_geom::facing::opposed(one.axis, two.axis);
    let coupling = Coupling::Gear { ra, rb, internal: bool_(p, "internal").unwrap_or(false), reverse: reverse(p) != against };
    linked(s, p, cmd, name, [one, two], coupling)
}

/// Ties the second part's motion to the first's, and the reply.
fn linked(s: &mut Session, p: &Value, cmd: &str, name: String, [one, two]: [Moving; 2], coupling: Coupling) -> Result<Value> {
    let ends = [(one.joint, 0), (two.joint, 0)];
    tied(s, p, cmd, name, ends, coupling, vec![one.joint, two.joint], [one.warnings, two.warnings].concat())
}

/// [`linked`], between two values given as (joint, index).
#[allow(clippy::too_many_arguments)] // the reply's parts, named where it is called
fn tied(
    s: &mut Session,
    p: &Value,
    cmd: &str,
    name: String,
    [(a, ia), (b, ib)]: [(u64, usize); 2],
    coupling: Coupling,
    joints: Vec<u64>,
    warnings: Vec<String>,
) -> Result<Value> {
    let link =
        MotionLink { a, ia, b, ib, ratio: 1.0, offset: 0.0, coupling: Some(coupling), lift: Vec::new(), carried_cam: false, offset_expr: None };
    let made = couple(s, p, cmd, link)?;
    reply(cmd, MechanismResult { solved: made.solved, name, joints, link: made.link, ratio: made.ratio, warnings, param_warnings: Vec::new() })
}

/// The name in `name`, or the one `automatic` gives.
fn given_name(s: &Session, p: &Value, automatic: fn(&Document) -> String) -> String {
    let given = str_(p, "name").map(str::trim).filter(|n| !n.is_empty());
    given.map_or_else(|| automatic(&s.doc), str::to_string)
}

/// Moves a part from where it stands by the starting value of its joint in `key`, if there is one:
/// value `index`, an angle or a distance.
fn start_at(s: &mut Session, p: &Value, key: &str, part: &mut Moving, (index, angle): (usize, bool), cmd: &str) -> Result<()> {
    let start = p.get(key).filter(|v| !v.is_null()).map(|v| value(s, v, angle, cmd)).transpose()?;
    if let Some(v) = start.filter(|v| *v != 0.0) {
        let driven = solve_drive(s, &json!({"joint": part.joint, "index": index, "value": if angle { v.to_degrees() } else { v }, "quiet": true}))?;
        part.warnings.extend(stopped_short(s, part.joint, &driven));
    }
    Ok(())
}

/// The name a rack and pinion gets when none is given.
pub fn automatic_rack_and_pinion_name(doc: &Document) -> String {
    automatic_name(doc, "Rack and Pinion")
}

/// `joint.rack_pinion_joint`: a pinion that turns and a rack that slides, where they stand, in
/// `frame`, and the rack travels as the teeth of a pinion of pitch radius `radius` carry it.
pub(super) fn rack_and_pinion(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "joint.rack_pinion_joint";
    let frame = frame_param(s, p, cmd)?;
    let radius = size_param(s, p, "radius", cmd)?;
    let name = given_name(s, p, automatic_rack_and_pinion_name);
    let mut pinion = moving_part(s, p, ("pinion", "limits"), frame, "revolute", &format!("{name} pinion"), cmd)?;
    let mut rack = moving_part(s, p, ("rack", "rack_limits"), frame, "slider", &format!("{name} rack"), cmd)?;
    if pinion.part == rack.part {
        return Err(bad(cmd, "the pinion and the rack are on the same component: pick two different ones"));
    }
    start_at(s, p, "angle", &mut pinion, (0, true), cmd)?;
    start_at(s, p, "position", &mut rack, (0, false), cmd)?;
    // The rack goes the way the pinion's teeth push it on the side it lies, whichever ends the two
    // axes were picked from.
    let (axis, out, along) = (pinion.axis, rack.at - pinion.at, rack.axis);
    let against = cad_geom::vector::triple_product([axis.x, axis.y, axis.z], [out.x, out.y, out.z], [along.x, along.y, along.z]) < -1e-9;
    let coupling = Coupling::RackPinion { radius, reverse: reverse(p) != against };
    linked(s, p, cmd, name, [pinion, rack], coupling)
}

/// The name a threaded joint gets when none is given.
pub fn automatic_threaded_name(doc: &Document) -> String {
    automatic_name(doc, "Threaded Joint")
}

/// `joint.threaded`: a part that turns and slides along one axis in `frame`, where it stands, and
/// goes `pitch` along it for each turn, as a nut on a bolt does.
pub(super) fn threaded(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "joint.threaded";
    let frame = frame_param(s, p, cmd)?;
    let pitch = size_param(s, p, "pitch", cmd)?;
    let name = given_name(s, p, automatic_threaded_name);
    let mut part = moving_part(s, p, ("part", "limits"), frame, "cylindrical", &name, cmd)?;
    let (Some(turn), Some(travel)) = (value_index(s, part.joint, true), value_index(s, part.joint, false)) else {
        return Err(EngineError::Other("a cylindrical joint turns and slides".into()));
    };
    start_at(s, p, "angle", &mut part, (turn, true), cmd)?;
    start_at(s, p, "position", &mut part, (travel, false), cmd)?;
    let coupling = Coupling::Screw { pitch, reverse: reverse(p) };
    tied(s, p, cmd, name, [(part.joint, turn), (part.joint, travel)], coupling, vec![part.joint], part.warnings)
}
