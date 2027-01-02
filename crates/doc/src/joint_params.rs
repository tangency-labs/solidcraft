//! A joint's value as a read-only parameter: the joint names a value, and expressions, features
//! and other joints read its current number under that name. The number is the joint's own
//! effective value ([`crate::joints::joint_values`]: after motion links and limits), so nothing
//! but the name is stored.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use crate::expr::{self, Value};
use crate::joints::{self, Joint, JointKind};
use crate::{DocError, Document, ParamUser, Result};

/// A named joint value.
#[derive(Clone, Debug, PartialEq)]
pub struct JointValueParam {
    pub name: String,
    pub joint: u64,
    pub joint_name: String,
    /// The value's index in `Joint::values`.
    pub index: usize,
    /// The value's name on its joint kind (`distance`, `angle`, ...).
    pub dof: &'static str,
    pub is_angle: bool,
    /// Millimetres for a length, radians for an angle.
    pub value: Value,
    pub suppressed: bool,
}

impl Document {
    /// Whether any joint names a value as a parameter. Everything the feature adds to a refresh
    /// is skipped when this is false.
    pub fn has_joint_value_params(&self) -> bool {
        self.assembly.joints.iter().any(|j| j.value_params.iter().any(Option::is_some))
    }

    /// Every named joint value, in the order of the joints.
    pub fn joint_value_params(&self) -> Vec<JointValueParam> {
        if !self.has_joint_value_params() {
            return Vec::new();
        }
        let values = joints::joint_values(&self.assembly);
        let mut out = Vec::new();
        for j in &self.assembly.joints {
            for (index, name) in j.value_params.iter().enumerate() {
                let Some(name) = name else { continue };
                let Some(&dof) = j.kind.dofs().get(index) else { continue };
                let is_angle = j.kind.is_angle(index);
                let Some(v) = values.get(&j.id).and_then(|q| q.get(index)).copied().filter(|v| v.is_finite()) else { continue };
                out.push(JointValueParam {
                    name: name.clone(),
                    joint: j.id,
                    joint_name: j.name.clone(),
                    index,
                    dof,
                    is_angle,
                    value: if is_angle { Value::angle(v) } else { Value::length(v) },
                    suppressed: j.suppressed,
                });
            }
        }
        out
    }

    /// The named joint values by name: what expressions read.
    pub(crate) fn joint_value_table(&self) -> BTreeMap<String, Value> {
        self.joint_value_params().into_iter().map(|p| (p.name, p.value)).collect()
    }

    /// The named values of `self` that are not what `before` had under that name: moved by more
    /// than a joint solve's own rounding ([`joints::SOLVED_PLACEMENT_MM`], a loop solve keeps its
    /// loops closed only that closely), or new. What a settle loop compares from one pass to
    /// the next.
    pub fn joint_values_moved_since(&self, before: &Document) -> Vec<JointValueParam> {
        let was = before.joint_value_params();
        self.joint_value_params()
            .into_iter()
            .filter(|p| {
                let tolerance = if p.is_angle { joints::SOLVED_PLACEMENT_RAD } else { joints::SOLVED_PLACEMENT_MM };
                !was.iter().any(|q| q.name == p.name && q.joint == p.joint && q.index == p.index && (q.value.v - p.value.v).abs() <= tolerance)
            })
            .collect()
    }

    /// Whether `name` is a joint's value parameter.
    pub fn is_joint_value_param(&self, name: &str) -> bool {
        self.assembly.joints.iter().any(|j| j.value_params.iter().any(|p| p.as_deref() == Some(name)))
    }

    /// The named joint value `name`, if there is one.
    pub fn joint_value_param(&self, name: &str) -> Option<JointValueParam> {
        self.joint_value_params().into_iter().find(|p| p.name == name)
    }

    /// Why `name`, when it is a joint's value, cannot be edited as a parameter.
    pub fn joint_value_edit_refusal(&self, name: &str) -> Option<String> {
        let (j, _) = self.joint_value_owner(name)?;
        Some(format!("`{name}` is the value of joint `{}`; drive the joint to change it", j.name))
    }

    pub(crate) fn joint_value_owner(&self, name: &str) -> Option<(&Joint, usize)> {
        self.assembly.joints.iter().find_map(|j| j.value_params.iter().position(|p| p.as_deref() == Some(name)).map(|i| (j, i)))
    }

