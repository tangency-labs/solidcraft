//! Mechanisms made in one step: the joints two parts move on and the motion link between them
//! (Gear Pair, `joint.gear_pair`). Nothing of its own is saved: a mechanism is ordinary joints and
//! an ordinary motion link, which the commands for those list, edit and delete.

use super::*;
use crate::schema::joints::{GearPairParams, MechanismResult};

pub(super) const GEAR_PAIR_CONTRACT: TypedContract<GearPairParams> = TypedContract::new();

/// A part of a mechanism on the joint made for it.
struct Moving {
    /// The occurrence that moves.
    part: u64,
    joint: u64,
    /// The way its axis points, in the world.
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
/// along the origin's axis.
fn moving_part(s: &mut Session, p: &Value, key: &str, frame: u64, kind: &str, name: &str, cmd: &str) -> Result<Moving> {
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
    if let Some(limits) = p.get("limits").filter(|_| key == "gear1") {
        joint["limits"] = limits.clone();
    }
    let made = as_built_joint(s, &joint, cmd)?;
    let id = made.get("joint").and_then(Value::as_u64).ok_or_else(|| EngineError::Other("the joint was not made".into()))?;
    let warnings = made.get("warnings").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect();
    Ok(Moving { part, joint: id, axis: Vec3::new(world[2][0], world[2][1], world[2][2]), warnings })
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
    let phase = p.get("phase").filter(|v| !v.is_null()).map(|v| value(s, v, true, cmd)).transpose()?;
    let given = str_(p, "name").map(str::trim).filter(|n| !n.is_empty());
    let name = given.map_or_else(|| automatic_gear_pair_name(&s.doc), str::to_string);
    let one = moving_part(s, p, "gear1", frame, "revolute", &format!("{name} gear 1"), cmd)?;
    let two = moving_part(s, p, "gear2", frame, "revolute", &format!("{name} gear 2"), cmd)?;
    if one.part == two.part {
        return Err(bad(cmd, "both gears are on the same component: pick two different ones"));
    }
    // Gear 2 starts turned by the phase; the link then keeps it there.
    let mut short = Vec::new();
    if let Some(turn) = phase.filter(|t| *t != 0.0) {
        let driven = solve_drive(s, &json!({"joint": two.joint, "value": turn.to_degrees(), "quiet": true}))?;
        short = stopped_short(s, two.joint, &driven);
    }
    // Two axes picked from opposite ends point against each other, and a turn about one is then
    // the other way round about the other: gears still turn as gears do.
    let against = cad_geom::facing::opposed(one.axis, two.axis);
    let coupling = Coupling::Gear { ra, rb, internal: bool_(p, "internal").unwrap_or(false), reverse: reverse(p) != against };
    let link = MotionLink {
        a: one.joint,
        ia: 0,
        b: two.joint,
        ib: 0,
        ratio: 1.0,
        offset: 0.0,
        coupling: Some(coupling),
        lift: Vec::new(),
        carried_cam: false,
        offset_expr: None,
    };
    let made = couple(s, p, cmd, link)?;
    let warnings = [one.warnings, two.warnings, short].concat();
    reply(
        cmd,
        MechanismResult {
            solved: made.solved,
            name,
            joints: vec![one.joint, two.joint],
            link: made.link,
            ratio: made.ratio,
            warnings,
            param_warnings: Vec::new(),
        },
    )
}
