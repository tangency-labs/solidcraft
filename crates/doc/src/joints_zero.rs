//! Where a joint's value is zero (`joint.set_zero`, #44893). The value a joint stands at is given
//! another number and the joint's own offset, or its angle, takes up the difference: a distance
//! along the joint's axis goes to `offset`, a turn about it to `angle`, a slide across it to
//! `offset_xy`. Everything that saves the value shifts with it, so no part moves and the reach
//! stays where it was: the limits, the captured and base positions, typed expressions, motion
//! links, motion studies, traces, a simulator's drive target and the positions of drawing views.

use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::{PI, TAU};
use std::sync::Arc;

use super::{Joint, JointKind, MotionLink, coupling_values, joint_values};
use crate::config::{Column, ConfigRule, RuleEffect};
use crate::drawing::Drawing;
use crate::drawing_view::{JointPose, Pose};
use crate::motion::TraceMotion;
use crate::{DocError, Document, Feature, FeatureKind, ModelState, ParamUser, Result};

/// The number of a joint that takes up a shift of one of its values.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Holder {
    OffsetX,
    OffsetY,
    Offset,
    Angle,
}

/// What holds value `index` of a joint of `kind`: `None` for a value no number of the joint adds to.
fn holder(kind: JointKind, index: usize) -> Option<Holder> {
    match (kind, index) {
        (JointKind::Revolute | JointKind::Cylindrical | JointKind::PinSlot, 0) | (JointKind::Planar, 2) => Some(Holder::Angle),
        (JointKind::Slider, 0) | (JointKind::Cylindrical, 1) => Some(Holder::Offset),
        (JointKind::PinSlot, 1) | (JointKind::Planar, 0) => Some(Holder::OffsetX),
        (JointKind::Planar, 1) => Some(Holder::OffsetY),
        _ => None,
    }
}

/// A value of a joint and by how much its number goes down (radians, mm).
#[derive(Clone, Copy, Debug, PartialEq)]
struct Shift {
    joint: u64,
    index: usize,
    by: f64,
    angle: bool,
}

/// How far the number of each joint value went down since the design was opened, by joint and by the
/// number that took it up (radians, mm): a value has another index once the joint changes its type,
/// and the joint's offset and angle stay. It says how two states of one design number the same position, and is no part of
/// what the design holds: two designs that differ in it alone are equal.
#[derive(Clone, Debug, Default)]
pub struct ZeroShifts(BTreeMap<(u64, Holder), f64>);

impl PartialEq for ZeroShifts {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

/// `x` (radians or mm) as expressions and commands write it: degrees or mm.
fn shown(x: f64, angle: bool) -> f64 {
    written(if angle { x.to_degrees() } else { x })
}

/// `x` without the rounding that a turn into radians and back, or a sum, leaves on it: 15 is
/// written as 15, not as 14.999999999999998.
fn written(x: f64) -> f64 {
    let rounded = (x * 1e10).round() / 1e10;
    if rounded.is_finite() { rounded } else { x }
}

/// The expression and the shift in `(expression) + 5 mm` (or `- 5 mm`), the form
/// [`shifted_expression`] writes in `unit`: `None` for an expression written any other way, which
/// is never read as one.
fn split_shift<'a>(expr: &'a str, unit: &str) -> Option<(&'a str, f64)> {
    let rest = expr.strip_suffix(unit)?.strip_suffix(' ')?;
    let (head, number) = rest.rsplit_once(' ')?;
    let (inner, sign) = head.rsplit_once(' ')?;
    if number.is_empty() || !number.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
        return None;
    }
    let magnitude: f64 = number.parse().ok().filter(|m: &f64| m.is_finite())?;
    let inner = inner.strip_prefix('(')?.strip_suffix(')')?;
    // The first bracket closes at the last one: `(a) + (b)` is not `(…)` around one expression.
    let mut depth = 0_i64;
    for c in inner.chars() {
        depth += i64::from(c == '(') - i64::from(c == ')');
        if depth < 0 {
            return None;
        }
    }
    (depth == 0).then_some(())?;
    match sign {
        "+" => Some((inner, magnitude)),
        "-" => Some((inner, -magnitude)),
        _ => None,
    }
}

