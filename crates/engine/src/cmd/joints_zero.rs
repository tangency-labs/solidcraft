//! `joint.set_zero` (#44893): the position a joint stands at gets another number, zero unless one
//! is given, and no part moves. The shift itself is the document's
//! ([`solidcraft_doc::Document::shift_joint_zero`]). The result is evaluated and every part's place
//! compared: a zero that moves one is refused.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;
use solidcraft_doc::expr;
use solidcraft_doc::joints;
use solidcraft_doc::{CapturedJoint, Document, FeatureKind, ParamUser};

use super::{active_joint_values, index_of_value, joint_id, reply, resolve, solve_report, value};
use crate::params::bad;
use crate::schema::TypedContract;
use crate::schema::joints::{SetJointZeroParams, SetJointZeroResult, ValueUnit, ZeroShiftedResult};
use crate::schema::parameters::{DrivenFeature, FailedFeature};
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
    reader_problem(s, j, index, name, &part_readers(s, name))
}

/// What places a part by the parameter `name`, now or later, in the design or in a move or a
/// position that is not captured yet. A joint that is gone has no position to go back to.
fn part_readers(s: &Session, name: &str) -> Vec<ParamUser> {
    let here = |u: &ParamUser| !matches!(u, ParamUser::Joint { joint, .. } if s.doc.joint(*joint).is_none());
    s.doc.param_places_parts(name, &|at| {
        let mut users = crate::cmd::parameters::pending_move_users(s, at);
        users.extend(crate::cmd::parameters::pending_joint_base_users(s, at).into_iter().filter(here));
        users
    })
}

