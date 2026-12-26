//! `motion.simulate` (RFC #9719): the assembly's moving rigid groups simulated as rigid bodies
//! under gravity, through its joints and motion links, by `solidcraft_dynamics`.
//!
//! Each rigid group `assembly.mass_properties` finds becomes a body (mass, centre of mass and
//! inertia about it in the group's frame axes); fixed groups are the ground. A joint between two
//! groups becomes a solver joint between frames on them: A's frame where its origin is, and B's
//! with the mate (`flip_of`) taken off, so `B's frame = A's frame · motion(values)` as the joint
//! solver has it and the solver's values are the joint's. A joint inside one group, or between
//! two fixed groups, holds nothing that moves and is left out. Motion links between simulated
//! joints become linear links at their ratio, keeping the offset they have now. A joint's motion
//! limits become end-stops of the solver, and end-of-stroke dampers can be added at them
//! (`motion_limits.rs`). The run starts where the assembly is, at rest; the design does not move.

use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::TAU;

use cad_values::Vec3;
use serde_json::Value;
use solidcraft_doc::joints::{self, Coupling, JointDynamics, JointKind};
use solidcraft_doc::{Document, Mat, mat_inverse, mat_mul};
use solidcraft_dynamics as dyn_;
use solidcraft_dynamics::{Body, Coord, Link, Marker, Mat3, Model, Quat, STANDARD_GRAVITY, Settings, Stop};

use super::CommandSpec;
use super::mass_properties::{MassOptions, assembly_with, impossible_inertia};
use crate::params::bad;
use crate::schema::mass_properties::IncompleteMassBody;
use crate::schema::motion_simulate::{
    GroupPose, IntegratorParam, JointValues, SimulateParams, SimulateResult, SimulatedGroup, SimulationEnergy, SimulationSample,
};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

const CMD: &str = "motion.simulate";
const CONTRACT: TypedContract<SimulateParams> = TypedContract::new();

/// Longest run, s.
const MAX_DURATION: f64 = 3600.0;
/// Most numbers a run returns (samples × (groups + joint values)).
const MAX_OUTPUT: usize = 2_000_000;

