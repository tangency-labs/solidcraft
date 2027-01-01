//! What `motion.simulate` adds to a plain run: drives, force elements and joint dynamics mapped
//! onto the solver's model, and what the run reports about them (reactions, what the drives take,
//! work put in, peaks and RMS values, effort and speed limit warnings).
//!
//! Units. The solver works in mm, kg, s and radians (forces in mN, torques in mN·mm). The
//! command takes and reports the design's: degrees for angular joint values and mm for linear
//! ones, N, N·m, N/mm, N·m/rad, W and J; this file converts, exactly, and does nothing else with
//! the numbers beyond sums, peaks and root mean squares of scalars.

use std::f64::consts::{PI, TAU};

use serde_json::{Value, json};
use solidcraft_doc::joints::JointKind;
use solidcraft_doc::motion::StudyEasing;
use solidcraft_dynamics as dyn_;
use solidcraft_dynamics::{Anchor, Coord, Drive, Force, Model, Profile};
use solidcraft_kernel::api::record::Vec3;

use super::{CMD, Mapping, Placed, arr};
use crate::cmd::joints::{joint_id, occurrence_id};
use crate::cmd::motion::{resolve_study, study_index};
use crate::params::bad;
use crate::schema::IdOrName;
use crate::schema::motion_simulate::{
    AnchorParam, DriveParam, DriveSample, DriveSummary, ForceParam, JointReaction, JointSummary, ProfileParam, SimulateParams, SimulationSample,
    SimulationSummary,
};
use crate::{Result, Session};

/// mN·mm in an N·m, and mN in an N.
const TORQUE_TO_SOLVER: f64 = 1e6;
const FORCE_TO_SOLVER: f64 = 1e3;
/// A drive starting this far (rad or mm) from its joint's value is reported.
const START_TOLERANCE: f64 = 1e-6;

/// A joint value the run acts on.
#[derive(Clone, Copy)]
pub(super) struct Target {
    /// The joint's place among the solver's joints.
    slot: usize,
    /// Its id.
    id: u64,
    /// Which of its values.
    index: usize,
    /// Whether the value is an angle.
    angle: bool,
}

/// What the drives and forces asked for became.
pub(super) struct Inputs {
    /// The drives, in the solver's order.
    pub(super) drives: Vec<Target>,
    /// A replay starting away from the assembly can project onto a different branch.
    pub(super) repositioned: bool,
    pub(super) warnings: Vec<String>,
    /// Whether drives, motors or loads put work into the run (springs do not: they store it).
    pub(super) has_input: bool,
    /// Whether the run has force elements asked for.
    pub(super) has_forces: bool,
    /// Whether spring and damper energies are worth reporting (force elements or joint dynamics).
    pub(super) has_energy: bool,
    /// The joint values (joint id, index) the damping of `joint.dynamics` acts on.
    pub(super) damped: Vec<(u64, usize)>,
    /// Those whose damping, or friction, is left out with a warning.
    pub(super) not_damped: Vec<(u64, usize)>,
    pub(super) friction_left_out: Vec<(u64, usize)>,
}

fn name_of(map: &Mapping, id: u64) -> String {
    map.names.get(&id).cloned().unwrap_or_else(|| id.to_string())
}

fn scaled(v: [f64; 3], k: f64) -> Vec3 {
    Vec3::new(v[0] * k, v[1] * k, v[2] * k)
}

/// Degrees to radians for an angle, none for a length.
fn value_factor(angle: bool) -> f64 {
    if angle { PI / 180.0 } else { 1.0 }
}

/// N·m to mN·mm for a torque along an angle, N to mN for a force along a length.
fn effort_factor(angle: bool) -> f64 {
    if angle { TORQUE_TO_SOLVER } else { FORCE_TO_SOLVER }
}

