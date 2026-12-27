//! Rotate Member: turn one frame member about its own line, and move it to touch two lines.
use super::{CommandSpec, not_in_sketch};
use crate::params::bad;
use crate::schema::features::FeatureResult;
use crate::schema::rotate_member::RotateMemberParams;
use crate::schema::{Contract, TypedContract, output_schema_for};
use crate::{Result, Session};
use serde_json::{Value, json};
use solidcraft_doc::expr::Expr;
use solidcraft_doc::{FeatureKind, PlaneRef, end_cap};
use solidcraft_geom::PlaneGeom;
use solidcraft_kernel::{ParallelTurnError, turn_to_parallel};
use solidcraft_values::Vec3;

const CONTRACT: TypedContract<RotateMemberParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] =
    &[CommandSpec::new("frame.rotate_member", "Rotate Member", crate::checked!("frame.rotate_member", rotate_member_cmd))
        .contract(&CONTRACT)
        .output(output_schema_for::<FeatureResult>)
        .at("WELDMENTS", "MODIFY")
        .icon("rotate_member")
        .enabled(not_in_sketch)
        .params(concat!("face: {face:[x,y,z],body,index,path?} a face of the frame member to turn, picked in world mm; angle: the angle the member is turned to about its own line, counter-clockwise looking back from the line's end (an angle or a parameter expression; 0 = as the Frame Member laid it, turned about the profile's centre). Adds a step after the Frame Member. parallel_to?: a straight edge, a sketch line ({sketch, curve}) or an axis: the angle is worked out once so the picked flat side ends up parallel to it (the nearest turn, within a quarter turn of the member's current one), and only that angle is stored, not the line; it wins over `angle` when both are given. line_1?, line_2?: lines as parallel_to's: the turned member is then moved square to its own line until its outside just touches them, seen along the member, on the side of each its centre is on (one of them alone with parallel_to: that line too); only the move is stored. move_across?, move_up?: that move, along the profile's x and y before the turn (lengths or expressions, default 0); the lines win over them", feature_common_doc!()))];

fn rotate_member_cmd(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "frame.rotate_member";
    let args: RotateMemberParams = crate::schema::read(cmd, p)?;
    let allowed = CONTRACT.allowed_keys();
    if let Some(key) = p.as_object().and_then(|object| object.keys().find(|key| !allowed.contains(key.as_str()))) {
        return Err(bad(cmd, format!("unknown parameter `{key}`")));
    }
    let pick = args.face;
    let mut value = json!({"face": pick.face.0, "body": pick.body, "index": pick.index});
    if let Some(path) = pick.path {
        value["path"] = json!(path);
    }
    let plane = super::sketch::face::capture(s, &value, cmd)?;
    // Pin each member's name to its line, so the step finds its member after renames and when
    // other lines come and go.
    if let Some(anchor) = super::sketch::face::anchor(&plane)
        && let Some(pins) = super::browser::member_pins(s, anchor.target.origin_feature)
    {
        let source = s.doc_mut().feature_mut(anchor.target.origin_feature).ok_or_else(|| bad(cmd, "the member's feature disappeared"))?;
        if let FeatureKind::FrameMember { names, .. } = &mut source.kind {
            if names.len().saturating_add(pins.keys().filter(|id| !names.contains_key(*id)).count()) > solidcraft_doc::frame::MAX_MEMBERS {
                return Err(bad(cmd, "too many member names to pin"));
            }
            names.extend(pins);
            source.body_names.clear();
        }
    }
    let member = end_cap::member(&s.doc, &s.model.state(), &plane).map_err(|_| bad(cmd, "Select a face of a frame member"))?;
    // First: activating the member's component can't help a member inside a component.
    if super::sketch::face::anchor(&plane).is_some_and(|anchor| !anchor.path.is_empty()) {
        return Err(bad(cmd, "not supported yet: rotating a member inside a component"));
    }
    if s.doc.feature(member.feature.0).is_none_or(|f| f.component != s.active_component) {
        return Err(bad(cmd, "Activate the member's component"));
    }
    let angle = match p.get("parallel_to").filter(|v| !v.is_null()) {
        Some(target) => parallel_angle(s, &plane, &member, target, cmd)?,
        None => args.angle.ok_or_else(|| bad(cmd, "`angle` or `parallel_to` is required"))?.0,
    };
    let given = |v: &Option<Value>| v.clone().filter(|v| !v.is_null());
    let lines: Vec<Value> = [given(&args.line_1), given(&args.line_2)].into_iter().flatten().collect();
    let [move_across, move_up] = if lines.is_empty() {
        [args.move_across, args.move_up].map(|e| e.map(|e| e.0))
    } else {
        // Before the lines, so a bad angle says so itself.
        super::features::check_expr(s, &angle, solidcraft_doc::expr::Kind::Angle, cmd, "Angle")?;
        let radians = s.doc.eval(&angle, solidcraft_doc::expr::Kind::Angle).map_err(|e| bad(cmd, e.to_string()))?;
        let other = given(&args.parallel_to).filter(|_| lines.len() == 1);
        let lines: Vec<Value> = lines.into_iter().chain(other).collect();
        member_touching(s, None, &member, radians, &lines_to_touch(s, &member, &lines)?)?.map(|v| Some(Expr::new(format!("{v} mm"))))
    };
    let kind = FeatureKind::FrameMemberTurn { member, angle, move_across, move_up };
    for (label, expr, kind) in kind.inputs() {
        super::features::check_expr(s, &expr, kind, cmd, label)?;
    }
    super::features::add_feature_in(s, p, kind, false)
}