pub static COMMANDS: &[CommandSpec] = &[CommandSpec::new(CMD, "Simulate Motion", crate::checked!("motion.simulate", run))
    .icon("play")
    .noundo()
    .enabled(enabled)
    .contract(&CONTRACT)
    .output(output_schema_for::<SimulateResult>)
    .params(
        "duration: s (> 0, at most 3600); step?: s (default 0.001); output_interval?: s (default duration/100, at least the step with rk4); \
         gravity?: [x,y,z] mm/s² (default [0,0,-9806.65]); \
         integrator?: \"rk4\" (default, fixed steps) or {type: \"adaptive\", rel_tol?, abs_tol?, min_step?, max_step?} (Dormand-Prince 5(4); tolerances default 1e-6, \
         steps 1e-9 s to output_interval); \
         drives?: [{joint: id|name, index?: 0, profile} or {study: id|name, duration?: s (default the simulated duration)}] (a joint value made to follow \
         a profile; the profile's numbers are degrees for angular values and mm for linear ones, rates per second; profile: {type: constant, value} \
         | {type: linear, value? (default the joint's value now; 0 for a motor), rate} | {type: ramp, from, to, start?, duration} (cycloidal) | {type: harmonic, offset?, amplitude, frequency (Hz), phase? (deg)} \
         | {type: table, points: [[s, value], ...]}; start it at the joint's own value; a study's steps are spread over its duration, its easings are followed, two keys at one step, a formula segment and a step easing that changes the value are refused, and configuration and parameter keys are not applied (a warning says so); table and study drives change speed abruptly at their points, so the \
         efforts reported miss the impulses there; driving a motion link's follower warns); \
         study?: id|name (as drives: [{study}]); \
         forces?: [{type: motor, joint, index?, effort: profile (N·m on angles, N on lengths)} | {type: joint_spring, joint, index?, stiffness (N·m/rad or N/mm), \
         damping? (N·m·s/rad or N·s/mm), rest? (deg or mm)} | {type: spring, a: {occurrence, point?}, b: {occurrence, point?}, stiffness (N/mm), damping? (N·s/mm), \
         free_length (mm), preload? (N)} | {type: load, occurrence, point?, force? [N], torque? [N·m]}] (points are world mm at the start, default the centre of \
         mass, or the world origin on the ground: occurrence 0 or a grounded one); \
         use_joint_dynamics?: bool (default false: apply the damping of joint.dynamics; its friction is not simulated); \
         end_stops?: {stiffness? (N/mm or N·m/rad: compliant end-stops), damping? (N·s/mm or N·m·s/rad), \
         limits?: [{joint, index?, bound?: min|max, stiffness?, damping?}]} (a joint value's saved limits are rigid stops by default; with a \
         stiffness they are one-sided spring-dampers that only push back, both limits of a value alike, and one a value starts past pushes it \
         back at once; a driven or linked value keeps its rigid stops, with a warning); \
         dampers?: [{joint, index?, bound: min|max, stroke (mm or deg, at most the travel between the limits), model?: linear|quadratic|table, c? \
         (N·s/mm, N·s²/mm²; N·m·s/rad, N·m·s²/rad² on an angle), table?: [[stroke, force], ...] (mm or deg, N or N·m), return_spring?: {stiffness, preload?}, \
         max_energy_per_impact_j?, max_energy_per_hour_j?}] (an end-of-stroke damper starts a stroke before the limit it is at: while the compression \
         grows it resists with c·v, c·v² or the table's force (which ramps up from nothing over the first mm/s or deg/s of speed, longer with a long fixed step on a light mass), only then, and the return spring pushes back; the limit's stop takes over where \
         the stroke is used up (bottomed out); a damper on a driven or linked value is left out with a warning; a warning says when an impact absorbs more \
         than the per-impact capacity, or the energy absorbed over the run, extrapolated to an hour, more than the per-hour one); \
         include_reactions?: bool (default false: per sample reactions: [{joint, force: [N], torque: [N·m]}], what the joint puts on its B side, world, about the joint frame's origin; the torque leaves out what drives, motors, joint springs, end-stops and dampers apply about the joint's free axis); \
         summary_only?: bool (default false: no samples, only the summary); \
         output_path?: file path (also writes the whole result, samples included, as JSON; the files an agent may write only); \
         apply_overrides?: bool (default false: every body at its material's density; true: a component with mass values saved by component.physical_override counts by them, replace or add, with its centre of mass and inertia when given, as assembly.mass_properties applies them; mass_complete: false and incomplete_mass_bodies: [{component, body, reason}] then appear when a body adds 0 kg or uses the default material) \
         → groups: [{group, occurrences, mass_kg}] (the moving rigid groups, as \
         assembly.mass_properties finds them), joints: [ids] and links: [indices] simulated, samples: [{time, groups: [{group, \
         origin, x, y, z}] (each moving group's frame, world mm), joints: [{joint, values, at_stop?}] (deg and mm; at_stop: which of the \
         joint's values sit at a saved limit), energy: {kinetic, \
         potential (gravity only), input? (J of work put in by drives, motors and loads, when there are any), spring?, dissipated? (J stored in springs and taken out by \
         dampers and stops, with forces, use_joint_dynamics, compliant end_stops or dampers)}, drives?: [{joint, index, effort (N·m or N), velocity (deg/s or mm/s), power_w}] (what each \
         drive takes), reactions? (with include_reactions)}], summary? (with drives, forces, include_reactions or summary_only: {joints: [{joint, max_force_n, \
         rms_force_n, max_torque_nm, rms_torque_nm}], drives: [{joint, index, max_effort, rms_effort, max_power_w, rms_power_w}]}, peaks are absolute values and \
         RMS values are over the output samples), impacts? (each arrival on a limit's stop, a compliant end-stop or a damper, by time: [{time, joint, index, \
         bound: min|max, element: end_stop|compliant_stop|damper, arrival_speed (deg/s or mm/s), peak_force? (N or N·m, dampers and compliant stops), impulse? \
         (N·s or N·m·s, rigid stops), absorbed_energy_j (a rigid stop takes the kinetic energy of what it stops, also counted as dissipated), stroke_used? (deg or \
         mm), bottomed_out? (dampers)}]), output_path?, steps, max_constraint_error (the maximum absolute equation residual at output samples, \
         in mm for translations, radians for angular links and dimensionless for axis alignment), redundant_equations, warnings. \
         Starts where the assembly is, at rest, \
         every body at its material's density; revolute, slider, cylindrical, planar, ball and rigid joints between rigid groups, \
         and gear, rack-and-pinion and screw links; a joint's saved limits stop and hold its values in the run (a hard stop with no \
         bounce, unless end_stops makes them compliant; a ball joint's limits are left out with a warning); a joint inside one rigid group or between fixed groups is left out. Read-only: \
         the design does not move",
    )];