/// `expr` with `shift` (degrees for an angle, else mm) added: the expression a number follows
/// keeps its parameters and gains the shift, so it still follows them when they change. A shift
/// this function wrote before is added to, not wrapped again (the parser stops at 64 brackets
/// deep), and a total of nothing gives the expression back as it was.
pub fn shifted_expression(expr: &str, shift: f64, angle: bool) -> String {
    let unit = if angle { "deg" } else { "mm" };
    let expr = crate::expr::without_formula_marker(expr).trim();
    let (base, total) = match split_shift(expr, unit) {
        Some((base, before)) => (base.trim(), written(before + shift)),
        None => (expr, written(shift)),
    };
    if total.abs() < 1e-9 {
        return base.to_string();
    }
    let sign = if total < 0.0 { '-' } else { '+' };
    format!("({base}) {sign} {} {unit}", total.abs())
}

impl Shift {
    /// Whether `joint`'s value `index` is the one shifted.
    fn is(&self, joint: u64, index: usize) -> bool {
        joint == self.joint && index == self.index
    }

    /// The new number for `x`. One within rounding of zero is zero.
    fn number(&self, x: f64) -> f64 {
        let v = x - self.by;
        // The shift is rounded to 1e-10.
        if v.abs() < 1e-10 { 0.0 } else { v }
    }

    fn expr(&self, e: &mut Option<String>) -> bool {
        let Some(e) = e else { return false };
        *e = shifted_expression(e, -shown(self.by, self.angle), self.angle);
        true
    }

    /// The value in a list of a joint's values. A list too short to hold it had 0 there.
    fn values(&self, q: &mut Vec<f64>) {
        if q.len() <= self.index {
            q.resize(self.index + 1, 0.0);
        }
        if let Some(v) = q.get_mut(self.index) {
            *v = self.number(*v);
        }
    }

    fn exprs(&self, exprs: &mut [Option<String>]) -> bool {
        exprs.get_mut(self.index).is_some_and(|e| self.expr(e))
    }

    /// A trace's bound: a number or an expression, in degrees or mm.
    fn bound(&self, v: &mut serde_json::Value) {
        let by = shown(self.by, self.angle);
        if let Some(x) = v.as_f64() {
            *v = serde_json::json!(written(x - by));
        } else if let Some(e) = v.as_str() {
            *v = serde_json::Value::String(shifted_expression(e, -by, self.angle));
        }
    }

    /// The joint: its number that holds the value goes up as the value goes down. The angle of a
    /// joint that turns the other way goes down with it.
    fn joint(&self, j: &mut Joint, at: Holder) {
        let up = if at == Holder::Angle && j.turns_back() { -self.by } else { self.by };
        let (number, expr) = match at {
            Holder::OffsetX => (&mut j.offset_xy[0], &mut j.exprs.offset_x),
            Holder::OffsetY => (&mut j.offset_xy[1], &mut j.exprs.offset_y),
            Holder::Offset => (&mut j.offset, &mut j.exprs.offset),
            Holder::Angle => (&mut j.angle, &mut j.exprs.angle),
        };
        *number += up;
        if let Some(e) = expr {
            *e = shifted_expression(e, shown(up, self.angle), self.angle);
        } else if self.angle && number.abs() > PI {
            // The same place, as a number a person can read.
            *number = (*number + PI).rem_euclid(TAU) - PI;
        }
        if number.abs() < 1e-12 {
            *number = 0.0;
        }
        self.values(&mut j.values);
        self.exprs(&mut j.exprs.values);
        if let Some(Some((lo, hi))) = j.limits.get_mut(self.index) {
            (*lo, *hi) = (self.number(*lo), self.number(*hi));
        }
        for e in j.exprs.limits.get_mut(self.index).into_iter().flatten() {
            self.expr(e);
        }
        for q in [&mut j.captured, &mut j.base_values].into_iter().flatten() {
            self.values(q);
        }
        self.exprs(&mut j.base_exprs);
        // In radians or metres.
        let by = if self.angle { self.by } else { self.by / 1000.0 };
        if let Some(drive) = j.dynamics.get_mut(self.index).and_then(Option::as_mut).and_then(|d| d.drive.as_mut()) {
            drive.target -= by;
        }
    }