/// The joint value `index` of simulated joint `id` (slot `slot`, kind `kind`), if forces and
/// drives can act on it.
fn value_target(slot: usize, id: u64, kind: JointKind, index: usize) -> std::result::Result<Target, String> {
    if !matches!(kind, JointKind::Revolute | JointKind::Slider | JointKind::Cylindrical | JointKind::Planar) {
        return Err(format!("a {kind:?} joint has no value a drive or force can act on"));
    }
    if index >= kind.dofs().len() {
        return Err(format!("has no value {index}"));
    }
    Ok(Target { slot, id, index, angle: kind.is_angle(index) })
}

fn target(s: &Session, map: &Mapping, joint: &IdOrName, index: Option<usize>) -> Result<Target> {
    let id = joint_id(s, Some(&Value::String(joint.0.clone())), CMD)?;
    let slot = map
        .joints
        .iter()
        .position(|(j, _)| *j == id)
        .ok_or_else(|| bad(CMD, format!("joint `{}` is not simulated (it must join two rigid groups, one of them moving)", joint.0)))?;
    let kind = map.joints.get(slot).map(|(_, kind)| *kind).ok_or_else(|| bad(CMD, format!("joint `{}` is not simulated", joint.0)))?;
    value_target(slot, id, kind, index.unwrap_or(0)).map_err(|why| bad(CMD, format!("joint `{}`: {why}", joint.0)))
}

/// A profile with its values (not its times) multiplied by `k`; a harmonic's phase is in degrees.
/// A linear profile with no `value` starts at `current` (solver units).
fn profile(p: &ProfileParam, k: f64, current: f64) -> Profile {
    match p {
        ProfileParam::Constant { value } => Profile::Constant { value: value * k },
        ProfileParam::Linear { value, rate } => Profile::Linear { value: value.map_or(current, |v| v * k), rate: rate * k },
        ProfileParam::Ramp { from, to, start, duration } => Profile::Ramp { from: from * k, to: to * k, start: *start, duration: *duration },
        ProfileParam::Harmonic { offset, amplitude, frequency, phase } => {
            Profile::Harmonic { offset: offset * k, amplitude: amplitude * k, frequency: *frequency, phase: phase.to_radians() }
        }
        ProfileParam::Table { points } => Profile::Table { points: points.iter().map(|p| (p[0], p[1] * k)).collect() },
    }
}

/// An easing as the cubic `[a, b, c]` of [`Profile::Eased`] ([`StudyEasing::apply`]). A step is
/// only left here where it holds its value, so any blend does.
fn blend(easing: StudyEasing) -> [f64; 3] {
    match easing {
        StudyEasing::Linear | StudyEasing::Step => [1.0, 0.0, 0.0],
        StudyEasing::EaseIn => [0.0, 1.0, 0.0],
        StudyEasing::EaseOut => [2.0, -1.0, 0.0],
        StudyEasing::EaseInOut => [0.0, 3.0, -2.0],
    }
}