fn enabled(s: &Session) -> std::result::Result<(), String> {
    if s.doc.active_occurrences().any(|o| !o.grounded) { Ok(()) } else { Err("needs a component that is not grounded".into()) }
}

/// A frame (column-major `Mat`) as origin and axes.
fn frame_parts(m: &Mat) -> (Vec3, Vec3, Vec3, Vec3) {
    let col = |c: usize| m.get(c).map_or(Vec3::ZERO, |v| Vec3::new(v[0], v[1], v[2]));
    (col(3), col(0), col(1), col(2))
}

/// A moving body's place: its centre of mass (world) and axes (body → world), and its centre in
/// its group frame's coordinates.
#[derive(Clone, Copy)]
struct Placed {
    index: usize,
    center: Vec3,
    axes: Mat3,
    local_center: Vec3,
}

/// What the solver's model maps back to.
pub(crate) struct Mapping {
    /// Group index → its body, `None` for a fixed group.
    bodies: BTreeMap<usize, Placed>,
    /// The joints simulated: (id, kind), in solver order.
    joints: Vec<(u64, JointKind)>,
    /// Effective document values, including the initial angular branch (radians and mm).
    initial_values: BTreeMap<u64, Vec<f64>>,
    links: Vec<usize>,
    /// Each simulated link's follower: (joint id, value index).
    link_followers: Vec<(u64, usize)>,
    groups: Vec<SimulatedGroup>,
    warnings: Vec<String>,
    /// Occurrence → its rigid group.
    group_of: BTreeMap<u64, usize>,
    /// The simulated joints' names, by id.
    names: BTreeMap<u64, String>,
    /// The simulated joints' `joint.dynamics`, by id and value index.
    dynamics: BTreeMap<u64, Vec<Option<JointDynamics>>>,
    /// The bodies the masses leave out or guess (only with `apply_overrides`).
    incomplete: Vec<IncompleteMassBody>,
    /// The simulated joints' motion limits (radians and mm), by id and value index, for the joints that have any.
    limits: BTreeMap<u64, Vec<Option<(f64, f64)>>>,
}

fn arr(v: [f64; 3]) -> Vec3 {
    Vec3::new(v[0], v[1], v[2])
}

/// Makes the saved inertias of `doc` ones the equations of motion can be solved with, which need a
/// positive moment about every axis. One no body can have is left out, so that the saved mass is
/// spread as the component's bodies are; returned with the component's id, to be warned about. One
/// that only its rounding takes below 0 (a thin rod's) has its first three values raised by 3 %,
/// just past the slack [`solidcraft_doc::PhysicalOverride::inertia_is_possible`] gives it.
fn solvable_inertias(doc: &mut Document) -> Vec<(u64, String)> {
    let odd = doc.impossible_inertias().map(|c| (c.id, format!("{}; its mass is spread as its bodies are", impossible_inertia(&c.name)))).collect();
    for c in &mut doc.components {
        let added = c.physical_note.as_mut().and_then(|note| note.addition.as_mut());
        for values in c.physical_override.iter_mut().chain(added) {
            if !values.inertia_is_possible() {
                values.inertia = None;
            } else if let Some([xx, yy, zz, xy, xz, yz]) = values.inertia
                && Mat3([[xx, xy, xz], [xy, yy, yz], [xz, yz, zz]]).spd_inverse().is_none()
            {
                values.inertia = Some([xx * 1.03, yy * 1.03, zz * 1.03, xy, xz, yz]);
            }
        }
    }
    odd
}