/// `lines` (as `parallel_to` takes them) as a point and a direction each, in the frame `member` is laid out in.
pub fn lines_to_touch(s: &Session, member: &end_cap::Member, lines: &[Value]) -> Result<Vec<(Vec3, Vec3)>> {
    let cmd = "frame.rotate_member";
    let line_err = || bad(cmd, "Select a straight edge, a sketch line or an axis");
    let (vals, world) = (s.doc.evaluation_values(), s.world_state()?);
    // The lines are picked in the world as it is shown, the member is laid out in its component's frame.
    let placed = s.placed_document();
    let component = s.doc.feature(member.feature.0).map_or(0, |f| f.component);
    let shown = if component == s.active_component { s.active_component_frame() } else { placed.component_transform(component) };
    let home = solidcraft_doc::mat_inverse(&shown).ok_or_else(|| bad(cmd, "the member's placement is degenerate"))?;
    lines
        .iter()
        .map(|line| {
            let geo = super::construct::geo(s, Some(line), cmd, "line_1").map_err(|_| line_err())?;
            let (p, d) = solidcraft_doc::construct::straight_line(&placed, &vals, &world, &geo).map_err(|_| line_err())?;
            Ok((solidcraft_doc::apply_point(&home, p), solidcraft_doc::apply_vector(&home, d)))
        })
        .collect()
}

/// How far `member`, turned to `angle` (radians), is moved to just touch `lines` (one or two, [`lines_to_touch`]),
/// along its profile's x and y before the turn (mm). `step`: the Rotate step being edited, left out with the steps
/// after it, as `timeline.redefine` runs the command.
pub fn member_touching(s: &Session, step: Option<u64>, member: &end_cap::Member, angle: f64, lines: &[(Vec3, Vec3)]) -> Result<[f64; 2]> {
    let mut doc = std::borrow::Cow::Borrowed(&*s.doc);
    if let Some(id) = step
        && let Some(at) = doc.feature_index(id)
    {
        let doc = doc.to_mut();
        doc.marker = Some(at.saturating_add(1));
        if let Some(f) = doc.feature_mut(id) {
            f.suppressed = true;
        }
    }
    let by = end_cap::member_touching(&doc, &s.model.state(), member, angle, lines).map_err(|e| bad("frame.rotate_member", e.to_string()))?;
    // To a nanometre, as the angle is to a billionth of a degree.
    Ok(by.map(|v| (v * 1e6).round() / 1e6 + 0.0))
}

/// The angle that lays the picked side of `member` parallel to `target`: its current turn, less
/// any full turns, plus the kernel's delta, as a degree expression.
fn parallel_angle(s: &Session, plane: &PlaneRef, member: &end_cap::Member, target: &Value, cmd: &str) -> Result<Expr> {
    let line_err = || bad(cmd, "Select a straight edge, a sketch line or an axis");
    let geo = super::construct::geo(s, Some(target), cmd, "parallel_to").map_err(|_| line_err())?;
    let vals = s.doc.evaluation_values();
    let state = s.world_state()?;
    let line = solidcraft_doc::construct::straight_direction(&s.placed_document(), &vals, &state, &geo).map_err(|_| line_err())?;
    let axis = end_cap::member_axis(&s.doc, &s.model.state(), member).map_err(|_| bad(cmd, "Select a face of a frame member"))?;
    let PlaneRef::Face { plane: picked, .. } = plane else { return Err(bad(cmd, "Select a face of a frame member")) };
    let normal = picked.normal();
    let v = |v: Vec3| scx_num::vector3d::Vec3::new(v.x, v.y, v.z);
    // A side's normal may lean off square by a millionth (1e-6 mm over 1 mm), as before.
    let near = solidcraft_kernel::Near::new(scx_num::units::Length::from_mm(1e-6), scx_num::units::Length::from_mm(1.0))
        .map_err(|e| bad(cmd, e.to_string()))?;
    let delta = turn_to_parallel(v(axis), v(normal), v(line), &near).map_err(|e| match e {
        ParallelTurnError::NotASide => bad(cmd, "The member's face must be a flat side"),
        ParallelTurnError::AlongAxis => bad(cmd, "That line runs along the member: its sides are already parallel to it"),
        _ => line_err(),
    })?;
    let current =
        solidcraft_doc::frame::member_turns(&s.doc, &vals, member.feature).get(&member.line).map_or(0.0, |(_, radians)| half_turns(*radians));
    let degrees = (current + delta).to_degrees();
    if !degrees.is_finite() {
        return Err(bad(cmd, "the turn is out of range"));
    }
    let degrees = (degrees * 1e9).round() / 1e9;
    Ok(Expr::new(format!("{degrees} deg")))
}

/// A turn reduced to [-180°, 180°), so -30° stays -30°. Reduced by whole turns first, as the
/// member is built: a huge turn then keeps its delta (adding 180° to it first would round away).
pub(super) fn half_turns(radians: f64) -> f64 {
    use std::f64::consts::{PI, TAU};
    (radians.rem_euclid(TAU) + PI).rem_euclid(TAU) - PI
}