    /// `pose` with the value shifted, when it sets the joint.
    fn pose(&self, pose: &Pose) -> Option<Pose> {
        let Pose::Joints(joints) = pose else { return None };
        joints.iter().any(|j| j.joint == self.joint).then(|| {
            let shifted = |j: &JointPose| {
                let mut j = j.clone();
                if j.joint == self.joint {
                    self.values(&mut j.values);
                }
                j
            };
            Pose::Joints(joints.iter().map(shifted).collect())
        })
    }
}

/// The positions `drawing`'s views of its own design draw it in, with the value shifted: the views
/// that set it. A view of another design names that design's joints, which may have the same ids.
fn shift_views(drawing: &mut Arc<Drawing>, shift: &Shift) -> Vec<u64> {
    let d = &**drawing;
    let here = |id: u64| d.resolve_view(id).is_ok_and(|v| d.sources.iter().any(|s| s.id == v.source && s.path.is_none()));
    let mut changed = Vec::new();
    for (i, v) in d.views.iter().enumerate() {
        let pose = v.settings.pose.as_ref().and_then(|p| shift.pose(p));
        let overlays = v.settings.overlays.as_deref().filter(|all| all.iter().any(|p| shift.pose(p).is_some()));
        let overlays: Option<Arc<[Pose]>> = overlays.map(|all| all.iter().map(|p| shift.pose(p).unwrap_or_else(|| p.clone())).collect());
        if (pose.is_some() || overlays.is_some()) && here(v.id) {
            changed.push((i, pose, overlays));
        }
    }
    let mut views = Vec::new();
    if changed.is_empty() {
        return views;
    }
    let d = Arc::make_mut(drawing);
    for (i, pose, overlays) in changed {
        let Some(v) = d.views.get_mut(i).map(Arc::make_mut) else { continue };
        if pose.is_some() {
            v.settings.pose = pose;
        }
        if overlays.is_some() {
            v.settings.overlays = overlays;
        }
        views.push(v.id);
    }
    views
}

/// Whether two positions are one but for the rounding of a shift there and back.
pub(crate) fn same_pose(a: &Pose, b: &Pose) -> bool {
    let (Pose::Joints(a), Pose::Joints(b)) = (a, b) else { return a == b };
    let same = |a: &JointPose, b: &JointPose| {
        a.joint == b.joint && a.values.len() == b.values.len() && a.values.iter().zip(&b.values).all(|(x, y)| (x - y).abs() < 1e-9)
    };
    a.len() == b.len() && a.iter().zip(b.iter()).all(|(a, b)| same(a, b))
}

/// [`same_pose`] for each of two lists of overlays.
pub(crate) fn same_poses(a: &[Pose], b: &[Pose]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same_pose(a, b))
}

/// `drawing` with the numbers of its views' positions shifted; `None` when none changes. `theirs`
/// is the drawing as the design with the new zeros has it: a number that comes back to the one
/// there is that one, without rounding, so an undo leaves the drawing as it was. With `carried` the
/// positions equal to the ones there have been taken from it already, and stay.
fn shifted_drawing(drawing: &Drawing, shifts: &[Shift], theirs: Option<&Drawing>, carried: bool) -> Option<Drawing> {
    let mut out = Arc::new(drawing.clone());
    let mut changed = false;
    for shift in shifts {
        changed |= !shift_views(&mut out, shift).is_empty();
    }
    if !changed {
        return None;
    }
    let mut out = Arc::unwrap_or_clone(out);
    for v in &mut out.views {
        let Some(was) = theirs.and_then(|d| d.view(v.id)) else { continue };
        let before = drawing.view(v.id).filter(|_| carried);
        let v = Arc::make_mut(v);
        if let (Some(a), Some(b)) = (&v.settings.pose, &was.settings.pose)
            && (same_pose(a, b) || before.is_some_and(|d| d.settings.pose == was.settings.pose))
        {
            v.settings.pose.clone_from(&was.settings.pose);
        }
        if let (Some(a), Some(b)) = (&v.settings.overlays, &was.settings.overlays)
            && (same_poses(a, b) || before.is_some_and(|d| d.settings.overlays == was.settings.overlays))
        {
            v.settings.overlays.clone_from(&was.settings.overlays);
        }
    }
    Some(out)
}