/// The design (pending moves applied) as a dynamics model with the given gravity (mm/s²), every
/// body weighed as its bodies are (no saved mass values).
pub(crate) fn model_of(s: &Session, gravity: Vec3) -> Result<(Model, Mapping)> {
    model_of_with(s, gravity, MassOptions::default())
}

/// [`model_of`] with the mass options `assembly.mass_properties` takes: with `apply_overrides`
/// each body is the mass, centre of mass and inertia a component's saved mass values give.
pub(crate) fn model_of_with(s: &Session, gravity: Vec3, options: MassOptions) -> Result<(Model, Mapping)> {
    let mut doc = s.doc.active_assembly().into_owned();
    for occurrence in &mut doc.occurrences {
        if let Some(transform) = s.pending_moves.get(&occurrence.id) {
            occurrence.transform = *transform;
        }
    }
    let odd = if options.apply_overrides { solvable_inertias(&mut doc) } else { Vec::new() };
    let state = s.model.state();
    let mass = assembly_with(&doc, &state, options)?;
    let group_of: BTreeMap<u64, usize> = mass.occurrences.iter().map(|o| (o.occurrence, o.group)).collect();
    let mut model = Model { gravity, ..Model::default() };
    let fixed_groups: BTreeSet<usize> = mass.groups.iter().filter(|g| g.fixed).map(|g| g.group).collect();
    let moving_components: BTreeSet<u64> = mass.occurrences.iter().filter(|o| !fixed_groups.contains(&o.group)).map(|o| o.component).collect();
    let incomplete: Vec<IncompleteMassBody> =
        mass.incomplete_mass_bodies.iter().filter(|b| moving_components.contains(&b.component)).cloned().collect();
    let odd = odd.into_iter().filter(|(component, _)| moving_components.contains(component)).map(|(_, warning)| warning);
    let mut map = Mapping {
        bodies: BTreeMap::new(),
        joints: Vec::new(),
        initial_values: joints::joint_values(&doc.assembly),
        links: Vec::new(),
        link_followers: Vec::new(),
        groups: Vec::new(),
        warnings: mass.warnings.iter().cloned().chain(odd).collect(),
        group_of: group_of.clone(),
        names: BTreeMap::new(),
        dynamics: BTreeMap::new(),
        incomplete,
        limits: BTreeMap::new(),
    };
    for g in &mass.groups {
        if g.fixed {
            continue;
        }
        let names = || g.occurrences.iter().map(|o| o.to_string()).collect::<Vec<_>>().join(", ");
        let Some(m) = g.mass else {
            return Err(bad(CMD, format!("the rigid group of occurrences {} has no mass: give its bodies a closed solid", names())));
        };
        let Some(inertia) = m.inertia_local_kg_mm2 else {
            return Err(bad(
                CMD,
                format!(
                    "the rigid group of occurrences {} has no inertia (an open mesh, a scaled frame, or a saved inertia that is not physically possible with no closed body to go by)",
                    names()
                ),
            ));
        };
        if inertia.iter().flatten().all(|x| *x == 0.0) {
            return Err(bad(
                CMD,
                format!(
                    "the rigid group of occurrences {} is a point mass with no inertia (an added mass with no body to spread it): give `inertia` in component.physical_override",
                    names()
                ),
            ));
        }
        let axes = Mat3::from_cols(arr(g.frame.x), arr(g.frame.y), arr(g.frame.z));
        let orientation =
            Quat::from_mat3(&axes).ok_or_else(|| bad(CMD, format!("the rigid group of occurrences {} is not placed by a rotation", names())))?;
        let center = arr(m.center_of_mass_mm);
        let index = model.bodies.len();
        model.bodies.push(Body {
            mass: m.mass_kg,
            inertia: Mat3(inertia),
            position: center,
            orientation,
            velocity: Vec3::ZERO,
            angular_velocity: Vec3::ZERO,
        });
        // The axes the body really has (the frame's, made exactly orthonormal).
        map.bodies.insert(g.group, Placed { index, center, axes: orientation.to_mat3(), local_center: arr(m.center_of_mass_local_mm) });
        map.groups.push(SimulatedGroup { group: g.group, occurrences: g.occurrences.clone(), mass_kg: m.mass_kg });
    }
    if model.bodies.is_empty() {
        return Err(bad(CMD, "nothing can move: every rigid group is grounded or tied to the ground"));
    }
    // A world frame as a marker on a group's body (or the ground).
    let marker = |group: usize, w: &Mat| -> Marker {
        let (o, x, _, z) = frame_parts(w);
        match map.bodies.get(&group) {
            Some(p) => {
                let back = p.axes.transpose();
                Marker::new(Some(p.index), back.mul_vec(o - p.center), back.mul_vec(z), back.mul_vec(x))
            }
            None => Marker::ground(o, z, x),
        }
    };
    let mut simulated: BTreeMap<u64, usize> = BTreeMap::new();
    for j in doc.assembly.joints.iter().filter(|j| !j.suppressed) {
        let (Some(&ga), Some(&gb)) = (group_of.get(&j.a.occurrence), group_of.get(&j.b.occurrence)) else {
            return Err(bad(CMD, format!("joint `{}` names an occurrence that is not in the assembly", j.name)));
        };
        if ga == gb || (!map.bodies.contains_key(&ga) && !map.bodies.contains_key(&gb)) {
            continue;
        }
        // A saved limit stops the joint's value in the run (end-stop elements and dampers can be
        // added at it, `motion_limits.rs`). A ball joint's cone limits have no joint value to
        // stop, so they are left out with a warning.
        let limited = j.kind != JointKind::Ball && j.limits.iter().take(j.kind.dofs().len()).any(Option::is_some);
        if j.kind == JointKind::Ball {
            if j.limits.iter().take(j.kind.dofs().len()).any(Option::is_some) {
                map.warnings.push(format!("ball joint `{}`: its limits are not simulated", j.name));
            }
        } else {
            for (dof, l) in j.limits.iter().take(j.kind.dofs().len()).enumerate() {
                let Some((lo, hi)) = l.filter(|(lo, hi)| lo.is_finite() && hi.is_finite()) else { continue };
                model.stops.push(Stop { at: Coord::new(model.joints.len(), dof), lower: lo, upper: hi });
            }
        }
        let kind = match j.kind {
            JointKind::Rigid => dyn_::JointKind::Rigid,
            JointKind::Revolute => dyn_::JointKind::Revolute,
            JointKind::Slider => dyn_::JointKind::Slider,
            JointKind::Cylindrical => dyn_::JointKind::Cylindrical,
            JointKind::Planar => dyn_::JointKind::Planar,
            JointKind::Ball => dyn_::JointKind::Ball,
            other => {
                return Err(bad(
                    CMD,
                    format!(
                        "not supported yet: joint `{}` is a {other:?} joint; simulation takes revolute, slider, cylindrical, planar, ball and rigid joints",
                        j.name
                    ),
                ));
            }
        };
        let resolve = |o: &joints::JointOrigin| {
            joints::resolve_origin(&doc, &state, o).map_err(|e| bad(CMD, format!("joint `{}`: its origin is lost ({e})", j.name)))
        };
        let (fa, fb) = (resolve(&j.a)?, resolve(&j.b)?);
        let wa = mat_mul(&joints::occurrence_world(&doc, j.a.occurrence), &j.offset_frame_a(fa));
        let unmate = mat_inverse(&joints::flip_of(j)).ok_or_else(|| bad(CMD, format!("joint `{}`: its offset can't be undone", j.name)))?;
        let wb = mat_mul(&mat_mul(&joints::occurrence_world(&doc, j.b.occurrence), &fb), &unmate);
        simulated.insert(j.id, model.joints.len());
        model.joints.push(dyn_::Joint { kind, a: marker(ga, &wa), b: marker(gb, &wb) });
        map.joints.push((j.id, j.kind));
        map.names.insert(j.id, j.name.clone());
        map.dynamics.insert(j.id, j.dynamics.clone());
        if limited {
            map.limits.insert(j.id, j.limits.iter().take(j.kind.dofs().len()).copied().collect());
        }
    }
    // Keep the indices from the saved assembly, omitting links to inactive joints.
    for (i, l) in s.doc.assembly.links.iter().enumerate() {
        if !map.initial_values.contains_key(&l.a) || !map.initial_values.contains_key(&l.b) {
            continue;
        }
        if matches!(l.coupling, Some(Coupling::Cam(_))) {
            return Err(bad(CMD, format!("not supported yet: motion link {i} is a cam")));
        }
        let (Some(&a), Some(&b)) = (simulated.get(&l.a), simulated.get(&l.b)) else {
            // A link between joints that hold nothing moving moves nothing either.
            if simulated.contains_key(&l.a) || simulated.contains_key(&l.b) {
                let other = if simulated.contains_key(&l.a) { l.b } else { l.a };
                let other = doc.assembly.joints.iter().find(|j| j.id == other);
                // Why the other joint is not simulated, as the joints above are chosen.
                let held = match other {
                    Some(j) if j.suppressed => format!("the suppressed joint `{}`", j.name),
                    Some(j) if group_of.get(&j.a.occurrence) == group_of.get(&j.b.occurrence) => "one inside a rigid group".to_string(),
                    _ => "one between fixed parts".to_string(),
                };
                return Err(bad(CMD, format!("not supported yet: motion link {i} ties a simulated joint to {held}")));
            }
            continue;
        };
        model.links.push(Link { driver: Coord::new(a, l.ia), follower: Coord::new(b, l.ib), ratio: l.ratio, offset: None });
        map.links.push(i);
        map.link_followers.push((l.b, l.ib));
    }
    Ok((model, map))
}