    /// Name value `index` of joint `joint` as a read-only parameter, or clear its name (`None`).
    /// The name follows the rules of a driven dimension's: flat, unused, not a unit or a
    /// constant. A name an expression reads is not cleared, and a name is refused when it would
    /// make a joint's value depend on itself or when a Component Pattern would read it.
    pub fn set_joint_value_param(&mut self, joint: u64, index: usize, name: Option<&str>) -> Result<()> {
        let name = name.map(str::trim);
        let j = self.assembly.joints.iter().find(|j| j.id == joint).ok_or_else(|| DocError::Unknown(format!("joint {joint}")))?;
        if j.kind.dofs().get(index).is_none() {
            return Err(DocError::Invalid(format!("joint `{}` has no value {index}", j.name)));
        }
        let current = j.value_param(index).map(str::to_string);
        match name {
            Some(n) => {
                if let Some(why) = self.flat_parameter_name_problem(n) {
                    return Err(DocError::Invalid(why));
                }
                if current.as_deref() != Some(n) && self.name_taken(n) {
                    return Err(DocError::Invalid(format!("there is already a parameter `{n}`")));
                }
            }
            None => {
                if let Some(old) = &current {
                    let users = self.param_users(old);
                    if !users.is_empty() {
                        let list: Vec<String> = users.iter().map(ParamUser::describe).collect();
                        return Err(DocError::Invalid(format!("`{old}` is used by {}", list.join(", "))));
                    }
                }
            }
        }
        let mut next = self.clone();
        let Some(slot_joint) = next.assembly.joints.iter_mut().find(|j| j.id == joint) else { return Ok(()) };
        if slot_joint.value_params.len() <= index {
            slot_joint.value_params.resize(index + 1, None);
        }
        if let Some(slot) = slot_joint.value_params.get_mut(index) {
            *slot = name.map(str::to_string);
        }
        while slot_joint.value_params.last().is_some_and(Option::is_none) {
            slot_joint.value_params.pop();
        }
        if let Some(why) = next.joint_value_problem() {
            return Err(DocError::Invalid(why));
        }
        *self = next;
        Ok(())
    }

    /// The named values of joint `joint` that a joint's change would remove or change the unit
    /// of (value `index` and after, or every value for `from` 0), each with what reads it.
    pub fn joint_value_users(&self, joint: u64, from: usize) -> Vec<(String, Vec<ParamUser>)> {
        let Some(j) = self.assembly.joints.iter().find(|j| j.id == joint) else { return Vec::new() };
        j.value_params
            .iter()
            .enumerate()
            .skip(from)
            .filter_map(|(_, n)| n.as_deref())
            .filter_map(|n| {
                let users = self.param_users(n);
                (!users.is_empty()).then(|| (n.to_string(), users))
            })
            .collect()
    }

    /// The first named value of `j` that something reads and that `j` as `kind` would not keep (it
    /// has no such value, or one in another unit), with what reads it: a change to that type is refused.
    pub fn joint_value_lost_as(&self, j: &Joint, kind: JointKind) -> Option<(String, Vec<ParamUser>)> {
        let lost = |i: usize| i >= kind.dofs().len() || j.kind.is_angle(i) != kind.is_angle(i);
        j.value_params.iter().enumerate().filter(|(i, _)| lost(*i)).filter_map(|(_, name)| name.as_deref()).find_map(|name| {
            let users = self.param_users(name);
            (!users.is_empty()).then(|| (name.to_string(), users))
        })
    }

    /// The names a named joint value depends on: what its joint's own expressions and the motion
    /// links that set it read, and the named values of the joints that drive it. A driver without
    /// a name is followed on to what sets it, so a chain through it is not lost.
    pub(crate) fn joint_value_reads(&self, j: &Joint, index: usize) -> Vec<String> {
        let x = &j.exprs;
        let mut out: Vec<String> = [&x.offset_x, &x.offset_y, &x.offset, &x.angle]
            .into_iter()
            .flatten()
            .map(String::as_str)
            .chain(x.values.iter().flatten().map(String::as_str))
            .chain(x.limits.iter().flatten().flatten().map(String::as_str))
            .flat_map(expr::references)
            .collect();
        let mut seen = std::collections::BTreeSet::from([(j.id, index)]);
        let mut pending = vec![(j.id, index)];
        while let Some((id, at)) = pending.pop() {
            for l in self.assembly.links.iter().filter(|l| l.b == id && l.ib == at) {
                out.extend(l.offset_expr.as_deref().into_iter().flat_map(expr::references));
                for size in l.coupling.as_ref().map(joints::Coupling::sizes).unwrap_or_default() {
                    if let joints::Size::Expr(e) = size {
                        out.extend(expr::references(e));
                    }
                }
                let Some(driver) = self.assembly.joints.iter().find(|d| d.id == l.a) else { continue };
                if let Some(name) = driver.value_param(l.ia) {
                    out.push(name.to_string());
                } else if seen.insert((l.a, l.ia)) {
                    let x = &driver.exprs;
                    out.extend(x.values.get(l.ia).into_iter().flatten().flat_map(|e| expr::references(e)));
                    out.extend(x.limits.get(l.ia).into_iter().flatten().flatten().flat_map(|e| expr::references(e)));
                    pending.push((l.a, l.ia));
                }
            }
        }
        out
    }

    /// The reason the named joint values and the design cannot go together, if any:
    /// 1. a joint's value, limit or offset expression that reads its own value, directly or
    ///    through other parameters and joint values;
    /// 2. a Component Pattern that reads a joint value (its copies are placed before the joints
    ///    are solved, so they would read the value from before the solve).
    pub fn joint_value_problem(&self) -> Option<String> {
        if !self.has_joint_value_params() {
            return None;
        }
        self.joint_value_cycle().or_else(|| self.joint_value_pattern_problem())
    }