/// Why the number of value `index` of joint `j`, named `name`, can't change, when `users` read it.
fn reader_problem(s: &Session, j: &joints::Joint, index: usize, name: &str, users: &[ParamUser]) -> Option<String> {
    if users.is_empty() {
        return None;
    }
    let list: Vec<String> = users.iter().map(ParamUser::describe).collect();
    let saved = |f: &u64| s.doc.feature(*f).is_some_and(|f| matches!(f.kind, FeatureKind::CapturePosition { .. }));
    // A value or the one before a capture, not a limit (`distance minimum`).
    let own_position =
        |id: &u64, input: &str| s.doc.joint(*id).is_some_and(|j| j.kind.dofs().contains(&input.strip_suffix(" (before capture)").unwrap_or(input)));
    // What can go as a whole when its expression can stay with nothing.
    let mut instead = String::new();
    if users.iter().any(|u| matches!(u, ParamUser::Feature { feature, .. } if saved(feature))) {
        instead.push_str(", or delete that Capture Position");
    }
    if users.iter().any(|u| matches!(u, ParamUser::Configuration { .. })) {
        instead.push_str(", or give that configuration, rule or motion study a value of its own");
    }
    if users.iter().any(|u| matches!(u, ParamUser::Joint { joint, input, .. } if own_position(joint, input))) {
        instead
            .push_str(", or delete the joint that follows it and make it again at a number (joint.drive keeps the old position for Revert Position)");
    }
    Some(format!(
        "`{name}`, the {} of joint `{}`, gets another number with another zero, and a part is placed, limited or switched by it: it is read by {}. Take `{name}`, or what follows it, out of those expressions first{instead}; a motion link (joint.motion_link) follows this joint and keeps its part in place when the zero is set",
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

    // The parts where the design has them, which is where they must stay. A command run before this
    // one in the same step may have left the design to be evaluated.
    if s.model.is_stale() || !s.model.fingerprinted_for(&s.doc) {
        s.refresh();
    }
    resolve(s);
    let now = active_joint_values(&s.doc).get(&id).and_then(|q| q.get(index)).copied().unwrap_or(0.0);
    if !now.is_finite() {
        return Err(bad(cmd, format!("joint `{joint_name}` has no position now: fix the joint first (joint.list says what is wrong)")));
    }
    let shown = |x: f64| if angle { x.to_degrees() } else { x };
    // Without a solve's rounding, so the expressions it is written into can be read.
    let shift = (shown(now - to) * 1e10).round() / 1e10;
    let by = if angle { shift.to_radians() } else { shift };
    let rebuilds: Vec<DrivenFeature> = zero_rebuilds(s, id, index).into_iter().map(|(id, name)| DrivenFeature { id, name }).collect();

    let before = Standing::of(s);
    // The position has that number already: nothing to write, and no undo step.
    let done = match shift == 0.0 {
        true => joints::ZeroShifted::default(),
        false => {
            let st = s.model.state();
            s.doc_mut().shift_joint_zero(&st, id, index, by).map_err(|e| bad(cmd, e.to_string()))?
        }
    };
    if shift != 0.0
        && let Some((values, exprs)) = s.pending_joint_bases.get_mut(&id)
    {
        joints::shift_saved_values(values, exprs, index, by, angle);
    }
    let sol = resolve(s);
    keep_synced_capture(s, id);
    check_in_range(s, id, cmd)?;
    if shift != 0.0 {
        // The design as it is after the command, evaluated: `execute` takes this evaluation as its
        // own, and puts the design back as it was when this returns an error.
        s.refresh();
        if let Some(why) = before.changed(s, id, index, &rebuilds) {
            // What the evaluation found goes with the design it was of.
            s.joint_param_cycle = None;
            return Err(bad(cmd, why));
        }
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

/// What another zero may not change: which features and joints fail, where every part stands, what
/// the driven dimensions measure, and whether the design keeps to the limits its rules hold on an
/// edit.
struct Standing {
    /// The features that can't be built, and the joints in error or in conflict.
    failing: BTreeSet<u64>,
    loose: BTreeSet<u64>,
    /// By the occurrences that lead to the part: its name and its place.
    parts: BTreeMap<Vec<u64>, (String, solidcraft_doc::Mat)>,
    driven: BTreeMap<String, expr::Value>,
    within_limits: bool,
}

impl Standing {
    fn of(s: &Session) -> Standing {
        // In the order of `positions`: the occurrences, then the copies in flexible ones.
        let copies = s.doc.posed_worlds().into_iter().map(|c| [c.occurrence].into_iter().chain(c.through).chain([c.inner]).collect::<Vec<u64>>());
        let paths: Vec<Vec<u64>> = s.doc.occurrences.iter().map(|o| vec![o.id]).chain(copies).collect();
        let stand = crate::cmd::motion::positions(s);
        let mut parts: BTreeMap<_, _> = paths.into_iter().zip(stand.iter().map(|(name, world)| (name.to_string(), *world))).collect();
        // A move not captured yet is on top of the occurrence's place: under 0, which is no occurrence.
        for (id, moved) in &s.pending_moves {
            let name = s.doc.occurrences.iter().find(|o| o.id == *id).map(|o| o.name.clone()).unwrap_or_default();
            parts.insert(vec![0, *id], (name, *moved));
        }
        let failing = s.model.results.iter().filter(|r| FailedFeature::message(r).is_some()).map(|r| r.id).collect();
        let issues = s.joint_issues();
        let loose = issues.errors.keys().chain(issues.conflicts.keys()).copied().collect();
        Standing { failing, loose, parts, driven: s.model.state().driven_params(), within_limits: s.doc.check_edit_limits().is_ok() }
    }

    /// The first feature that fails or joint that has lost its place with the new number, and not
    /// before it. A joint that lost its origin leaves its part where it was, so no move shows it.
    fn broken(&self, s: &Session, j: &joints::Joint, index: usize, rebuilt: &[DrivenFeature]) -> Option<String> {
        let mut results = s.model.results.iter().filter(|r| !self.failing.contains(&r.id));
        let feature = results.find_map(|r| Some(format!("`{}` can't be built: {}", r.name, FailedFeature::message(r)?)));
        let issues = s.joint_issues();
        let joint = || {
            let mut new = issues.errors.iter().chain(&issues.conflicts).filter(|(id, _)| !self.loose.contains(*id));
            new.find_map(|(id, why)| Some(format!("joint `{}` can't hold its part: {why}", s.doc.joint(*id)?.name)))
        };
        let what = feature.or_else(joint)?;
        let angle = j.kind.is_angle(index);
        let at = active_joint_values(&s.doc).get(&j.id).and_then(|q| q.get(index)).copied().unwrap_or(0.0);
        let number = expr::round_reported(if angle { at.to_degrees() } else { at });
        let unit = if angle { "deg" } else { "mm" };
        let dof = j.kind.dofs().get(index).copied().unwrap_or("value");
        let what = what.trim_end_matches('.');
        let readers: Vec<String> = rebuilt.iter().take(8).map(|f| format!("`{}`", f.name)).collect();
        let or = match j.value_param(index) {
            Some(name) if !readers.is_empty() => format!(", or take `{name}` out of what reads it first ({})", readers.join(", ")),
            _ => String::new(),
        };
        Some(format!(
            "with {number} {unit} as the {dof} of joint `{}`, {what}. Nothing was changed: give this position another number (`to`){or}",
            j.name
        ))
    }

    /// What is not as it was once the evaluated design has another zero for value `index` of joint
    /// `id`, with what to do instead; `None` when all is. `rebuilt` are the features that read it.
    fn changed(&self, s: &Session, id: u64, index: usize, rebuilt: &[DrivenFeature]) -> Option<String> {
        let now = Standing::of(s);
        let j = s.doc.joint(id)?;
        let dof = j.kind.dofs().get(index).copied().unwrap_or("value");
        if let Some(why) = self.broken(s, j, index, rebuilt) {
            return Some(why);
        }
        let moved = self.parts.iter().filter(|(path, (_, was))| now.parts.get(*path).is_none_or(|(_, at)| joints::placement_moved(was, at)));
        let new = now.parts.iter().filter(|(path, _)| !self.parts.contains_key(*path));
        let names: Vec<&str> = moved.chain(new).map(|(_, (name, _))| name.as_str()).collect();
        if let Some(first) = names.first() {
            let parts = match names.len() {
                1 => format!("`{first}`"),
                n => format!("`{first}` and {} more", n - 1),
            };
            let readers: Vec<String> = rebuilt.iter().take(8).map(|f| format!("`{}`", f.name)).collect();
            let why = match j.value_param(index) {
                Some(name) if !readers.is_empty() => format!(
                    "{} read `{name}` and would be built with the new number, and the part is joined to, mirrored across or patterned along one of them or what is built on it. Take `{name}` out of that feature first, or place the part by something else",
                    readers.join(", ")
                ),
                _ => "take what places it by this joint's number out first (parameters.users lists what reads a named value)".into(),
            };
            return Some(format!("another zero for the {dof} of joint `{}` would move {parts}, so nothing was changed: {why}", j.name));
        }
        // A sketch built on what was rebuilt may measure something else now.
        let same = |a: &expr::Value, b: &expr::Value| (a.v - b.v).abs() <= 1e-9;
        for d in now.driven.iter().filter(|(d, v)| self.driven.get(*d).is_none_or(|was| !same(was, v))).map(|(d, _)| d) {
            let mut users = part_readers(s, d);
            if let (false, Some(of), Some(name)) = (users.is_empty(), s.doc.driven_param(d), j.value_param(index)) {
                users.insert(0, ParamUser::Feature { feature: of.feature_id, name: of.feature_name, input: format!("driven dimension {d}") });
                return reader_problem(s, j, index, name, &users);
            }
        }
        // The limits a rule holds on an ordinary edit are held here too.
        let broken = s.doc.check_edit_limits().err().filter(|_| self.within_limits)?;
        Some(format!(
            "another zero for the {dof} of joint `{}` gives a parameter a value it may not have: {broken}. Change that rule first, or give another `to`",
            j.name
        ))
    }
}