fn finite_positive(cmd_field: &str, v: f64) -> Result<f64> {
    if v.is_finite() && v > 0.0 { Ok(v) } else { Err(bad(CMD, format!("`{cmd_field}` must be a positive number of seconds"))) }
}

/// One warning per link whose follower sits at a stop in the run: the link and the stop then
/// pull against each other.
fn stop_warnings(map: &Mapping, samples: &[dyn_::Sample]) -> Vec<String> {
    let mut out = Vec::new();
    for (i, follower) in map.links.iter().zip(&map.link_followers) {
        let Some(at) = map.joints.iter().position(|(id, _)| *id == follower.0) else { continue };
        let stopped = samples.iter().any(|s| s.joints.get(at).is_some_and(|j| j.at_stop.get(follower.1) == Some(&true)));
        if stopped {
            out.push(format!("motion link {i}: its follower sits at a stop in this run"));
        }
    }
    out
}

fn run(s: &mut Session, p: &Value) -> Result<Value> {
    let params: SimulateParams = serde_json::from_value(p.clone()).map_err(|e| bad(CMD, e.to_string()))?;
    let duration = finite_positive("duration", params.duration)?;
    if duration > MAX_DURATION {
        return Err(bad(CMD, format!("`duration` is at most {MAX_DURATION} s")));
    }
    let step = finite_positive("step", params.step.unwrap_or(1e-3))?;
    let output_interval = finite_positive("output_interval", params.output_interval.unwrap_or(duration / 100.0))?;
    // A fixed step lands on every sample, so samples are at least a step apart; an adaptive run chooses its own steps.
    let output_interval = if matches!(params.integrator, Some(IntegratorParam::Adaptive(_))) { output_interval } else { output_interval.max(step) };
    let gravity = match params.gravity {
        Some(g) if g.iter().all(|c| c.is_finite() && c.abs() < 1e9) => arr(g),
        Some(_) => return Err(bad(CMD, "`gravity` must be three finite numbers (mm/s²)")),
        None => Vec3::new(0.0, 0.0, -STANDARD_GRAVITY),
    };
    let mut settings = Settings::rk4(duration, step, output_interval);
    if let Some(IntegratorParam::Adaptive(a)) = &params.integrator {
        settings.integrator = dyn_::Integrator::Adaptive {
            rel_tol: a.rel_tol.unwrap_or(1e-6),
            abs_tol: a.abs_tol.unwrap_or(1e-6),
            min_step: a.min_step.unwrap_or(1e-9),
            max_step: a.max_step.unwrap_or(output_interval),
        };
    }
    settings.validate().map_err(|e| bad(CMD, e.to_string()))?;
    // A file the result is also written to, checked before the run is spent.
    let output_path = match params.output_path.as_deref() {
        None => None,
        Some(path) if path.trim().is_empty() || path.len() >= 4096 => return Err(bad(CMD, "`output_path` must be a file path")),
        Some(path) => {
            solidcraft_io::vfs::check(path).map_err(|e| EngineError::Other(e.to_string()))?;
            Some(path.to_string())
        }
    };
    let summary_only = params.summary_only.unwrap_or(false);
    let reactions = params.include_reactions.unwrap_or(false);
    let (mut model, map) =
        model_of_with(s, gravity, MassOptions { apply_overrides: params.apply_overrides.unwrap_or(false), ..MassOptions::default() })?;
    let mut inputs = inputs::apply(s, &params, &map, duration, &mut model)?;
    // The joints' limits and the dampers asked for (their energies are reported like the springs').
    let stops = limits::apply(s, &params, &map, &mut model)?;
    inputs.has_energy |= stops.any();
    // The samples are built when they are returned or written.
    let keep = !summary_only || output_path.is_some();
    let samples = (duration / output_interval).ceil() + 1.0;
    let mut per_sample = map.bodies.len() * 12 + model.joints.len() * 3 + 2;
    if reactions {
        per_sample += model.joints.len() * 6;
    }
    // The energy numbers a sample holds beyond kinetic and potential: input, and spring with dissipated.
    per_sample += inputs.drives.len() * 4 + usize::from(inputs.has_input) + if inputs.has_energy { 2 } else { 0 };
    if keep && !(samples * per_sample as f64 <= MAX_OUTPUT as f64) {
        return Err(bad(CMD, format!("the run would return more than {MAX_OUTPUT} numbers: take a longer output_interval")));
    }
    let traj = dyn_::simulate(&model, &settings).map_err(|e| {
        let unsolvable =
            matches!(e, dyn_::DynamicsError::Diverged { .. } | dyn_::DynamicsError::StepTooSmall { .. } | dyn_::DynamicsError::Singular { .. });
        bad(CMD, if unsolvable { format!("{e}{}", inputs::drive_hint(&map, &inputs)) } else { e.to_string() })
    })?;
    let first = traj.samples.first().ok_or_else(|| bad(CMD, "the simulation returned no samples"))?;
    let mut ball_near = BTreeMap::new();
    let samples = if keep {
        traj.samples
            .iter()
            .map(|smp| {
                let mut out = sample(&map, smp, first, &mut ball_near)?;
                inputs::extend(&mut out, &map, &inputs, smp, reactions);
                Ok(out)
            })
            .collect::<Result<Vec<_>>>()?
    } else {
        Vec::new()
    };
    let summary = (summary_only || reactions || inputs.has_input || inputs.has_forces).then(|| inputs::summary(&map, &inputs, &traj.samples));
    let mut warnings = map.warnings.clone();
    warnings.extend(inputs.warnings.iter().cloned());
    warnings.extend(inputs::limit_warnings(&map, &inputs, &traj.samples));
    warnings.extend(inputs::torn_warning(&map, &inputs, &traj.samples));
    warnings.extend(stop_warnings(&map, &traj.samples));
    warnings.extend(stops.warnings.iter().cloned());
    let (impacts, impact_warnings) = limits::report(&stops, &model, &map, &traj.impacts, &traj.stop_energy, duration);
    warnings.extend(impact_warnings);
    // The simulation does not read contacts: a part runs through what `joint.drive` would stop it at.
    let assembly = &s.doc.assembly;
    if assembly.contact_enabled && (assembly.contact_all || assembly.contact_sets.iter().any(|c| !c.suppressed)) {
        warnings.push("contact sets are enabled but motion.simulate does not use them: parts can pass through each other".to_string());
    }
    let mut out = SimulateResult {
        groups: map.groups.clone(),
        joints: map.joints.iter().map(|(id, _)| *id).collect(),
        links: map.links.clone(),
        samples,
        steps: traj.stats.steps,
        max_constraint_error: traj.stats.max_constraint_error,
        redundant_equations: traj.stats.redundant_equations,
        warnings,
        mass_complete: (!map.incomplete.is_empty()).then_some(false),
        incomplete_mass_bodies: map.incomplete.clone(),
        param_warnings: Vec::new(),
        summary,
        impacts,
        output_path: None,
    };
    if let Some(path) = output_path {
        let text = serde_json::to_string_pretty(&out).map_err(|e| EngineError::Other(e.to_string()))?;
        solidcraft_io::write_atomic(std::path::Path::new(&path), text.as_bytes(), false).map_err(|e| EngineError::Other(format!("{path}: {e}")))?;
        out.output_path = Some(path);
    }
    if summary_only {
        out.samples.clear();
    }
    serde_json::to_value(out).map_err(|e| EngineError::Other(e.to_string()))
}

