//! `joint.set_zero` (#44893): the position a joint stands at gets another number, zero unless one
//! is given, and no jointed part moves. The shift itself is the document's
//! ([`solidcraft_doc::Document::shift_joint_zero`]).

use serde_json::Value;
use solidcraft_doc::expr;
use solidcraft_doc::joints;

use super::{active_joint_values, index_of_value, joint_id, reply, resolve, solve_report, value};
use crate::params::bad;
use crate::schema::TypedContract;
use crate::schema::joints::{SetJointZeroParams, SetJointZeroResult, ValueUnit, ZeroShiftedResult};
use crate::schema::parameters::DrivenFeature;
use crate::{Result, Session};

pub(super) const SET_ZERO_CONTRACT: TypedContract<SetJointZeroParams> = TypedContract::new();

pub(super) fn set_zero(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "joint.set_zero";
    let id = joint_id(s, p.get("joint"), cmd)?;
    if let Some(why) = crate::cmd::component_link::linked_joint_refusal(s, id, crate::cmd::component_link::LinkedJointAsk::Change) {
        return Err(bad(cmd, why));
    }
    let j = s.doc.assembly.joints.iter().find(|j| j.id == id).ok_or_else(|| bad(cmd, "joint"))?;
    let dofs = j.kind.dofs();
    let index = match p.get("value").filter(|v| !v.is_null()) {
        Some(v) => index_of_value(j, v, cmd)?,
        None if dofs.len() > 1 => {
            return Err(bad(cmd, format!("joint `{}` has more than one value: give `value`, one of {}", j.name, dofs.join(", "))));
        }
        None => 0,
    };
    if let Some(why) = joints::zero_refusal(j, index) {
        return Err(bad(cmd, why));
    }
    if j.uses_any_occurrence(&s.doc.inactive_pattern_occurrences()) {
        return Err(bad(
            cmd,
            format!(
                "joint `{}` refers to an occurrence that is not placed now (a suppressed or rolled-back pattern's copy, or one the active configuration suppresses): bring it back first, or set the zero in a configuration that has it",
                j.name
            ),
        ));
    }
    let (joint_name, angle) = (j.name.clone(), j.kind.is_angle(index));
    let dof = dofs.get(index).copied().unwrap_or("value");
    let named = j.value_param(index).map(str::to_string);
    if let Some(name) = &named {
        let mut users = s.doc.param_places_parts(name);
        users.extend(crate::cmd::parameters::pending_move_users(s, name));
        if !users.is_empty() {
            let list: Vec<String> = users.iter().map(solidcraft_doc::ParamUser::describe).collect();
            return Err(bad(
                cmd,
                format!(
                    "`{name}`, the {dof} of joint `{joint_name}`, places other parts, which would move with its number: it is read by {}. Take `{name}` out of those expressions first; a motion link (joint.motion_link) follows this joint and keeps its part in place when the zero is set",
                    list.join(", ")
                ),
            ));
        }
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
    let rebuilds: Vec<DrivenFeature> = named
        .iter()
        .flat_map(|name| s.doc.features_using_param(name))
        .filter_map(|f| s.doc.feature(f))
        .map(|f| DrivenFeature { id: f.id, name: f.name.clone() })
        .collect();

    let before = crate::cmd::motion::positions(s);
    let st = s.model.state();
    let done = s.doc_mut().shift_joint_zero(&st, id, index, by).map_err(|e| bad(cmd, e.to_string()))?;
    if let Some((values, exprs)) = s.pending_joint_bases.get_mut(&id) {
        joints::shift_saved_values(values, exprs, index, by, angle);
    }
    let sol = resolve(s);
    check_in_range(s, id, cmd)?;
    // Whatever this command does not know of that places a part by the value: nothing is changed.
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