/// [`Document::shift_joint_zero`] for values (and the expressions they follow) kept outside the
/// design: the ones a joint had before the drive that is not captured yet.
pub fn shift_saved_values(values: &mut Vec<f64>, exprs: &mut [Option<String>], index: usize, by: f64, angle: bool) {
    let shift = Shift { joint: 0, index, by, angle };
    shift.values(values);
    shift.exprs(exprs);
}

/// What [`Document::shift_joint_zero`] shifted beside the joint, by name, for the reply.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ZeroShifted {
    /// The motion links the value drives or is set by, by index.
    pub links: Vec<usize>,
    /// The Capture Position features that saved the value.
    pub captures: Vec<u64>,
    /// The motion studies that key it.
    pub studies: Vec<u64>,
    /// The traces along it, by their sketch.
    pub traces: Vec<u64>,
    /// The drawing views whose position or overlays set it, by drawing and view.
    pub views: Vec<(u64, u64)>,
}

/// Why value `index` of `j` can't be given another zero, with what to do instead; `None` when it can.
pub fn zero_refusal(j: &Joint, index: usize) -> Option<String> {
    let name = &j.name;
    let Some(value) = j.kind.dofs().get(index) else {
        return Some(match j.kind {
            JointKind::Rigid => {
                format!("rigid joint `{name}` has no value to set a zero for: its offset and angle say where the part is (joint.edit)")
            }
            _ => format!("joint `{name}` has no value {index}; its values are {}", j.kind.dofs().join(", ")),
        });
    };
    if j.suppressed {
        return Some(format!("joint `{name}` is suppressed, so it places nothing now: unsuppress it first (joint.edit suppressed: false)"));
    }
    if j.constraint.is_some() {
        return Some(format!(
            "`{name}` is an assembly constraint, and its {value} is where the part happens to be, not a set position: use a joint between the two parts to have a zero to set"
        ));
    }
    if j.kind.is_relation() {
        return Some(format!(
            "`{name}` is a relation, and its {value} starts again where the part is each time it is edited: use a revolute, slider, cylindrical, pin-slot or planar joint to have a zero to set"
        ));
    }
    match holder(j.kind, index) {
        None => Some(format!(
            "ball joint `{name}` has no offset that could take up a turn of its {value}: pick origins whose axes line up in this position instead (joint.edit a, b), and its angles start from there"
        )),
        Some(Holder::OffsetX | Holder::OffsetY) if j.a.alignment().is_some() || j.b.alignment().is_some() => Some(format!(
            "joint `{name}` is aligned to a second reference, which allows no sideways offset to take up a shift of its {value}: move its origin to where zero should be instead (joint.edit a or b)"
        )),
        Some(_) => None,
    }
}

/// Whether `rule` reads parameter `name`: in its condition or in an expression. The parameter that
/// a range or a list of allowed values is for is only held by the rule, not read.
fn rule_reads(rule: &ConfigRule, name: &str) -> bool {
    let target = match &rule.effect {
        RuleEffect::DriveParameter { parameter, .. }
        | RuleEffect::ParameterRange { parameter, .. }
        | RuleEffect::AllowParameterValues { parameter, .. } => parameter == name,
        RuleEffect::DriveSuppression { .. } => false,
    };
    rule.parameter_references().iter().filter(|r| *r == name).count() > usize::from(target)
}