/// The keys of a motion study as drives: its timeline of steps takes `seconds`.
fn study_drives(
    s: &Session,
    map: &Mapping,
    study: &IdOrName,
    seconds: f64,
    out: &mut Vec<(Target, Profile)>,
    warnings: &mut Vec<String>,
) -> Result<()> {
    if !(seconds.is_finite() && seconds > 0.0) {
        return Err(bad(CMD, "a study's `duration` must be a positive number of seconds"));
    }
    let i = study_index(s, &json!({"study": study.0.clone()}), CMD)?;
    let m = s.doc.assembly.studies.get(i).cloned().ok_or_else(|| bad(CMD, "study"))?;
    let m = resolve_study(s, &m, CMD)?;
    let steps = f64::from(m.steps.max(1));
    if m.has_model_keys() {
        warnings.push(format!("motion study `{}`: its configuration and parameter keys are not applied: the run uses the design as it is", m.name));
    }
    for key in &m.keys {
        let skipped = |why: &str| format!("motion study `{}`: its key on joint {} (value {}) is skipped: {why}", m.name, key.joint, key.index);
        let Some(slot) = map.joints.iter().position(|(id, _)| *id == key.joint) else {
            warnings.push(skipped("that joint is not simulated"));
            continue;
        };
        let Some(kind) = map.joints.get(slot).map(|(_, kind)| *kind) else { continue };
        let target = match value_target(slot, key.joint, kind, key.index) {
            Ok(target) => target,
            Err(why) => {
                warnings.push(skipped(&why));
                continue;
            }
        };
        if key.points.is_empty() {
            continue;
        }
        // A drive needs the speed and acceleration of each segment: an easing has them exactly, a
        // formula does not, and a step that changes the value is a jump.
        for (i, w) in key.points.windows(2).enumerate() {
            let (Some(a), Some(b)) = (w.first(), w.get(1)) else { continue };
            let why = if key.curve(i).is_some() {
                "follows a formula, which a drive cannot follow"
            } else if key.easing(i) == StudyEasing::Step && a.1 != b.1 {
                "is a step, and an instant jump cannot be driven"
            } else {
                continue;
            };
            return Err(bad(
                CMD,
                format!("study `{}`: the segment of joint `{}` from step {} to {} {why}", m.name, name_of(map, key.joint), a.0, b.0),
            ));
        }
        // A study keeps its values in radians and mm already; only its steps become seconds.
        let mut points: Vec<(f64, f64)> = Vec::with_capacity(key.points.len());
        for (step, value) in &key.points {
            if points.last().is_some_and(|(last, _)| step / steps * seconds <= *last) {
                return Err(bad(
                    CMD,
                    format!(
                        "study `{}`: joint `{}` has two keys at step {step}; a drive needs strictly increasing times (an instant jump cannot be driven)",
                        m.name,
                        name_of(map, key.joint)
                    ),
                ));
            }
            points.push((step / steps * seconds, *value));
        }
        let motion = if key.has_non_linear_easings() {
            let blends = (1..points.len()).map(|i| blend(key.easing(i - 1))).collect();
            Profile::Eased { points, blends }
        } else {
            Profile::Table { points }
        };
        out.push((target, motion));
    }
    Ok(())
}

/// The anchor a point of an occurrence is: on its body (the point in the body's coordinates), or
/// on the ground (the point in the world). A point left out is the body's centre of mass, or the
/// world origin on the ground.
fn anchor(s: &Session, map: &Mapping, model: &Model, a: &AnchorParam) -> Result<Anchor> {
    let occurrence = occurrence_id(s, Some(&Value::String(a.occurrence.0.clone())), CMD)?;
    let world = a.point.map(arr);
    match body_of(map, occurrence) {
        Some(body) => Ok(Anchor { body: Some(body.index), point: local_point(model, body, world) }),
        None if occurrence == 0 || map.group_of.contains_key(&occurrence) => Ok(Anchor { body: None, point: world.unwrap_or(Vec3::ZERO) }),
        None => Err(bad(CMD, format!("occurrence `{}` is not part of the simulation", a.occurrence.0))),
    }
}

/// The moving body an occurrence belongs to.
fn body_of(map: &Mapping, occurrence: u64) -> Option<&Placed> {
    map.group_of.get(&occurrence).and_then(|group| map.bodies.get(group))
}

/// A world point in a body's coordinates (its centre of mass is the origin), which the solver's
/// body works out; the centre of mass when no point is given.
fn local_point(model: &Model, body: &Placed, world: Option<Vec3>) -> Vec3 {
    match (world, model.bodies.get(body.index)) {
        (Some(w), Some(b)) => b.local_point(w),
        _ => Vec3::ZERO,
    }
}