fn sample(map: &Mapping, s: &dyn_::Sample, first: &dyn_::Sample, ball_near: &mut BTreeMap<u64, [f64; 3]>) -> Result<SimulationSample> {
    let v = |v: Vec3| [v.x, v.y, v.z];
    let groups = map
        .bodies
        .iter()
        .filter_map(|(group, p)| {
            let b = s.bodies.get(p.index)?;
            let r = b.orientation.to_mat3();
            // The group frame's origin sits at −(its centre in frame coordinates) from the centre.
            let origin = b.position - r.mul_vec(p.local_center);
            Some(GroupPose { group: *group, origin: v(origin), x: v(r.col(0)), y: v(r.col(1)), z: v(r.col(2)) })
        })
        .collect();
    let joints = map
        .joints
        .iter()
        .enumerate()
        .map(|(at, (id, kind))| {
            let invalid = || bad(CMD, format!("the simulation returned invalid values for joint {id}"));
            let j = s.joints.get(at).ok_or_else(invalid)?;
            let initial = map.initial_values.get(id).ok_or_else(invalid)?;
            if j.values.len() != kind.dofs().len() {
                return Err(invalid());
            }
            let values = if *kind == JointKind::Ball {
                let [x, y, z] = j.values.as_slice() else { return Err(invalid()) };
                let near = match ball_near.get(id) {
                    Some(near) => *near,
                    None => {
                        let [a, b, c] = initial.as_slice() else { return Err(invalid()) };
                        [*a, *b, *c]
                    }
                };
                // Euler angles have no unique winding. Follow the nearest branch at each
                // returned orientation, beginning with the design's own yaw, pitch and roll.
                let values = joints::ball_values_from_rotation_vector(Vec3::new(*x, *y, *z), near).ok_or_else(invalid)?;
                let reported: Vec<f64> = values.into_iter().map(f64::to_degrees).collect();
                if !reported.iter().all(|value| value.is_finite()) {
                    return Err(invalid());
                }
                ball_near.insert(*id, values);
                reported
            } else {
                j.values
                    .iter()
                    .enumerate()
                    .map(|(i, value)| {
                        let reported = if kind.is_angle(i) {
                            let start = initial.get(i).ok_or_else(invalid)?;
                            let first = first.joints.get(at).and_then(|j| j.values.get(i)).ok_or_else(invalid)?;
                            // The solver counts turns at integration steps. Restore only the
                            // document's initial whole-turn branch, using a constant offset.
                            (value + TAU * ((start - first) / TAU).round()).to_degrees()
                        } else {
                            *value
                        };
                        if reported.is_finite() { Ok(reported) } else { Err(invalid()) }
                    })
                    .collect::<Result<Vec<_>>>()?
            };
            let at_stop = (!j.at_stop.is_empty()).then(|| j.at_stop.clone());
            Ok(JointValues { joint: *id, values, at_stop })
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(SimulationSample {
        time: s.time,
        groups,
        joints,
        energy: SimulationEnergy {
            kinetic: s.energy.kinetic * 1e-6,
            potential: s.energy.gravity * 1e-6,
            input: None,
            spring: None,
            dissipated: None,
        },
        reactions: Vec::new(),
        drives: Vec::new(),
    })
}

#[path = "motion_simulate_inputs.rs"]
mod inputs;

#[path = "motion_limits.rs"]
mod limits;

#[cfg(test)]
#[path = "motion_limits_tests.rs"]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod limits_tests;

// `motion.load_case`: the loads of one part over a run of this simulation.
#[path = "motion_load_case.rs"]
pub(crate) mod load_case;

#[cfg(test)]
#[path = "motion_simulate_tests.rs"]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests;