impl Document {
    /// What reads the parameter `name` and places a part by it, or may, now or later: another joint, a motion link, a motion study, a moved, mirrored or patterned
    /// occurrence, a Capture Position. One walk follows the value through all that passes it on:
    /// other parameters, what any configuration row or rule or motion study gives a parameter, and
    /// the driven dimensions of the sketches it sizes; what it went through is listed before the
    /// reader it reached. It finds what the evaluated design can't show: a row that is not active,
    /// a study, a position to go back to. A part that the design now moves by a feature's shape is
    /// for the caller to find in the evaluated result. `unsaved` gives the readers of a parameter
    /// that the design does not hold.
    pub fn param_places_parts(&self, name: &str, unsaved: &dyn Fn(&str) -> Vec<ParamUser>) -> Vec<ParamUser> {
        let mut seen = BTreeSet::from([name.to_string()]);
        let mut pending = vec![(name.to_string(), Vec::<ParamUser>::new())];
        let mut out: Vec<ParamUser> = Vec::new();
        while let Some((at, through)) = pending.pop() {
            let mut places = Vec::new();
            let mut follow = |next: &str, by: Option<ParamUser>| {
                if seen.insert(next.to_string()) {
                    pending.push((next.to_string(), through.iter().cloned().chain(by).collect::<Vec<_>>()));
                }
            };
            for user in self.param_readers(&at).into_iter().chain(unsaved(&at)) {
                match &user {
                    ParamUser::Parameter { name } => follow(name, None),
                    ParamUser::Joint { .. } | ParamUser::Occurrence { .. } | ParamUser::Mirror { .. } => places.push(user),
                    ParamUser::Feature { feature, .. } if self.feature(*feature).is_some_and(|f| self.places_parts(f)) => places.push(user),
                    _ => {}
                }
            }
            // An input with a name of its own is listed above as that parameter, not as its feature.
            for f in self.features.iter().filter(|f| self.places_parts(f)) {
                let listed = places.iter().any(|u| matches!(u, ParamUser::Feature { feature, .. } if *feature == f.id));
                let named = f.param_names.contains(&at);
                if !listed && (named || f.kind.expressions().into_iter().any(|e| crate::expr::references(e).contains(&at))) {
                    places.push(ParamUser::Feature { feature: f.id, name: f.name.clone(), input: "a part's place".into() });
                }
            }
            for rule in self.configs.rules.iter().filter(|r| rule_reads(r, &at)) {
                let by = ParamUser::Configuration { row: None, column: format!("rule `{}`", rule.name) };
                match &rule.effect {
                    RuleEffect::DriveParameter { parameter, .. } => follow(parameter, Some(by)),
                    // It switches a feature, or holds another number, by this one.
                    _ => places.push(by),
                }
            }
            for (i, column) in self.configs.columns.iter().enumerate() {
                let Column::Param(target) = column else { continue };
                let reads = |cell: &String| self.given_value_references(target, cell).contains(&at);
                if let Some(row) = self.configs.rows.iter().find(|row| row.cells.get(i).is_some_and(reads)) {
                    follow(target, Some(ParamUser::Configuration { row: Some(row.name.clone()), column: self.config_key(column) }));
                }
            }
            for study in &self.assembly.studies {
                for p in study.params.iter().filter(|p| self.given_value_references(&p.name, &p.value).contains(&at)) {
                    let column = format!("motion study `{}` param `{}`", study.name, p.name);
                    follow(&p.name, Some(ParamUser::Configuration { row: None, column }));
                }
            }
            if self.has_driven_params() {
                let rebuilt = self.features_using_param(&at);
                for f in self.features.iter().filter(|f| rebuilt.contains(&f.id)) {
                    let FeatureKind::Sketch { sketch, .. } = &f.kind else { continue };
                    for d in sketch.driven_dimension_params() {
                        let input = format!("driven dimension {d}");
                        follow(d, Some(ParamUser::Feature { feature: f.id, name: f.name.clone(), input }));
                    }
                }
            }
            if !places.is_empty() {
                for user in through.into_iter().chain(places) {
                    if !out.contains(&user) {
                        out.push(user);
                    }
                }
            }
        }
        out
    }

