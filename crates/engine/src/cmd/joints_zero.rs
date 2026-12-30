//! `joint.set_zero` (#44893): the position a joint stands at gets another number, zero unless one
//! is given, and no jointed part moves. The shift itself is the document's
//! ([`solidcraft_doc::Document::shift_joint_zero`]).

use serde_json::Value;
use solidcraft_doc::expr;
use solidcraft_doc::joints;
use solidcraft_doc::{CapturedJoint, Document, FeatureKind, ParamUser};

use super::{active_joint_values, index_of_value, joint_id, reply, resolve, solve_report, value};
use crate::params::bad;
use crate::schema::TypedContract;
use crate::schema::joints::{SetJointZeroParams, SetJointZeroResult, ValueUnit, ZeroShiftedResult};
use crate::schema::parameters::DrivenFeature;
use crate::{Result, Session};

pub(super) const SET_ZERO_CONTRACT: TypedContract<SetJointZeroParams> = TypedContract::new();

/// Why value `index` of joint `id` can't be given another zero now, with what to do instead;
/// `None` when it can. `joint.set_zero` refuses with it, and the window shows it before OK.
pub fn zero_problem(s: &Session, id: u64, index: usize) -> Option<String> {
    use crate::cmd::component_link::{LinkedJointAsk, linked_joint_refusal};
    if let Some(why) = linked_joint_refusal(s, id, LinkedJointAsk::Change) {
        return Some(why);
    }
    let j = s.doc.assembly.joints.iter().find(|j| j.id == id)?;
    if let Some(why) = joints::zero_refusal(j, index) {
        return Some(why);
    }
    if j.uses_any_occurrence(&s.doc.inactive_pattern_occurrences()) {
        return Some(format!(
            "joint `{}` refers to an occurrence that is not placed now (a suppressed or rolled-back pattern's copy, or one the active configuration suppresses): bring it back first, or set the zero in a configuration that has it",
            j.name
        ));
    }
    let name = j.value_param(index)?;
    let users = s.doc.param_places_parts(name, &|at| crate::cmd::parameters::pending_move_users(s, at));
    if users.is_empty() {
        return None;
    }
    let list: Vec<String> = users.iter().map(ParamUser::describe).collect();
    let saved = |f: &u64| s.doc.feature(*f).is_some_and(|f| matches!(f.kind, FeatureKind::CapturePosition { .. }));
    // What can go as a whole when its expression can stay with nothing.
    let mut instead = String::new();
    if users.iter().any(|u| matches!(u, ParamUser::Feature { feature, .. } if saved(feature))) {
        instead.push_str(", or delete that Capture Position");
    }
    if users.iter().any(|u| matches!(u, ParamUser::Configuration { .. })) {
        instead.push_str(", or give that configuration, rule or motion study a value of its own");
    }
    Some(format!(
        "`{name}`, the {} of joint `{}`, places other parts, which would move with its number: it is read by {}. Take `{name}` out of those expressions first{instead}; a motion link (joint.motion_link) follows this joint and keeps its part in place when the zero is set",
        j.kind.dofs().get(index).copied().unwrap_or("value"),
        j.name,
        list.join(", ")
    ))
}

/// The features that read value `index` of joint `id` under its name, by id and name: another zero
/// gives them another number, so they rebuild and may change shape.
pub fn zero_rebuilds(s: &Session, id: u64, index: usize) -> Vec<(u64, String)> {
    let name = s.doc.assembly.joints.iter().find(|j| j.id == id).and_then(|j| j.value_param(index));
    let features = name.map(|name| s.doc.features_using_param(name)).unwrap_or_default();
    features.into_iter().filter_map(|f| s.doc.feature(f)).map(|f| (f.id, f.name.clone())).collect()
}