fn force(s: &Session, map: &Mapping, model: &Model, f: &ForceParam) -> Result<Force> {
    Ok(match f {
        ForceParam::Motor { joint, index, effort } => {
            let t = target(s, map, joint, *index)?;
            Force::Motor { at: Coord::new(t.slot, t.index), effort: profile(effort, effort_factor(t.angle), 0.0) }
        }
        ForceParam::JointSpring { joint, index, stiffness, damping, rest } => {
            let t = target(s, map, joint, *index)?;
            // N·m/rad and N·m·s/rad to mN·mm, or N/mm and N·s/mm to kg/s² and kg/s.
            let k = effort_factor(t.angle);
            Force::JointSpring {
                at: Coord::new(t.slot, t.index),
                stiffness: stiffness * k,
                damping: damping.unwrap_or(0.0) * k,
                rest: rest.unwrap_or(0.0) * value_factor(t.angle),
            }
        }
        ForceParam::Spring { a, b, stiffness, damping, free_length, preload } => Force::Spring {
            a: anchor(s, map, model, a)?,
            b: anchor(s, map, model, b)?,
            stiffness: stiffness * FORCE_TO_SOLVER,
            damping: damping.unwrap_or(0.0) * FORCE_TO_SOLVER,
            free_length: *free_length,
            preload: preload.unwrap_or(0.0) * FORCE_TO_SOLVER,
        },
        ForceParam::Load { occurrence, point, force, torque } => {
            let id = occurrence_id(s, Some(&Value::String(occurrence.0.clone())), CMD)?;
            let body = body_of(map, id).ok_or_else(|| bad(CMD, format!("a load needs a moving occurrence, and `{}` is not one", occurrence.0)))?;
            Force::Load {
                body: body.index,
                point: local_point(model, body, point.map(arr)),
                force: scaled(force.unwrap_or([0.0; 3]), FORCE_TO_SOLVER),
                torque: scaled(torque.unwrap_or([0.0; 3]), TORQUE_TO_SOLVER),
            }
        }
    })
}

/// The damping of `joint.dynamics` as dampers on the joint values.
fn joint_damping(map: &Mapping, model: &mut Model, out: &mut Inputs) {
    let warnings = &mut out.warnings;
    for (slot, (id, kind)) in map.joints.iter().enumerate() {
        let Some(list) = map.dynamics.get(id) else { continue };
        for (index, d) in list.iter().enumerate() {
            let Some(d) = (*d).map(|d| d.sane()) else { continue };
            if d.friction.is_some_and(|f| f > 0.0) {
                warnings.push(format!("joint `{}` value {index}: its friction is not simulated", name_of(map, *id)));
                out.friction_left_out.push((*id, index));
            }
            let Some(damping) = d.damping.filter(|c| *c > 0.0) else { continue };
            match value_target(slot, *id, *kind, index) {
                // N·m·s/rad to mN·mm·s/rad; N·s/m is kg/s already.
                Ok(t) => {
                    model.forces.push(Force::JointSpring {
                        at: Coord::new(t.slot, t.index),
                        stiffness: 0.0,
                        damping: if t.angle { damping * TORQUE_TO_SOLVER } else { damping },
                        rest: 0.0,
                    });
                    out.damped.push((*id, index));
                }
                Err(why) => {
                    warnings.push(format!("joint `{}` value {index}: its damping is ignored ({why})", name_of(map, *id)));
                    out.not_damped.push((*id, index));
                }
            }
        }
    }
}