    /// Whether a named joint value moved since `before` (a design the model was evaluated for)
    /// that some feature reads: only those make the model worth evaluating again.
    pub fn moved_joint_values_with_readers(&self, before: &Document) -> bool {
        self.joint_values_moved_since(before).iter().any(|p| !self.features_using_param(&p.name).is_empty())
    }

    /// A named joint value of `before` that is gone from this design while something still reads
    /// it: a command that removed its joint (a group delete, a component's removal) leaves its
    /// readers without the name. The message names the value, its joint and the readers.
    pub fn joint_value_vanished(&self, before: &Document) -> Option<String> {
        before.joint_value_params().into_iter().find_map(|p| {
            if self.has_parameter(&p.name) {
                return None;
            }
            let users = self.param_users(&p.name);
            if users.is_empty() {
                return None;
            }
            let list: Vec<String> = users.iter().map(ParamUser::describe).collect();
            Some(format!("`{}` is the value of joint `{}`, which would go while {} still read it", p.name, p.joint_name, list.join(", ")))
        })
    }

    /// Rule 1 of [`Document::joint_value_problem`]: a circular chain through a joint value.
    pub fn joint_value_cycle(&self) -> Option<String> {
        let all = self.all_param_exprs();
        let named = self.joint_value_params();
        let mut names: Vec<String> = all.iter().map(|(n, _, _)| n.clone()).collect();
        let mut reads: Vec<Vec<String>> = all.iter().map(|(_, e, _)| expr::references(e)).collect();
        for p in &named {
            names.push(p.name.clone());
            let owner = self.assembly.joints.iter().find(|j| j.id == p.joint);
            reads.push(owner.map(|j| self.joint_value_reads(j, p.index)).unwrap_or_default());
        }
        let ids: BTreeMap<&str, usize> = names.iter().enumerate().map(|(i, n)| (n.as_str(), i)).collect();
        let places: Vec<Vec<usize>> =
            reads
                .iter()
                .enumerate()
                .map(|(i, r)| {
                    if ids.get(names[i].as_str()) == Some(&i) { r.iter().filter_map(|n| ids.get(n.as_str()).copied()).collect() } else { Vec::new() }
                })
                .collect();
        let bad = crate::params::cycles_among(names.iter().map(String::as_str), &ids, places);
        let start = named.iter().find(|p| bad.contains(&p.name))?;
        // The shortest way back to the value, for the message.
        let mut adjacent: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for (n, r) in names.iter().zip(&reads) {
            adjacent.entry(n.as_str()).or_default().extend(r.iter().map(String::as_str).filter(|x| bad.contains(*x)));
        }
        let mut parent: BTreeMap<&str, &str> = BTreeMap::new();
        let mut queue: VecDeque<&str> = VecDeque::from([start.name.as_str()]);
        let mut path = None;
        'search: while let Some(at) = queue.pop_front() {
            for &to in adjacent.get(at).into_iter().flatten() {
                if to == start.name {
                    let mut back = vec![at];
                    let mut cur = at;
                    while cur != start.name {
                        let Some(&p) = parent.get(cur) else { break };
                        back.push(p);
                        cur = p;
                    }
                    back.reverse();
                    path = Some(back);
                    break 'search;
                }
                if to != at && !parent.contains_key(to) {
                    parent.insert(to, at);
                    queue.push_back(to);
                }
            }
        }
        let mut chain: Vec<&str> = path.unwrap_or_else(|| vec![start.name.as_str()]);
        if chain.first() != Some(&start.name.as_str()) {
            chain.insert(0, start.name.as_str());
        }
        let chain = chain.iter().copied().chain([start.name.as_str()]).collect::<Vec<_>>().join(" → ");
        Some(format!("circular reference: {chain} (`{}` is joint `{}`'s own {})", start.name, start.joint_name, start.dof))
    }

    /// Rule 2 for Component Patterns.
    fn joint_value_pattern_problem(&self) -> Option<String> {
        let patterns: Vec<(u64, &str)> = self
            .features
            .iter()
            .filter(|f| matches!(f.kind, crate::FeatureKind::Pattern { .. }) && self.is_component_pattern(f.id))
            .map(|f| (f.id, f.name.as_str()))
            .collect();
        if patterns.is_empty() {
            return None;
        }
        for p in self.joint_value_params() {
            let users: BTreeSet<u64> = self.features_using_param(&p.name).into_iter().collect();
            if let Some((_, name)) = patterns.iter().find(|(id, _)| users.contains(id)) {
                return Some(format!(
                    "`{}` is the value of joint `{}` and changes when the joint moves; the Component Pattern `{name}` places its copies \
                     before the joints are solved, so it cannot use it",
                    p.name, p.joint_name
                ));
            }
        }
        None
    }
}