    /// Whether feature `f` places parts itself: a Capture Position or a pattern of components. One
    /// that is suppressed or rolled back counts, as it can come back.
    fn places_parts(&self, f: &Feature) -> bool {
        matches!(f.kind, FeatureKind::CapturePosition { .. }) || (matches!(f.kind, FeatureKind::Pattern { .. }) && self.is_component_pattern(f.id))
    }

    /// Lower the number of value `index` of joint `joint` by `by` (radians, mm) with no part
    /// moved: the joint's offset or angle takes it up, and all that saves the value follows. `st`
    /// is what a cam's table is worked out from. Nothing is changed when it is refused.
    pub fn shift_joint_zero(&mut self, st: &ModelState, joint: u64, index: usize, by: f64) -> Result<ZeroShifted> {
        let j = self.assembly.joints.iter().find(|j| j.id == joint).ok_or_else(|| DocError::Unknown(format!("joint {joint}")))?;
        if let Some(why) = zero_refusal(j, index) {
            return Err(DocError::Invalid(why));
        }
        let Some(at) = holder(j.kind, index) else { return Ok(ZeroShifted::default()) };
        let shift = Shift { joint, index, by, angle: j.kind.is_angle(index) };
        let mut done = ZeroShifted::default();
        let was = joint_values(&self.assembly);
        let mut next = self.clone();
        for j in next.assembly.joints.iter_mut().filter(|j| j.id == joint) {
            shift.joint(j, at);
        }
        next.shift_links(st, &shift, &was, &mut done)?;
        next.shift_saved_positions(&shift, &mut done);
        for d in &mut next.drawings {
            let views = shift_views(d, &shift);
            done.views.extend(views.into_iter().map(|v| (d.id, v)));
        }
        *next.assembly.zeros.0.entry((joint, at)).or_default() += by;
        *self = next;
        Ok(done)
    }

    /// The motion links the value drives or is set by. A link gives b `ratio · a + offset`, so its
    /// offset takes the shift. A cam's table is measured from where its joints have their zeros:
    /// it is worked out again, and the offset holds the follower where the cam had it.
    fn shift_links(&mut self, st: &ModelState, shift: &Shift, was: &BTreeMap<u64, Vec<f64>>, done: &mut ZeroShifted) -> Result<()> {
        let mut changed: Vec<(usize, MotionLink)> = Vec::new();
        for (i, l) in self.assembly.links.iter().enumerate() {
            let (drives, driven) = (shift.is(l.a, l.ia), shift.is(l.b, l.ib));
            if !drives && !driven {
                continue;
            }
            let mut l = l.clone();
            if l.is_cam() {
                let x = was.get(&l.a).and_then(|q| q.get(l.ia)).copied().unwrap_or(0.0);
                let follower = l.follow(x) - if driven { shift.by } else { 0.0 };
                let unusable = |why: String| {
                    DocError::Invalid(format!(
                        "the cam between these joints can't be measured from another zero: {why}. Set the cam up again first (joint.cam)"
                    ))
                };
                match coupling_values(self, st, &l) {
                    Some(Ok((ratio, lift))) => (l.ratio, l.lift) = (ratio, lift),
                    Some(Err(why)) => return Err(unusable(why.to_string())),
                    None => return Err(unusable("it is a linked design's".into())),
                }
                l.offset = 0.0;
                l.offset = follower - l.follow(if drives { x - shift.by } else { x });
                if !l.offset.is_finite() {
                    return Err(unusable("it gives its follower no value".into()));
                }
            } else {
                let by = if drives { l.ratio * shift.by } else { -shift.by };
                l.offset += by;
                let angle = self.assembly.joints.iter().find(|j| j.id == l.b).is_some_and(|j| j.kind.is_angle(l.ib));
                if let Some(e) = &mut l.offset_expr {
                    *e = shifted_expression(e, shown(by, angle), angle);
                }
            }
            changed.push((i, l));
        }
        for (i, l) in changed {
            if let Some(slot) = self.assembly.links.get_mut(i) {
                *slot = l;
                done.links.push(i);
            }
        }
        Ok(())
    }