/// Puts the drives, forces and joint dynamics `params` asks for in `model`.
pub(super) fn apply(s: &Session, params: &SimulateParams, map: &Mapping, duration: f64, model: &mut Model) -> Result<Inputs> {
    let mut warnings = Vec::new();
    let mut wanted: Vec<(Target, Profile)> = Vec::new();
    for d in params.drives.iter().flatten() {
        match d {
            DriveParam::Joint(d) => {
                let t = target(s, map, &d.joint, d.index)?;
                let current = map.initial_values.get(&t.id).and_then(|v| v.get(t.index)).copied().unwrap_or(0.0);
                wanted.push((t, profile(&d.profile, value_factor(t.angle), current)));
            }
            DriveParam::Study(d) => study_drives(s, map, &d.study, d.duration.unwrap_or(duration), &mut wanted, &mut warnings)?,
        }
    }
    if let Some(study) = &params.study {
        study_drives(s, map, study, duration, &mut wanted, &mut warnings)?;
    }
    let mut repositioned = false;
    let mut seen: Vec<(usize, usize)> = Vec::new();
    for (t, motion) in &wanted {
        if seen.contains(&(t.slot, t.index)) {
            return Err(bad(CMD, format!("two drives act on value {} of joint `{}`", t.index, name_of(map, t.id))));
        }
        seen.push((t.slot, t.index));
        // The run starts from the drive's value: say so when the joint is somewhere else.
        let start = map.initial_values.get(&t.id).and_then(|v| v.get(t.index)).copied();
        if let Some(start) = start {
            let from = motion.eval(0.0).0;
            let gap = from - start;
            let gap = if t.angle { gap - TAU * (gap / TAU).round() } else { gap };
            if gap.abs() > START_TOLERANCE {
                repositioned = true;
                let (shown, unit, now) = if t.angle { (from.to_degrees(), "deg", start.to_degrees()) } else { (from, "mm", start) };
                warnings.push(format!(
                    "the drive on value {} of joint `{}` starts at {shown:.6} {unit} but the joint is at {now:.6} {unit}: the run starts from the drive's value",
                    t.index,
                    name_of(map, t.id)
                ));
            }
        }
        // A motion link already fixes its follower's value: the drive and the link fight over it.
        if map.links.iter().filter_map(|i| s.doc.assembly.links.get(*i)).any(|l| l.b == t.id && l.ib == t.index) {
            warnings.push(format!(
                "value {} of joint `{}` is the follower of a motion link: driving it as well over-constrains the run",
                t.index,
                name_of(map, t.id)
            ));
        }
        model.drives.push(Drive { at: Coord::new(t.slot, t.index), motion: motion.clone() });
    }
    for f in params.forces.iter().flatten() {
        let element = force(s, map, model, f)?;
        model.forces.push(element);
    }
    let use_dynamics = params.use_joint_dynamics == Some(true);
    let has_forces = params.forces.as_ref().is_some_and(|f| !f.is_empty());
    let pushes = params.forces.iter().flatten().any(|f| matches!(f, ForceParam::Motor { .. } | ForceParam::Load { .. }));
    let mut out = Inputs {
        repositioned,
        drives: wanted.into_iter().map(|(t, _)| t).collect(),
        warnings,
        has_input: !model.drives.is_empty() || pushes,
        has_forces,
        has_energy: has_forces || use_dynamics,
        damped: Vec::new(),
        not_damped: Vec::new(),
        friction_left_out: Vec::new(),
    };
    if use_dynamics {
        joint_damping(map, model, &mut out);
    }
    Ok(out)
}

/// What drive `k` (on `t`) takes at sample `s`.
fn drive_sample(t: &Target, k: usize, s: &dyn_::Sample) -> Option<DriveSample> {
    let raw = s.drives.get(k).copied()?;
    let rate = s.joints.get(t.slot).and_then(|j| j.rates.get(t.index)).copied()?;
    // mN·mm to N·m and mN to N; mN·mm·rad/s and mN·mm/s are µW.
    Some(DriveSample {
        joint: t.id,
        index: t.index,
        effort: raw * if t.angle { 1e-6 } else { 1e-3 },
        velocity: if t.angle { rate.to_degrees() } else { rate },
        power_w: raw * rate * 1e-6,
    })
}

/// A joint's force (N) and torque (N·m) at sample `s`, per simulated joint.
fn reactions(map: &Mapping, s: &dyn_::Sample) -> Vec<JointReaction> {
    let v = |v: Vec3, k: f64| [v.x * k, v.y * k, v.z * k];
    map.joints
        .iter()
        .enumerate()
        .filter_map(|(at, (id, _))| s.joints.get(at).map(|j| JointReaction { joint: *id, force: v(j.force, 1e-3), torque: v(j.torque, 1e-6) }))
        .collect()
}