pub(super) fn set_zero(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "joint.set_zero";
    let id = joint_id(s, p.get("joint"), cmd)?;
    let j = s.doc.assembly.joints.iter().find(|j| j.id == id).ok_or_else(|| bad(cmd, "joint"))?;
    let dofs = j.kind.dofs();
    let index = match p.get("value").filter(|v| !v.is_null()) {
        Some(v) => index_of_value(j, v, cmd)?,
        None if dofs.len() > 1 => {
            return Err(bad(cmd, format!("joint `{}` has more than one value: give `value`, one of {}", j.name, dofs.join(", "))));
        }
        None => 0,
    };
    let (joint_name, angle) = (j.name.clone(), j.kind.is_angle(index));
    let dof = dofs.get(index).copied().unwrap_or("value");
    if let Some(why) = zero_problem(s, id, index) {
        return Err(bad(cmd, why));
    }
    let to = p.get("to").filter(|v| !v.is_null()).map_or(Ok(0.0), |v| value(s, v, angle, cmd))?;

    // The parts where the joints have them, which is where they must stay.
    resolve(s);
    let now = active_joint_values(&s.doc).get(&id).and_then(|q| q.get(index)).copied().unwrap_or(0.0);
    if !now.is_finite() {
        return Err(bad(cmd, format!("joint `{joint_name}` has no position now: fix the joint first (joint.list says what is wrong)")));
    }
    let shown = |x: f64| if angle { x.to_degrees() } else { x };
    // Without a solve's rounding, so the expressions it is written into can be read.
    let shift = (shown(now - to) * 1e10).round() / 1e10;
    let by = if angle { shift.to_radians() } else { shift };
    let rebuilds = zero_rebuilds(s, id, index).into_iter().map(|(id, name)| DrivenFeature { id, name }).collect();

    let before = crate::cmd::motion::positions(s);
    let st = s.model.state();
    // The position has that number already: nothing to write, and no undo step.
    let done = match shift == 0.0 {
        true => joints::ZeroShifted::default(),
        false => s.doc_mut().shift_joint_zero(&st, id, index, by).map_err(|e| bad(cmd, e.to_string()))?,
    };
    if shift != 0.0
        && let Some((values, exprs)) = s.pending_joint_bases.get_mut(&id)
    {
        joints::shift_saved_values(values, exprs, index, by, angle);
    }
    let sol = resolve(s);
    keep_synced_capture(s, id);
    check_in_range(s, id, cmd)?;
    // The joints are solved on the model as it was, so this finds a part that a joint moves. One
    // placed by a feature that is still to rebuild is found before, by `zero_problem`.
    if let Some(part) = first_moved(&before, &crate::cmd::motion::positions(s)) {
        return Err(bad(
            cmd,
            format!(
                "another zero for the {dof} of joint `{joint_name}` would move {part}, so nothing was changed: take what places {part} by this joint's number out first (parameters.users lists what reads a named value)"
            ),
        ));
    }

    let feature_name = |f: &u64| s.doc.feature(*f).map_or_else(|| f.to_string(), |f| f.name.clone());
    let study_name = |m: &u64| s.doc.assembly.studies.iter().find(|x| x.id == *m).map_or_else(|| m.to_string(), |x| x.name.clone());
    let stands = active_joint_values(&s.doc).get(&id).and_then(|q| q.get(index)).copied().unwrap_or(0.0);
    reply(
        cmd,
        SetJointZeroResult {
            solved: solve_report(&sol, p),
            joint: id,
            value: dof.to_string(),
            index,
            was: expr::round_reported(shown(now)),
            now: expr::round_reported(shown(stands)),
            shift: expr::round_reported(shift),
            unit: if angle { ValueUnit::Deg } else { ValueUnit::Mm },
            rebuilds,
            shifted: ZeroShiftedResult {
                motion_links: done.links,
                captured_positions: done.captures.iter().map(feature_name).collect(),
                motion_studies: done.studies.iter().map(study_name).collect(),
                traces: done.traces,
                drawing_views: done.views.len(),
            },
            param_warnings: Vec::new(),
        },
    )
}

/// The capture the session last synchronized joint `id` from gets the number the design's capture
/// has now. Otherwise the refresh after the command would read the shifted capture as a new one
/// and put the joint back to it, over a drive not captured yet.
fn keep_synced_capture(s: &mut Session, id: u64) {
    let Some(now) = capture_in_effect(&s.doc, id) else { return };
    if let Some(captured) = s.last_capture_state.as_mut().and_then(|(_, joints)| joints.get_mut(&id)) {
        *captured = now;
    }
}

/// The last Capture Position before the history marker that saved joint `id`, worked out as the
/// evaluation does, so the two compare equal.
fn capture_in_effect(doc: &Document, id: u64) -> Option<CapturedJoint> {
    let built = doc.features.iter().take(doc.marker.unwrap_or(usize::MAX)).filter(|f| !f.suppressed);
    let captured = built.rev().find_map(|f| match &f.kind {
        FeatureKind::CapturePosition { joints, .. } => joints.iter().rev().find(|cj| cj.joint == id),
        _ => None,
    })?;
    Some(solidcraft_doc::eval_captured_joint(doc, &doc.evaluation_values(), captured).unwrap_or_else(|_| captured.clone()))
}

/// The joint's numbers stay within what a design saves: two large ones may add up to more.
fn check_in_range(s: &Session, id: u64, cmd: &str) -> Result<()> {
    let Some(j) = s.doc.assembly.joints.iter().find(|j| j.id == id) else { return Ok(()) };
    let limits = j.limits.iter().flatten().flat_map(|(lo, hi)| [*lo, *hi]);
    let all = j.values.iter().copied().chain(limits).chain(j.offset_xy).chain([j.offset, j.angle]);
    if all.into_iter().all(|x| x.is_finite() && x.abs() < solidcraft_doc::format::MAX_REAL) {
        return Ok(());
    }
    Err(bad(cmd, format!("joint `{}` would have an offset, a value or a limit beyond ±1e9: give a smaller `to`", j.name)))
}

/// The first part that is elsewhere `after` than `before`, by more than a joint solve's own rounding.
fn first_moved<'a>(before: &[(String, solidcraft_doc::Mat)], after: &'a [(String, solidcraft_doc::Mat)]) -> Option<&'a str> {
    let apart = |a: &solidcraft_doc::Mat, b: &solidcraft_doc::Mat| {
        a.iter().zip(b).enumerate().any(|(row, (x, y))| {
            let most = if row == 3 { joints::SOLVED_PLACEMENT_MM } else { joints::SOLVED_PLACEMENT_RAD };
            x.iter().zip(y).any(|(x, y)| (x - y).abs() > most)
        })
    };
    before.iter().zip(after).find(|((_, a), (_, b))| apart(a, b)).map(|(_, (name, _))| name.as_str())
}