    /// The value in Capture Position features, motion studies and traces.
    fn shift_saved_positions(&mut self, shift: &Shift, done: &mut ZeroShifted) {
        for f in &mut self.features {
            let FeatureKind::CapturePosition { joints, .. } = &mut f.kind else { continue };
            for cj in joints.iter_mut().filter(|cj| cj.joint == shift.joint) {
                shift.values(&mut cj.values);
                shift.exprs(&mut cj.exprs);
                done.captures.push(f.id);
            }
        }
        for study in &mut self.assembly.studies {
            let mut keyed = false;
            for key in study.keys.iter_mut().filter(|k| shift.is(k.joint, k.index)) {
                for (_, v) in &mut key.points {
                    *v = shift.number(*v);
                }
                for e in key.exprs.iter_mut().chain(&mut key.curves) {
                    shift.expr(e);
                }
                keyed = true;
            }
            if keyed {
                done.studies.push(study.id);
            }
        }
        for trace in &mut self.assembly.traces {
            for (_, q) in trace.seeds.iter_mut().filter(|(id, _)| *id == shift.joint) {
                shift.values(q);
            }
            if let TraceMotion::Joint { joint, index, from, to } = &mut trace.motion
                && shift.is(*joint, *index)
            {
                shift.bound(from);
                shift.bound(to);
                done.traces.push(trace.sketch);
            }
        }
    }

    /// The joint values that `other`, another state of this design, numbers from another zero:
    /// the ones a view's position holds already here, by their index here, and the ones it gets
    /// with the type the joint has there, by their index there.
    fn zero_changes(&self, other: &Document) -> (Vec<Shift>, Vec<Shift>) {
        let (from, to) = (&self.assembly.zeros.0, &other.assembly.zeros.0);
        let (mut held, mut new) = (Vec::new(), Vec::new());
        let values: BTreeSet<(u64, Holder)> = from.keys().chain(to.keys()).copied().collect();
        for (joint, at) in values {
            let number = |zeros: &BTreeMap<(u64, Holder), f64>| zeros.get(&(joint, at)).copied().unwrap_or(0.0);
            let by = number(to) - number(from);
            if by.abs() <= 1e-12 {
                continue;
            }
            let kind = |d: &Document| d.assembly.joints.iter().find(|j| j.id == joint).map(|j| j.kind);
            let (Some(was), Some(now)) = (kind(self).or_else(|| kind(other)), kind(other).or_else(|| kind(self))) else { continue };
            let index = |kind: JointKind| (0..kind.dofs().len()).find(|i| holder(kind, *i) == Some(at));
            // Views save plain numbers, which shift alike for an angle and a distance.
            let shift = |index| Shift { joint, index, by, angle: false };
            match index(was).filter(|i| was.value_in(now, *i).is_some()) {
                Some(i) => held.push(shift(i)),
                None => new.extend(index(now).map(shift)),
            }
        }
        (held, new)
    }

    /// `drawing`, taken from this state of the design, with its views' positions as the joints of
    /// `other`, another state of it, read them: in the types they have there
    /// ([`Document::drawing_as_jointed_in`]) and numbered from the zeros they have there, so they
    /// stay the same positions. For undo and redo, which keep one part's history apart from the
    /// other's. `None` when none changes.
    pub fn drawing_as_posed_in(&self, drawing: &Drawing, other: &Document) -> Option<Drawing> {
        let (held, new) = self.zero_changes(other);
        let theirs = other.drawing(drawing.id).map(|d| &**d);
        let out = shifted_drawing(drawing, &held, theirs, false);
        let out = self.drawing_as_jointed_in(out.as_ref().unwrap_or(drawing), other, theirs).or(out);
        shifted_drawing(out.as_ref().unwrap_or(drawing), &new, theirs, true).or(out)
    }
}