/// Adds the work put in, the spring and damper energies, the reactions (if asked) and what the drives take to a sample.
pub(super) fn extend(out: &mut SimulationSample, map: &Mapping, inputs: &Inputs, s: &dyn_::Sample, with_reactions: bool) {
    if inputs.has_input {
        out.energy.input = Some(s.energy.input * 1e-6);
    }
    if inputs.has_energy {
        out.energy.spring = Some(s.energy.spring * 1e-6);
        out.energy.dissipated = Some(s.energy.dissipated * 1e-6);
    }
    if with_reactions {
        out.reactions = reactions(map, s);
    }
    out.drives = inputs.drives.iter().enumerate().filter_map(|(k, t)| drive_sample(t, k, s)).collect();
}

/// The largest absolute value and the sum of squares of a series of numbers.
#[derive(Default)]
struct Series {
    peak: f64,
    squares: f64,
    count: usize,
}

impl Series {
    fn add(&mut self, x: f64) {
        self.peak = self.peak.max(x.abs());
        self.squares += x * x;
        self.count += 1;
    }
    fn rms(&self) -> f64 {
        if self.count == 0 { 0.0 } else { (self.squares / self.count as f64).sqrt() }
    }
}

/// Peaks and RMS values of the joints' reactions and the drives' efforts and powers over the
/// output samples.
pub(super) fn summary(map: &Mapping, inputs: &Inputs, samples: &[dyn_::Sample]) -> SimulationSummary {
    let joints = map
        .joints
        .iter()
        .enumerate()
        .map(|(at, (id, _))| {
            let (mut force, mut torque) = (Series::default(), Series::default());
            for j in samples.iter().filter_map(|s| s.joints.get(at)) {
                force.add(j.force_size() * 1e-3);
                torque.add(j.torque_size() * 1e-6);
            }
            JointSummary { joint: *id, max_force_n: force.peak, rms_force_n: force.rms(), max_torque_nm: torque.peak, rms_torque_nm: torque.rms() }
        })
        .collect();
    let drives = inputs
        .drives
        .iter()
        .enumerate()
        .map(|(k, t)| {
            let (mut effort, mut power) = (Series::default(), Series::default());
            for d in samples.iter().filter_map(|s| drive_sample(t, k, s)) {
                effort.add(d.effort);
                power.add(d.power_w);
            }
            DriveSummary {
                joint: t.id,
                index: t.index,
                max_effort: effort.peak,
                rms_effort: effort.rms(),
                max_power_w: power.peak,
                rms_power_w: power.rms(),
            }
        })
        .collect();
    SimulationSummary { joints, drives }
}

/// A warning for each drive that takes more effort, or goes faster, than its joint's
/// `joint.dynamics` allows. Nothing without drives.
pub(super) fn limit_warnings(map: &Mapping, inputs: &Inputs, samples: &[dyn_::Sample]) -> Vec<String> {
    let mut out = Vec::new();
    for (k, t) in inputs.drives.iter().enumerate() {
        let Some(limits) = map.dynamics.get(&t.id).and_then(|l| l.get(t.index)).copied().flatten().map(|d| d.sane()) else { continue };
        let (mut effort, mut speed) = (0.0_f64, 0.0_f64);
        for d in samples.iter().filter_map(|s| drive_sample(t, k, s)) {
            effort = effort.max(d.effort.abs());
            // deg/s to rad/s, or mm/s to m/s.
            speed = speed.max(if t.angle { d.velocity.to_radians().abs() } else { d.velocity.abs() * 1e-3 });
        }
        let name = name_of(map, t.id);
        let (effort_unit, speed_unit) = if t.angle { ("N·m", "rad/s") } else { ("N", "m/s") };
        if let Some(limit) = limits.effort.filter(|limit| effort > limit * (1.0 + 1e-9)) {
            out.push(format!(
                "the drive on value {} of joint `{name}` needs up to {effort:.4} {effort_unit}, above the joint's effort limit of {limit} {effort_unit}",
                t.index
            ));
        }
        if let Some(limit) = limits.velocity.filter(|limit| speed > limit * (1.0 + 1e-9)) {
            out.push(format!(
                "the drive on value {} of joint `{name}` reaches {speed:.4} {speed_unit}, above the joint's velocity limit of {limit} {speed_unit}",
                t.index
            ));
        }
    }
    out
}

/// Joints that come apart by more than this (mm, or rad on an angle) in a run are reported.
const TORN_TOLERANCE: f64 = 1e-2;

/// The joints' names whose values a drive imposes, as "`A`, `B`"; empty without drives.
fn drive_names(map: &Mapping, inputs: &Inputs) -> String {
    let mut names: Vec<String> = Vec::new();
    for t in &inputs.drives {
        let name = format!("`{}`", name_of(map, t.id));
        if !names.contains(&name) {
            names.push(name);
        }
    }
    names.join(", ")
}

/// What to add to a failed run's message when drives were in it: a drive that asks a closed loop
/// for more than it can reach makes the equations unsolvable. Empty without drives.
fn drive_hint(map: &Mapping, inputs: &Inputs) -> String {
    if inputs.drives.is_empty() {
        return String::new();
    }
    format!(
        " (a drive on {} may ask a closed loop for more than it can reach: joint.drive to the value it reaches names the joint that cannot follow)",
        drive_names(map, inputs)
    )
}

/// Both callers must check closure before computing or exporting anything.
/// Observe accepted steps, not just output frames: a drive can leave the
/// feasible region and come back between two frames.
pub(super) fn solve(
    model: &Model,
    settings: &dyn_::Settings,
    map: &Mapping,
    inputs: &Inputs,
    require_closure: Option<bool>,
) -> Result<(dyn_::Trajectory, Option<String>)> {
    let strict = require_closure.unwrap_or(!inputs.drives.is_empty() && !inputs.repositioned);
    let mut first = None;
    let mut worst = 0.0_f64;
    let progress = solidcraft_doc::progress::current();
    let result = dyn_::simulate_monitored(model, settings, &mut |t, error| {
        if error > TORN_TOLERANCE {
            first.get_or_insert(t);
            worst = worst.max(error);
        }
        !(strict && first.is_some() || progress.as_ref().is_some_and(|p| p.is_cancelled()))
    });
    let torn = first.map(|time| torn_warning(map, inputs, time, worst));
    if strict && let Some(message) = &torn {
        return Err(bad(
            CMD,
            format!(
                "the motion diverged: {message}. To inspect the poses anyway, run motion.simulate with require_closure: false. The loads are not valid after separation."
            ),
        ));
    }
    let traj = result.map_err(|e| {
        let unsolvable =
            matches!(e, dyn_::DynamicsError::Diverged { .. } | dyn_::DynamicsError::StepTooSmall { .. } | dyn_::DynamicsError::Singular { .. });
        bad(CMD, if unsolvable { format!("{e}{}", drive_hint(map, inputs)) } else { e.to_string() })
    })?;
    Ok((traj, torn))
}

fn torn_warning(map: &Mapping, inputs: &Inputs, first: f64, worst: f64) -> String {
    let by = if inputs.drives.is_empty() {
        String::new()
    } else {
        format!(
            ": a drive on {} may ask a closed loop for more than it can reach (joint.drive to the value it reaches names the joint that cannot follow)",
            drive_names(map, inputs)
        )
    };
    format!("the joints came apart from t = {first:.4} s, by up to {worst:.3} mm or rad, so the poses after that are not a real motion{by}")
}
