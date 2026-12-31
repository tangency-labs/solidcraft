//! `motion.load_case` (#24244): the loads a simulated motion puts on one part, for a structural
//! solver. It runs the same simulation as `motion.simulate` (a child of that module, so it uses
//! its model builder and its inputs) and, for a target occurrence, reports
//!
//! - every interface wrench in the part's own frame: the joints between the part's rigid group
//!   and the rest (the constraint wrench plus what motors, joint springs and drives apply),
//!   the rigid joints inside the group, cut, and the springs and loads applied to the part;
//! - the weight and the inertial loads (the frame's linear and angular acceleration);
//! - the worst instants and the min/max envelope of every interface;
//! - optionally the split of an interface wrench over a bolt group.
//!
//! A rigid group is one body of the solve, so a rigid joint inside it carries no reaction there.
//! Its wrench is found afterwards, by Newton-Euler equilibrium of the part of the group on the far
//! side of the cut, with the body's own acceleration the solver returns (`BodyState::acceleration`):
//!
//! `F_cut = m (a_com − g) − Σ F_other`, `M_cut = I α + ω × (I ω) − Σ M_other` (about the centre of
//! mass, then moved to the cut point), `F_other` and `M_other` being the joint reactions, applied
//! efforts, springs and loads on that side. What the far side puts on the part is its negative.
//! `docs/motion-load-case.md` has the equations, the export format and the assumptions.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde_json::Value;
use solidcraft_doc::joints::{self, JointKind, JointOrigin, Snap};
use solidcraft_doc::{Document, Mat, ModelState, apply_point, mat_inverse, mat_mul};
use solidcraft_dynamics as dyn_;
use solidcraft_dynamics::{Force, Mat3, Model, STANDARD_GRAVITY, Settings};
use solidcraft_geom::prelude::*;
use solidcraft_kernel::api::Vec3;

use super::{MAX_DURATION, Placed, arr, frame_parts, inputs, model_of};
use crate::cmd::CommandSpec;
use crate::cmd::joints::occurrence_id;
use crate::cmd::mass_properties::{MassBody, assembly};
use crate::params::bad;
use crate::schema::mass_properties::AssemblyMassResult;
use crate::schema::motion_load_case::{
    Balance, BoltGroupParam, BoltGroupResult, BoltLoad, BoltSample, ComponentRange, ExportFormat, FaceRef, InertialLoads, InertialSample, Interface,
    InterfaceFrame, InterfaceKind, LoadCaseParams, LoadCaseResult, WrenchSample,
};
use crate::schema::motion_simulate::{ForceParam, IntegratorParam, SimulateParams};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

#[path = "motion_load_case_export.rs"]
mod export;
#[path = "motion_load_case_math.rs"]
mod math;
#[cfg(test)]
#[path = "motion_load_case_tests.rs"]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests;

use solidcraft_dynamics::loads::{self, Body, Motion, Wrench};

const CMD: &str = "motion.load_case";
const CONTRACT: TypedContract<LoadCaseParams> = TypedContract::new();

/// Most numbers a load case returns or writes.
const MAX_OUTPUT: usize = 2_000_000;
/// Most bolts in all the groups of a call.
const MAX_BOLTS: usize = 1000;
/// A seated bolt's default distance from the interface plane, mm.
const SEAT_TOLERANCE: f64 = 1.0;
/// mN in an N, and mN·mm in an N·m.
const N_PER_SOLVER: f64 = 1e-3;
const NM_PER_SOLVER: f64 = 1e-6;
/// How far the loads on the group may be from adding up to its motion, relative to their size,
/// before the run says so.
const GROUP_TOLERANCE: f64 = 1e-4;
/// N·m in N·mm.
const NMM_PER_NM: f64 = 1e3;

pub(crate) static COMMANDS: &[CommandSpec] = &[CommandSpec::new(CMD, "Part Load Case", crate::checked!("motion.load_case", run))
    .icon("play")
    .noundo()
    .enabled(super::enabled)
    .contract(&CONTRACT)
    .output(output_schema_for::<LoadCaseResult>)
    .params(
        "occurrence: id|name (the part; it must be in a moving rigid group); \
         simulation: {duration, step?, output_interval?, gravity?, integrator?, drives?, study?, forces?, use_joint_dynamics?, require_closure?, end_stops?, dampers?} (the run, \
         the inputs of motion.simulate; its output_path, summary_only and include_reactions are not accepted here; what the stops of joint limits, \
         end-stops and dampers hold is not reported: a run where one acts gives balance.complete false with a warning; \
         separated joints follow motion.simulate's closure check, diagnostic results are incomplete and cannot be exported as CSV); \
         rigid_joints?: [id|name] (rigid joints of the part's rigid group to cut, each touching the part (others are refused, a repeat is cut once), \
         default every one tying the part to a neighbour, [] none; a joint on a closed loop of rigid joints is statically indeterminate and is left \
         out with a warning; a part tied to its group by nesting, not a joint, gives balance.complete false with a warning); \
         bolts?: [{name?, interface: id|name (a joint of the result), positions?: [[x,y,z]] (world mm at the start, projected on the interface plane), \
         occurrences?: [id|name] (bolt parts seated at the interface: their frame origins), seat_tolerance?: mm (default 1)}] (the wrench of the interface \
         shared over the bolts as a rigid bolt group: axial N/n plus M·y/Σy² bending, shear F/n plus T·r/Σr² torsion, about the group's centroid; equal bolts, rigid plates, \
         no preload or prying); \
         include_samples?: bool (default false: peaks and envelopes only); \
         output_path?: file path (also writes the load case, every instant included, as JSON or CSV; the files an agent may write only); \
         format?: \"json\"|\"csv\" (default csv for a path ending in .csv, else json) \
         → occurrence, name, group, mass_kg, center_of_mass (mm, part coordinates), inertia_kg_mm2 (about the centre of mass, part axes), gravity, instants, \
         interfaces: [{name, kind: moving_joint|rigid_cut|applied_load, joint?, joint_kind?, other_occurrence?, frame: {origin, x, y, z} (part coordinates; the wrench is \
         about its origin), faces?: [{side: near|far, occurrence, face, role}], peaks: {max_force, max_moment, combined}: {time, score, force, moment}, \
         envelope: {fx, fy, fz, mx, my, mz}: {min, max, time_of_min, time_of_max}, samples?: [{time, force [N], moment [N·m]}] (what the neighbour puts on the part, part axes)}], \
         inertial: {weight_n, max_acceleration, max_angular_velocity, max_angular_acceleration, max_inertial_force, their times, samples?: [{time, gravity, acceleration, \
         angular_velocity, angular_acceleration, weight, inertial_force, inertial_moment}]}, bolt_groups?: [{name, interface, centroid, bending_carried, torsion_carried, \
         bolts: [{index, position, in_plane, min_axial, max_axial, max_shear, their times, samples?: [{time, axial [N], shear [N, N]}]}]}], \
         balance: {complete, max_force_residual, max_moment_residual} (weight + inertial loads + interface wrenches, ~0 when complete), instants, steps, \
         max_constraint_error, warnings, output_path?. Read-only: the design does not move",
    )];

/// An error the simulation's builders raise, under this command's name.
fn rebrand(e: EngineError) -> EngineError {
    match e {
        EngineError::BadParams { msg, .. } => bad(CMD, msg),
        other => other,
    }
}

fn finite_positive(field: &str, v: f64) -> Result<f64> {
    if v.is_finite() && v > 0.0 { Ok(v) } else { Err(bad(CMD, format!("`simulation.{field}` must be a positive number of seconds"))) }
}

/// The solver's settings, the duration and the gravity a run asks for (as `motion.simulate` reads them).
fn settings_of(sim: &SimulateParams) -> Result<(Settings, f64, Vec3)> {
    let duration = finite_positive("duration", sim.duration)?;
    if duration > MAX_DURATION {
        return Err(bad(CMD, format!("`simulation.duration` is at most {MAX_DURATION} s")));
    }
    let step = finite_positive("step", sim.step.unwrap_or(1e-3))?;
    let interval = finite_positive("output_interval", sim.output_interval.unwrap_or(duration / 100.0))?;
    let interval = if matches!(sim.integrator, Some(IntegratorParam::Adaptive(_))) { interval } else { interval.max(step) };
    let gravity = match sim.gravity {
        Some(g) if g.iter().all(|c| c.is_finite() && c.abs() < 1e9) => arr(g),
        Some(_) => return Err(bad(CMD, "`simulation.gravity` must be three finite numbers (mm/s²)")),
        None => Vec3::new(0.0, 0.0, -STANDARD_GRAVITY),
    };
    let mut settings = Settings::rk4(duration, step, interval);
    if let Some(IntegratorParam::Adaptive(a)) = &sim.integrator {
        settings.integrator = dyn_::Integrator::Adaptive {
            rel_tol: a.rel_tol.unwrap_or(1e-6),
            abs_tol: a.abs_tol.unwrap_or(1e-6),
            min_step: a.min_step.unwrap_or(1e-9),
            max_step: a.max_step.unwrap_or(interval),
        };
    }
    settings.validate().map_err(|e| bad(CMD, e.to_string()))?;
    Ok((settings, duration, gravity))
}

/// The design with its pending moves applied, as `motion.simulate` sees it.
fn moved_doc(s: &Session) -> Document {
    let mut doc = s.doc.active_assembly().into_owned();
    for occurrence in &mut doc.occurrences {
        if let Some(transform) = s.pending_moves.get(&occurrence.id) {
            occurrence.transform = *transform;
        }
    }
    doc
}

fn v3(v: Vec3) -> [f64; 3] {
    [v.x, v.y, v.z]
}

/// A joint's two frames in the world at the start (the solver's: B's with the mate taken off).
fn joint_frames(doc: &Document, state: &ModelState, j: &joints::Joint) -> Result<(Mat, Mat)> {
    let resolve =
        |o: &JointOrigin| joints::resolve_origin(doc, state, o).map_err(|e| bad(CMD, format!("joint `{}`: its origin is lost ({e})", j.name)));
    let (fa, fb) = (resolve(&j.a)?, resolve(&j.b)?);
    let wa = mat_mul(&joints::occurrence_world(doc, j.a.occurrence), &j.offset_frame_a(fa));
    let unmate = mat_inverse(&joints::flip_of(j)).ok_or_else(|| bad(CMD, format!("joint `{}`: its offset can't be undone", j.name)))?;
    let wb = mat_mul(&mat_mul(&joints::occurrence_world(doc, j.b.occurrence), &fb), &unmate);
    Ok((wa, wb))
}

/// [`faces_of`] a joint's side: for one on a published reference, the faces of the part that the
/// reference comes from.
fn side_faces(doc: &Document, origin: &JointOrigin, side: &str) -> Vec<FaceRef> {
    origin.sourced(doc).map(|origin| faces_of(&origin, side)).unwrap_or_default()
}

/// The faces a joint origin names, as references on `side`.
fn faces_of(origin: &JointOrigin, side: &str) -> Vec<FaceRef> {
    let occurrence = origin.part();
    let face = |name: &Option<String>, role: &str| {
        name.as_ref().map(|f| FaceRef { side: side.to_string(), occurrence, face: f.clone(), role: role.to_string() })
    };
    match &origin.snap {
        Snap::FaceCenter { face: f, .. } => face(f, "face").into_iter().collect(),
        Snap::CircleCenter { face: f, end, .. } => face(f, "face").into_iter().chain(face(end, "end")).collect(),
        Snap::Edge { face: f, .. } => face(f, "edge_face").into_iter().collect(),
        Snap::BetweenFaces { a, b, .. } => {
            [a, b].into_iter().map(|p| FaceRef { side: side.to_string(), occurrence, face: p.face.clone(), role: "face".to_string() }).collect()
        }
        _ => Vec::new(),
    }
}

/// The item `key` names: the one whose id it is, else the only one that bears it as a name (a
/// name some other item's id spells does not hide it, and an id is never read as a name). `Err(n)`:
/// `n` items bear the name, so it names none of them.
fn by_id_or_name<T>(
    items: &[T],
    key: &str,
    id: impl Fn(&T) -> Option<String>,
    name: impl Fn(&T) -> &str,
) -> std::result::Result<Option<usize>, usize> {
    if let Some(i) = items.iter().position(|t| id(t).is_some_and(|v| v == key)) {
        return Ok(Some(i));
    }
    let named: Vec<usize> = items.iter().enumerate().filter(|(_, t)| name(t) == key).map(|(i, _)| i).collect();
    match named.as_slice() {
        [] => Ok(None),
        [one] => Ok(Some(*one)),
        many => Err(many.len()),
    }
}

/// A joint of the design or of a rigid group by id, or by name when no id is it.
fn find_joint<'a>(all: &'a [joints::Joint], key: &str) -> Result<&'a joints::Joint> {
    match by_id_or_name(all, key, |j| Some(j.id.to_string()), |j| &j.name) {
        Ok(Some(i)) => all.get(i).ok_or_else(|| bad(CMD, format!("no joint `{key}`"))),
        Ok(None) => Err(bad(CMD, format!("no joint `{key}`"))),
        Err(n) => Err(bad(CMD, format!("`{key}` names {n} joints: use the id of the one you mean"))),
    }
}

/// An edge of the graph that ties the occurrences of a rigid group together.
struct Edge {
    /// The rigid joint, or `None` for a nesting tie (no joint places a nested occurrence in its parent).
    joint: Option<u64>,
    a: u64,
    b: u64,
}

/// The ties inside the rigid groups, as `assembly.mass_properties` makes the groups: the rigid
/// joints, and a nested occurrence no joint places with the occurrence it sits in.
fn tie_graph(doc: &Document, all: &[joints::Joint]) -> Vec<Edge> {
    let live = || all.iter().filter(|j| !j.suppressed);
    let jointed: BTreeSet<u64> = live().flat_map(|j| [j.a.occurrence, j.b.occurrence]).collect();
    let mut edges: Vec<Edge> = live()
        .filter(|j| j.kind == JointKind::Rigid && j.a.occurrence != j.b.occurrence)
        .map(|j| Edge { joint: Some(j.id), a: j.a.occurrence, b: j.b.occurrence })
        .collect();
    let mut first: BTreeMap<u64, u64> = BTreeMap::new();
    for o in &doc.occurrences {
        first.entry(o.component).or_insert(o.id);
    }
    for o in doc.occurrences.iter().filter(|o| o.parent != 0 && !jointed.contains(&o.id)) {
        if let Some(parent) = first.get(&o.parent) {
            edges.push(Edge { joint: None, a: o.id, b: *parent });
        }
    }
    edges
}

/// The occurrences reached from `start` without crossing edge `skip`.
fn reach(edges: &[Edge], start: u64, skip: usize) -> BTreeSet<u64> {
    let mut seen = BTreeSet::from([start]);
    let mut todo = vec![start];
    while let Some(at) = todo.pop() {
        for (i, e) in edges.iter().enumerate() {
            if i == skip {
                continue;
            }
            let next = if e.a == at {
                e.b
            } else if e.b == at {
                e.a
            } else {
                continue;
            };
            if seen.insert(next) {
                todo.push(next);
            }
        }
    }
    seen
}

/// A part's own frame, constant in the part as the group moves.
struct PartFrame {
    /// World at the start → the part's coordinates.
    inverse: Mat,
    /// The part's axes in the world at the start (columns).
    axes: Mat3,
}

impl PartFrame {
    fn new(world: &Mat) -> Result<PartFrame> {
        let (_, x, y, z) = frame_parts(world);
        let inverse = mat_inverse(world).ok_or_else(|| bad(CMD, "the part's placement can't be undone"))?;
        Ok(PartFrame { inverse, axes: Mat3::from_cols(loads::unit(x), loads::unit(y), loads::unit(z)) })
    }
    /// A world point at the start in the part's coordinates.
    fn point(&self, p0: Vec3) -> Vec3 {
        apply_point(&self.inverse, p0)
    }
    /// A world direction at the start in the part's axes.
    fn direction(&self, v0: Vec3) -> Vec3 {
        self.axes.transpose().mul_vec(v0)
    }
    /// A world vector at one instant in the part's axes.
    fn local(&self, pose: &Pose, v: Vec3) -> Vec3 {
        pose.turn.mul(&self.axes).transpose().mul_vec(v)
    }
}

/// The part's rigid group at one instant.
#[derive(Clone, Copy)]
struct Pose {
    /// Centre of mass of the group (world).
    x: Vec3,
    /// The turn since the start (world axes).
    turn: Mat3,
    omega: Vec3,
    alpha: Vec3,
    /// Acceleration of `x`.
    a: Vec3,
}

impl Pose {
    fn of(placed: &Placed, b: &dyn_::BodyState) -> Pose {
        let now = b.orientation.to_mat3();
        Pose { x: b.position, turn: now.mul(&placed.axes.transpose()), omega: b.angular_velocity, alpha: b.angular_acceleration, a: b.acceleration }
    }
    /// A point of the group, given in the world at the start, now.
    fn world(&self, placed: &Placed, p0: Vec3) -> Vec3 {
        self.x + self.turn.mul_vec(p0 - placed.center)
    }
    fn acceleration_at(&self, p: Vec3) -> Vec3 {
        loads::point_acceleration(self.a, self.omega, self.alpha, p - self.x)
    }
}

/// A body made of some occurrences at the start (world).
fn body_of(mass: &AssemblyMassResult, set: &BTreeSet<u64>) -> Result<Option<MassBody>> {
    let mut parts = Vec::new();
    for o in mass.occurrences.iter().filter(|o| set.contains(&o.occurrence)) {
        let Some(m) = &o.mass else { continue };
        let inertia = m
            .inertia_world_kg_mm2
            .ok_or_else(|| bad(CMD, format!("occurrence `{}` has no inertia (an open mesh): its load case can't be found", o.name)))?;
        parts.push(MassBody { mass: m.mass_kg, center: arr(m.center_of_mass_mm), inertia: Some(inertia) });
    }
    Ok(MassBody::combine(&parts))
}

/// That body at one instant.
fn body_now(b0: &MassBody, placed: &Placed, pose: &Pose) -> Body {
    let inertia = Mat3(b0.inertia.unwrap_or([[0.0; 3]; 3]));
    Body { mass: b0.mass, center: pose.world(placed, b0.center), inertia: pose.turn.mul(&inertia).mul(&pose.turn.transpose()) }
}

/// Whose load a wrench is, and which source it comes from.
#[derive(Clone, Copy, PartialEq)]
enum Source {
    /// Simulated joint (its place among the solver's joints).
    Joint(usize),
    /// A force element of the run (its place among the model's forces).
    Applied(usize),
}

/// A load on the part's rigid group: the occurrence it acts on (`u64::MAX`: not known) and the
/// wrench in the solver's units (mN, mN·mm), world.
struct Load {
    occurrence: u64,
    source: Source,
    wrench: Wrench,
}

/// Who a force element of the run belongs to.
#[derive(Clone, Copy)]
enum Owner {
    Unknown,
    /// A motor or a joint spring: it acts on a joint.
    Joint,
    Load(u64),
    Spring(u64, u64),
}

struct JointInfo {
    id: u64,
    name: String,
    kind: JointKind,
    a: u64,
    b: u64,
}

/// What a sample's loads are worked out from.
struct Setup<'a> {
    model: &'a Model,
    gravity: Vec3,
    /// The part's group as a body of the model.
    body: usize,
    placed: Placed,
    infos: Vec<JointInfo>,
    owners: Vec<Owner>,
}

/// A solver joint's coordinate: an angle about A's z, or a distance along one of A's axes.
#[derive(Clone, Copy)]
enum Axis {
    Angle,
    Along(usize),
}

fn axis_of(kind: dyn_::JointKind, dof: usize) -> Option<Axis> {
    use dyn_::JointKind as K;
    match (kind, dof) {
        (K::Revolute | K::Cylindrical, 0) | (K::Planar, 2) => Some(Axis::Angle),
        (K::Slider, 0) | (K::Cylindrical, 1) => Some(Axis::Along(2)),
        (K::Planar, d @ (0 | 1)) => Some(Axis::Along(d)),
        _ => None,
    }
}

fn body_state(smp: &dyn_::Sample, body: Option<usize>) -> Option<&dyn_::BodyState> {
    body.and_then(|i| smp.bodies.get(i))
}

/// A body point (in the body's coordinates) or a ground point, in the world.
fn world_point(smp: &dyn_::Sample, body: Option<usize>, local: Vec3) -> Vec3 {
    match body_state(smp, body) {
        Some(b) => b.position + b.orientation.to_mat3().mul_vec(local),
        None => local,
    }
}

/// That point's velocity.
fn world_velocity(smp: &dyn_::Sample, body: Option<usize>, local: Vec3) -> Vec3 {
    match body_state(smp, body) {
        Some(b) => loads::point_velocity(b.velocity, b.angular_velocity, b.orientation.to_mat3().mul_vec(local)),
        None => Vec3::ZERO,
    }
}

/// A joint frame's axes in the world (the solver's reading of its `z` and `x`).
fn marker_axes(smp: &dyn_::Sample, m: &dyn_::Marker) -> Option<[Vec3; 3]> {
    let [x, y, z] = loads::orthonormal(m.z, m.x)?;
    let turn = body_state(smp, m.body).map_or(Mat3::IDENTITY, |b| b.orientation.to_mat3());
    Some([turn.mul_vec(x), turn.mul_vec(y), turn.mul_vec(z)])
}

/// What motors, joint springs and drives apply along joint values at a sample: (joint, value, effort),
/// in mN·mm for an angle and mN for a distance.
fn efforts(set: &Setup, smp: &dyn_::Sample) -> Vec<(usize, usize, f64)> {
    let mut out = Vec::new();
    for f in &set.model.forces {
        match f {
            Force::Motor { at, effort } => out.push((at.joint, at.dof, effort.eval(smp.time).0)),
            Force::JointSpring { at, stiffness, damping, rest } => {
                let Some(j) = smp.joints.get(at.joint) else { continue };
                let (Some(value), Some(rate)) = (j.values.get(at.dof), j.rates.get(at.dof)) else { continue };
                out.push((at.joint, at.dof, -stiffness * (value - rest) - damping * rate));
            }
            // What an end-stop or a damper holds is not reported (the run warns, see `run`).
            Force::Spring { .. } | Force::Load { .. } | Force::EndStop { .. } => {}
        }
    }
    for (k, d) in set.model.drives.iter().enumerate() {
        if let Some(q) = smp.drives.get(k) {
            out.push((d.at.joint, d.at.dof, *q));
        }
    }
    out
}

/// Every load on the part's rigid group at a sample (mN, mN·mm, world).
fn group_loads(set: &Setup, smp: &dyn_::Sample) -> Vec<Load> {
    let mut out = Vec::new();
    let body = Some(set.body);
    let applied = efforts(set, smp);
    // Joints: the constraint wrench (what the joint puts on B, and the opposite on A) ...
    for (slot, (info, j)) in set.infos.iter().zip(&set.model.joints).enumerate() {
        let (a_in, b_in) = (j.a.body == body, j.b.body == body);
        if !(a_in || b_in) {
            continue;
        }
        let Some(result) = smp.joints.get(slot) else { continue };
        let (pa, pb) = (world_point(smp, j.a.body, j.a.origin), world_point(smp, j.b.body, j.b.origin));
        let on_b = Wrench::new(pb, result.force, result.torque);
        if b_in {
            out.push(Load { occurrence: info.b, source: Source::Joint(slot), wrench: on_b });
        }
        if a_in {
            out.push(Load { occurrence: info.a, source: Source::Joint(slot), wrench: on_b.negated() });
        }
        // ... and what is applied along its values: Q on B's side, −Q on A's, along the joint's axis.
        let axes = marker_axes(smp, &j.a);
        for (_, dof, q) in applied.iter().filter(|(joint, _, _)| *joint == slot) {
            let q = *q;
            let dof = *dof;
            let (Some(axis), Some([ax, ay, az])) = (axis_of(j.kind, dof), axes) else { continue };
            let (on_b, on_a) = match axis {
                Axis::Angle => (Wrench::new(pb, Vec3::ZERO, az * q), Wrench::new(pa, Vec3::ZERO, az * -q)),
                Axis::Along(k) => {
                    let u = [ax, ay, az].get(k).copied().unwrap_or(az);
                    (Wrench::force_at(pb, u * q), Wrench::force_at(pb, u * -q).at(pa))
                }
            };
            if b_in {
                out.push(Load { occurrence: info.b, source: Source::Joint(slot), wrench: on_b });
            }
            if a_in {
                out.push(Load { occurrence: info.a, source: Source::Joint(slot), wrench: on_a });
            }
        }
    }
    // Springs and loads of the run.
    for (i, f) in set.model.forces.iter().enumerate() {
        let owner = set.owners.get(i).copied().unwrap_or(Owner::Unknown);
        match *f {
            Force::Load { body: b, point, force, torque } if b == set.body => {
                let occurrence = if let Owner::Load(o) = owner { o } else { u64::MAX };
                out.push(Load { occurrence, source: Source::Applied(i), wrench: Wrench::new(world_point(smp, Some(b), point), force, torque) });
            }
            Force::Spring { a, b, stiffness, damping, free_length, preload } => {
                let (pa, pb) = (world_point(smp, a.body, a.point), world_point(smp, b.body, b.point));
                let Some((n, len, rate)) = loads::spring_line(pa, pb, world_velocity(smp, a.body, a.point), world_velocity(smp, b.body, b.point))
                else {
                    continue;
                };
                let tension = stiffness * (len - free_length) + damping * rate + preload;
                let (oa, ob) = if let Owner::Spring(x, y) = owner { (x, y) } else { (u64::MAX, u64::MAX) };
                if a.body == body {
                    out.push(Load { occurrence: oa, source: Source::Applied(i), wrench: Wrench::force_at(pa, n * tension) });
                }
                if b.body == body {
                    out.push(Load { occurrence: ob, source: Source::Applied(i), wrench: Wrench::force_at(pb, n * -tension) });
                }
            }
            _ => {}
        }
    }
    out
}

/// Where an interface's wrench comes from.
enum Origin {
    /// A solved joint of the part (its place among the model's joints).
    Moving(usize),
    /// A rigid joint, cut: the occurrences of the far side and their body at the start.
    Cut { far: BTreeSet<u64>, body: Option<MassBody> },
    /// A spring or load of the run (its place among the model's forces).
    Applied(usize),
}

/// An interface to report, before any instant is worked out.
struct Planned {
    name: String,
    kind: InterfaceKind,
    joint: Option<u64>,
    joint_kind: Option<String>,
    other: Option<u64>,
    /// The frame in the world at the start.
    frame: Mat,
    faces: Vec<FaceRef>,
    origin: Origin,
}

fn kind_name(kind: JointKind) -> String {
    format!("{kind:?}").to_lowercase()
}

/// Where the force elements of a run belong: by position in `forces`, as the model lists them.
fn owners_of(s: &Session, forces: Option<&Vec<ForceParam>>, count: usize) -> Result<Vec<Owner>> {
    let occurrence = |name: &str| occurrence_id(s, Some(&Value::String(name.to_string())), CMD);
    let mut owners = Vec::with_capacity(count);
    for f in forces.into_iter().flatten() {
        owners.push(match f {
            ForceParam::Load { occurrence: o, .. } => Owner::Load(occurrence(&o.0)?),
            ForceParam::Spring { a, b, .. } => Owner::Spring(occurrence(&a.occurrence.0)?, occurrence(&b.occurrence.0)?),
            ForceParam::Motor { .. } | ForceParam::JointSpring { .. } => Owner::Joint,
        });
    }
    owners.resize(count, Owner::Joint);
    Ok(owners)
}

/// The numbers of one bolt group, ready for the instants.
struct Bolts {
    name: String,
    /// The interface it is on (its place among the planned ones).
    interface: usize,
    /// (x, y) in the interface frame, mm.
    plane: Vec<[f64; 2]>,
    /// Positions in the part's coordinates.
    positions: Vec<Vec3>,
}

fn run(s: &mut Session, p: &Value) -> Result<Value> {
    let params: LoadCaseParams = serde_json::from_value(p.clone()).map_err(|e| bad(CMD, e.to_string()))?;
    let sim = &params.simulation;
    for (given, key) in [
        (sim.output_path.is_some(), "output_path"),
        (sim.summary_only.is_some(), "summary_only"),
        (sim.include_reactions.is_some(), "include_reactions"),
    ] {
        if given {
            return Err(bad(CMD, format!("`simulation.{key}` is not accepted here: a load case has its own `output_path` and results")));
        }
    }
    let (settings, duration, gravity) = settings_of(sim)?;
    // A file the load case is also written to, checked before the run is spent.
    let output = match params.output_path.as_deref() {
        None => None,
        Some(path) if path.trim().is_empty() || path.len() >= 4096 => return Err(bad(CMD, "`output_path` must be a file path")),
        Some(path) => {
            solidcraft_io::vfs::check(path).map_err(|e| EngineError::Other(e.to_string()))?;
            let format = params.format.unwrap_or(if path.to_lowercase().ends_with(".csv") { ExportFormat::Csv } else { ExportFormat::Json });
            Some((path.to_string(), format))
        }
    };
    if output.is_none() && params.format.is_some() {
        return Err(bad(CMD, "`format` is for `output_path`: give a file to write"));
    }
    let target = occurrence_id(s, Some(&Value::String(params.occurrence.0.clone())), CMD)?;

    // The design as the simulation sees it.
    let doc = moved_doc(s);
    let state = s.model.state();
    let mass = assembly(&doc, &state, false)?;
    let (mut model, map) = model_of(s, gravity).map_err(rebrand)?;
    let run_inputs = inputs::apply(s, sim, &map, duration, &mut model).map_err(rebrand)?;
    // The compliant end-stops and dampers of the run, as motion.simulate puts them (#24243).
    let run_stops = super::limits::apply(s, sim, &map, &mut model).map_err(rebrand)?;
    let group = *map.group_of.get(&target).ok_or_else(|| bad(CMD, format!("occurrence `{}` is not part of the simulation", params.occurrence.0)))?;
    let placed = *map
        .bodies
        .get(&group)
        .ok_or_else(|| bad(CMD, format!("occurrence `{}` does not move: it is grounded or tied to the ground", params.occurrence.0)))?;
    let members: BTreeSet<u64> = mass.groups.get(group).map(|g| g.occurrences.iter().copied().collect()).unwrap_or_default();
    let own = mass
        .occurrences
        .iter()
        .find(|o| o.occurrence == target)
        .ok_or_else(|| bad(CMD, format!("occurrence `{}` has no mass properties", params.occurrence.0)))?;
    let mut warnings = map.warnings.clone();
    warnings.extend(run_inputs.warnings.iter().cloned());
    warnings.extend(run_stops.warnings.iter().cloned());

    let part_world = joints::occurrence_world(&doc, target);
    let part = PartFrame::new(&part_world)?;
    let part_body0 = body_of(&mass, &BTreeSet::from([target]))?;

    // The joints of the solve, by place.
    let infos: Vec<JointInfo> = map
        .joints
        .iter()
        .map(|(id, kind)| {
            let j = doc.assembly.joints.iter().find(|j| j.id == *id);
            JointInfo {
                id: *id,
                name: j.map(|j| j.name.clone()).unwrap_or_default(),
                kind: *kind,
                a: j.map_or(0, |j| j.a.occurrence),
                b: j.map_or(0, |j| j.b.occurrence),
            }
        })
        .collect();
    let owners = owners_of(s, sim.forces.as_ref(), model.forces.len())?;
    let all = doc.joints_with_rigid_groups();
    let all: &[joints::Joint] = &all;

    // The interfaces.
    let mut planned: Vec<Planned> = Vec::new();
    for (slot, (info, j)) in infos.iter().zip(&model.joints).enumerate() {
        if j.a.body != Some(placed.index) && j.b.body != Some(placed.index) {
            continue;
        }
        let side = [(info.a, "a"), (info.b, "b")].into_iter().find(|(o, _)| *o == target);
        let Some((_, side)) = side else { continue };
        let Some(joint) = doc.assembly.joints.iter().find(|j| j.id == info.id) else { continue };
        let (wa, wb) = joint_frames(&doc, &state, joint)?;
        let (near, far, frame, other) = if side == "a" { (&joint.a, &joint.b, wa, info.b) } else { (&joint.b, &joint.a, wb, info.a) };
        let mut faces = side_faces(&doc, near, "near");
        faces.extend(side_faces(&doc, far, "far"));
        planned.push(Planned {
            name: info.name.clone(),
            kind: InterfaceKind::MovingJoint,
            joint: Some(info.id),
            joint_kind: Some(kind_name(info.kind)),
            other: Some(other),
            frame,
            faces,
            origin: Origin::Moving(slot),
        });
    }
    let edges = tie_graph(&doc, all);
    let mut complete = true;
    let wanted: Vec<u64> = match &params.rigid_joints {
        Some(list) => {
            let mut ids = Vec::new();
            for key in list {
                let j = find_joint(all, &key.0)?;
                if j.suppressed || j.kind != JointKind::Rigid || !members.contains(&j.a.occurrence) || !members.contains(&j.b.occurrence) {
                    return Err(bad(CMD, format!("joint `{}` is not a rigid joint inside the rigid group of `{}`", key.0, params.occurrence.0)));
                }
                if j.a.occurrence != target && j.b.occurrence != target {
                    return Err(bad(
                        CMD,
                        format!("joint `{}` does not touch `{}`: name a rigid joint that ties the part to its neighbour", key.0, params.occurrence.0),
                    ));
                }
                if !ids.contains(&j.id) {
                    ids.push(j.id);
                }
            }
            // A joint left out is an interface the part has and the result does not show.
            complete = edges.iter().filter_map(|e| e.joint.filter(|_| e.a == target || e.b == target)).all(|id| ids.contains(&id));
            ids
        }
        None => edges.iter().filter(|e| e.a == target || e.b == target).filter_map(|e| e.joint).collect(),
    };
    if edges.iter().any(|e| e.joint.is_none() && (e.a == target || e.b == target)) {
        warnings.push(format!("`{}` is tied to its rigid group by nesting, not a joint: that interface is not reported", params.occurrence.0));
        complete = false;
    }
    for id in wanted {
        let Some(joint) = all.iter().find(|j| j.id == id) else { continue };
        let Some(cut) = edges.iter().position(|e| e.joint == Some(id)) else { continue };
        let near_end = if reach(&edges, joint.a.occurrence, cut).contains(&target) { joint.a.occurrence } else { joint.b.occurrence };
        let far_end = if near_end == joint.a.occurrence { joint.b.occurrence } else { joint.a.occurrence };
        let near_side = reach(&edges, near_end, cut);
        if near_side.contains(&far_end) {
            warnings.push(format!(
                "rigid joint `{}` lies on a closed loop of rigid joints: its load is statically indeterminate and is left out",
                joint.name
            ));
            complete = false;
            continue;
        }
        let far: BTreeSet<u64> = reach(&edges, far_end, cut).into_iter().filter(|o| members.contains(o)).collect();
        if far.contains(&target) {
            warnings.push(format!("rigid joint `{}`: the part is on both of its sides, so it is left out", joint.name));
            complete = false;
            continue;
        }
        let (wa, wb) = joint_frames(&doc, &state, joint)?;
        let (near_origin, far_origin) = if near_end == joint.a.occurrence { (&joint.a, &joint.b) } else { (&joint.b, &joint.a) };
        let mut faces = side_faces(&doc, near_origin, "near");
        faces.extend(side_faces(&doc, far_origin, "far"));
        let body = body_of(&mass, &far)?;
        planned.push(Planned {
            name: joint.name.clone(),
            kind: InterfaceKind::RigidCut,
            joint: Some(joint.id),
            joint_kind: Some(kind_name(joint.kind)),
            other: Some(far_end),
            frame: if near_end == joint.a.occurrence { wa } else { wb },
            faces,
            origin: Origin::Cut { far, body },
        });
    }
    for (i, f) in model.forces.iter().enumerate() {
        let (label, owner_end, point) = match (f, owners.get(i).copied().unwrap_or(Owner::Unknown)) {
            (Force::Load { body, point, .. }, Owner::Load(o)) if *body == placed.index => (format!("load {i}"), o, *point),
            (Force::Spring { a, b, .. }, Owner::Spring(oa, ob)) => {
                let (on_a, on_b) = (a.body == Some(placed.index) && oa == target, b.body == Some(placed.index) && ob == target);
                if on_a && on_b {
                    // Both ends on the part: the spring is internal to it and cancels.
                    continue;
                }
                if on_a {
                    (format!("spring {i}"), oa, a.point)
                } else if on_b {
                    (format!("spring {i}"), ob, b.point)
                } else {
                    continue;
                }
            }
            _ => continue,
        };
        if owner_end != target {
            continue;
        }
        // The part's axes, at the load's point.
        let mut frame = part_world;
        let at = placed.center + placed.axes.mul_vec(point);
        frame[3] = [at.x, at.y, at.z, 1.0];
        planned.push(Planned {
            name: label,
            kind: InterfaceKind::AppliedLoad,
            joint: None,
            joint_kind: None,
            other: None,
            frame,
            faces: Vec::new(),
            origin: Origin::Applied(i),
        });
    }
    // The model lists the run's forces in the order they were asked for, then joint dampers.
    let aligned = model.forces.iter().zip(&owners).all(|(f, o)| {
        matches!(
            (f, o),
            (Force::Load { .. }, Owner::Load(_))
                | (Force::Spring { .. }, Owner::Spring(..))
                | (Force::Motor { .. } | Force::JointSpring { .. } | Force::EndStop { .. }, Owner::Joint)
        )
    });
    if !aligned {
        warnings.push("the run's force elements could not be matched to its `forces`: loads and springs are not attributed to parts".to_string());
    }

    // The bolt groups.
    let mut bolts: Vec<Bolts> = Vec::new();
    for (n, group_param) in params.bolts.iter().flatten().enumerate() {
        bolts.push(plan_bolts(s, &doc, &part, &planned, group_param, n, &mut warnings)?);
    }
    if bolts.iter().map(|b| b.plane.len()).sum::<usize>() > MAX_BOLTS {
        return Err(bad(CMD, format!("at most {MAX_BOLTS} bolts in all")));
    }

    let instants = (settings.duration / settings.output_interval).ceil() + 1.0;
    let per_instant = planned.len() * 7 + 25 + bolts.iter().map(|b| b.plane.len() * 4).sum::<usize>();
    if !(instants * per_instant as f64 <= MAX_OUTPUT as f64) {
        return Err(bad(CMD, format!("the load case would hold more than {MAX_OUTPUT} numbers: take a longer output_interval")));
    }

    let (traj, torn) = inputs::solve(&model, &settings, &map, &run_inputs, sim.require_closure).map_err(rebrand)?;
    // A diagnostic replay may keep the samples, but a CSV cannot carry the
    // warning or the incomplete balance flag that must accompany them.
    if let Some(message) = &torn
        && matches!(output, Some((_, ExportFormat::Csv)))
    {
        return Err(bad(CMD, format!("cannot export a separated mechanism as CSV: {message}")));
    }
    // A stop at a joint limit (#9719), a compliant end-stop or a damper (#24243) that acted in the
    // run holds loads the interfaces leave out.
    let stopped = !traj.impacts.is_empty() || traj.samples.iter().any(|smp| smp.joints.iter().any(|j| j.at_stop.contains(&true)));
    if stopped {
        warnings.push(
            "joint values met the stops of their limits (or end-stops or dampers) in the run: what a stop holds is not in the interfaces, so the interface loads may be incomplete at the instants a value sits at one"
                .to_string(),
        );
    }
    let complete = complete && !stopped && torn.is_none();
    warnings.extend(torn);
    let setup = Setup { model: &model, gravity, body: placed.index, placed, infos, owners };
    let result = load_case(&setup, &traj, &planned, &bolts, &part, &mass, (target, own.name.clone(), group), part_body0, (complete, &mut warnings))?;
    warnings.extend(inputs::limit_warnings(&map, &run_inputs, &traj.samples));
    let mut result = LoadCaseResult {
        steps: traj.stats.steps,
        max_constraint_error: traj.stats.max_constraint_error,
        warnings,
        param_warnings: Vec::new(),
        ..result
    };
    if let Some((path, format)) = output {
        let text = match format {
            ExportFormat::Json => serde_json::to_string_pretty(&result).map_err(|e| EngineError::Other(e.to_string()))?,
            ExportFormat::Csv => export::csv(&result),
        };
        solidcraft_io::write_atomic(Path::new(&path), text.as_bytes(), false).map_err(|e| EngineError::Other(format!("{path}: {e}")))?;
        result.output_path = Some(path);
    }
    if params.include_samples != Some(true) {
        for i in &mut result.interfaces {
            i.samples.clear();
        }
        result.inertial.samples.clear();
        for g in &mut result.bolt_groups {
            for b in &mut g.bolts {
                b.samples.clear();
            }
        }
    }
    serde_json::to_value(result).map_err(|e| EngineError::Other(e.to_string()))
}

/// Where a bolt group's bolts are, in its interface's plane.
fn plan_bolts(
    s: &Session,
    doc: &Document,
    part: &PartFrame,
    planned: &[Planned],
    group: &BoltGroupParam,
    n: usize,
    warnings: &mut Vec<String>,
) -> Result<Bolts> {
    let key = &group.interface.0;
    let missing = || bad(CMD, format!("bolts: `{key}` is not an interface of the result (a joint of the part)"));
    let index = match by_id_or_name(planned, key, |p| p.joint.map(|j| j.to_string()), |p| &p.name) {
        Ok(Some(i)) => i,
        Ok(None) => return Err(missing()),
        Err(n) => return Err(bad(CMD, format!("bolts: `{key}` names {n} interfaces of the result: use the id of the joint you mean"))),
    };
    let iface = planned.get(index).ok_or_else(missing)?;
    let name = group.name.clone().unwrap_or_else(|| format!("bolts {n}"));
    let tolerance = group.seat_tolerance.unwrap_or(SEAT_TOLERANCE);
    if !(tolerance.is_finite() && tolerance >= 0.0) {
        return Err(bad(CMD, "`seat_tolerance` must be a distance in mm"));
    }
    let (origin, x, y, z) = frame_parts(&iface.frame);
    let axes = [loads::unit(x), loads::unit(y), loads::unit(z)];
    let [x, y, _] = axes;
    let mut points: Vec<(Vec3, String)> = group.positions.iter().flatten().map(|p| (arr(*p), "a position".to_string())).collect();
    for o in group.occurrences.iter().flatten() {
        let id = occurrence_id(s, Some(&Value::String(o.0.clone())), CMD)?;
        let (at, _, _, _) = frame_parts(&joints::occurrence_world(doc, id));
        points.push((at, format!("bolt `{}`", o.0)));
    }
    if points.is_empty() {
        return Err(bad(CMD, format!("bolt group `{name}` has no bolt: give `positions` or `occurrences`")));
    }
    let mut plane = Vec::new();
    let mut positions = Vec::new();
    for (p, what) in &points {
        if !p.is_finite() {
            return Err(bad(CMD, format!("bolt group `{name}`: {what} is not a finite point")));
        }
        let rel = *p - origin;
        let [px, py, off] = loads::components(rel, axes);
        if off.abs() > tolerance {
            warnings.push(format!(
                "bolt group `{name}`: {what} is {:.3} mm from the interface plane (more than {tolerance} mm): it is projected onto it",
                off.abs()
            ));
        }
        plane.push([px, py]);
        positions.push(part.point(origin + x * px + y * py));
    }
    Ok(Bolts { name, interface: index, plane, positions })
}

/// The instants: every interface's wrench, the inertial loads and the bolts, from the trajectory.
#[allow(clippy::too_many_arguments)]
fn load_case(
    set: &Setup,
    traj: &dyn_::Trajectory,
    planned: &[Planned],
    bolts: &[Bolts],
    part: &PartFrame,
    mass: &AssemblyMassResult,
    (target, name, group): (u64, String, usize),
    own: Option<MassBody>,
    (complete, warnings): (bool, &mut Vec<String>),
) -> Result<LoadCaseResult> {
    let placed = &set.placed;
    let finite = |what: &str, v: Vec3| {
        if v.is_finite() { Ok(v) } else { Err(bad(CMD, format!("the simulation returned a {what} that is not a number"))) }
    };
    let body_mass = set.model.bodies.get(set.body).map_or(0.0, |b| b.mass);
    let body_inertia = set.model.bodies.get(set.body).map_or(Mat3::ZERO, |b| b.inertia);
    let mut series: Vec<Vec<WrenchSample>> = planned.iter().map(|_| Vec::with_capacity(traj.samples.len())).collect();
    let mut inertial: Vec<InertialSample> = Vec::with_capacity(traj.samples.len());
    let mut bolt_series: Vec<Vec<Vec<BoltSample>>> = bolts.iter().map(|b| b.plane.iter().map(|_| Vec::new()).collect()).collect();
    let mut balance = Balance { complete, max_force_residual: 0.0, max_moment_residual: 0.0 };
    let (mut group_force, mut group_moment) = (0.0_f64, 0.0_f64);
    let mut bending_carried = vec![true; bolts.len()];
    let mut torsion_carried = vec![true; bolts.len()];
    let own_mass = own.map_or(0.0, |b| b.mass);
    let frames: Vec<InterfaceFrame> = planned
        .iter()
        .map(|p| {
            let (o, x, y, z) = frame_parts(&p.frame);
            InterfaceFrame {
                origin: v3(part.point(o)),
                x: v3(loads::unit(part.direction(x))),
                y: v3(loads::unit(part.direction(y))),
                z: v3(loads::unit(part.direction(z))),
            }
        })
        .collect();
    for smp in &traj.samples {
        let Some(b) = smp.bodies.get(set.body) else { return Err(bad(CMD, "the simulation returned no state for the part's body")) };
        let pose = Pose::of(placed, b);
        let on_group = group_loads(set, smp);
        let t = smp.time;
        // The group as a free body: what the loads on it must add up to.
        {
            // The solver's inertia is in the body's own axes: turn it by the body's orientation.
            let rot = b.orientation.to_mat3();
            let body = Body { mass: body_mass, center: pose.x, inertia: rot.mul(&body_inertia).mul(&rot.transpose()) };
            let motion = Motion { acceleration: pose.a, omega: pose.omega, alpha: pose.alpha };
            let all: Vec<Wrench> = on_group.iter().map(|l| l.wrench).collect();
            let resid = loads::cut_wrench(&body, &motion, set.gravity, &all);
            let scale_f = (body_mass * pose.a.len()).max(body_mass * set.gravity.len()).max(all.iter().map(|w| w.force.len()).sum::<f64>());
            let scale_m = body.inertia.mul_vec(pose.alpha).len().max(all.iter().map(|w| w.at(pose.x).moment.len()).sum::<f64>());
            group_force = group_force.max(resid.force.len() / (GROUP_TOLERANCE * scale_f + 1e-9));
            group_moment = group_moment.max(resid.moment.len() / (GROUP_TOLERANCE * scale_m + 1e-9));
        }
        for (k, p) in planned.iter().enumerate() {
            let point0 = frame_parts(&p.frame).0;
            let point = pose.world(placed, point0);
            let on_part = match &p.origin {
                Origin::Moving(slot) => sum_at(on_group.iter().filter(|l| l.source == Source::Joint(*slot) && l.occurrence == target), point),
                Origin::Applied(i) => sum_at(on_group.iter().filter(|l| l.source == Source::Applied(*i) && l.occurrence == target), point),
                Origin::Cut { far, body } => {
                    let others: Vec<Wrench> = on_group.iter().filter(|l| far.contains(&l.occurrence)).map(|l| l.wrench).collect();
                    let (far_body, motion) = match body {
                        Some(b0) => {
                            let now = body_now(b0, placed, &pose);
                            let motion = Motion { acceleration: pose.acceleration_at(now.center), omega: pose.omega, alpha: pose.alpha };
                            (now, motion)
                        }
                        None => (
                            Body { mass: 0.0, center: point, inertia: Mat3::ZERO },
                            Motion { acceleration: Vec3::ZERO, omega: pose.omega, alpha: Vec3::ZERO },
                        ),
                    };
                    // What the rest puts on the far side, and the opposite of it on the part.
                    loads::cut_wrench(&far_body, &motion, set.gravity, &others).at(point).negated()
                }
            };
            let force = finite("force", on_part.force)?;
            let moment = finite("moment", on_part.moment)?;
            series[k].push(WrenchSample {
                time: t,
                force: v3(part.local(&pose, force * N_PER_SOLVER)),
                moment: v3(part.local(&pose, moment * NM_PER_SOLVER)),
            });
        }
        // Weight and inertial loads of the part.
        let (center_now, inertia_now) = match &own {
            Some(b0) => {
                let now = body_now(b0, placed, &pose);
                (now.center, now.inertia)
            }
            None => (pose.x, Mat3::ZERO),
        };
        let a = pose.acceleration_at(center_now);
        let spin = loads::euler_moment(&inertia_now, pose.omega, pose.alpha);
        let local = |v: Vec3| v3(part.local(&pose, v));
        let weight = set.gravity * (own_mass * N_PER_SOLVER);
        let inertial_force = a * (-own_mass * N_PER_SOLVER);
        let inertial_moment = spin * -NM_PER_SOLVER;
        inertial.push(InertialSample {
            time: t,
            gravity: local(set.gravity),
            acceleration: local(a),
            angular_velocity: local(pose.omega),
            angular_acceleration: local(pose.alpha),
            weight: local(weight),
            inertial_force: local(inertial_force),
            inertial_moment: local(inertial_moment),
        });
        // The interfaces' wrenches about the part's centre of mass add to the weight and inertial loads.
        let center_local = part.point(own.map_or(placed.center, |b| b.center));
        let (mut f_sum, mut m_sum) = (Vec3::ZERO, Vec3::ZERO);
        for (k, frame) in frames.iter().enumerate() {
            let Some(w) = series.get(k).and_then(|s| s.last()) else { continue };
            let (f, m) = (arr(w.force), arr(w.moment));
            let arm = (arr(frame.origin) - center_local) * 1e-3;
            f_sum += f;
            // The interface's moment moved to the centre of mass.
            m_sum += Wrench::new(arm, f, m).at(Vec3::ZERO).moment;
        }
        let weight_n = arr(local(weight));
        let f_resid = f_sum + weight_n + arr(local(inertial_force));
        let m_resid = m_sum + arr(local(inertial_moment));
        balance.max_force_residual = balance.max_force_residual.max(f_resid.len());
        balance.max_moment_residual = balance.max_moment_residual.max(m_resid.len());
        // Bolts.
        for (g, bg) in bolts.iter().enumerate() {
            let (Some(w), Some(frame)) = (series.get(bg.interface).and_then(|s| s.last()), frames.get(bg.interface)) else { continue };
            let axes = [arr(frame.x), arr(frame.y), arr(frame.z)];
            let force = loads::components(arr(w.force), axes);
            let moment = loads::components(arr(w.moment), axes).map(|c| c * NMM_PER_NM);
            let split = loads::distribute(&bg.plane, force, moment);
            bending_carried[g] &= split.bending_carried;
            torsion_carried[g] &= split.torsion_carried;
            for (i, (axial, shear)) in split.axial.iter().zip(&split.shear).enumerate() {
                if let Some(list) = bolt_series.get_mut(g).and_then(|b| b.get_mut(i)) {
                    list.push(BoltSample { time: t, axial: *axial, shear: *shear });
                }
            }
        }
    }
    if group_force > 1.0 || group_moment > 1.0 {
        warnings.push(
            "the loads on the part's rigid group do not add up to its motion (a motion link's constraint loads are not reported): the cuts may be off by what the links carry"
                .to_string(),
        );
        balance.complete = false;
    }
    let mut interfaces = Vec::with_capacity(planned.len());
    for ((p, samples), frame) in planned.iter().zip(series).zip(&frames) {
        let (Some(peaks), Some(envelope)) = (math::peaks(&samples), math::envelope(&samples)) else {
            return Err(bad(CMD, "the simulation returned no instants"));
        };
        interfaces.push(Interface {
            name: p.name.clone(),
            kind: p.kind,
            joint: p.joint,
            joint_kind: p.joint_kind.clone(),
            other_occurrence: p.other,
            frame: *frame,
            faces: p.faces.clone(),
            peaks,
            envelope,
            samples,
        });
    }
    let bolt_groups = bolts
        .iter()
        .zip(bolt_series)
        .enumerate()
        .map(|(g, (bg, per_bolt))| {
            bolt_group(bg, per_bolt, planned.get(bg.interface).map(|p| p.name.clone()).unwrap_or_default(), bending_carried[g], torsion_carried[g])
        })
        .collect();
    let peak_of = |values: &mut dyn Iterator<Item = (f64, f64)>| {
        let mut best = (0.0_f64, 0.0_f64);
        for (t, v) in values {
            if v > best.1 {
                best = (t, v);
            }
        }
        best
    };
    let first_time = traj.samples.first().map_or(0.0, |s| s.time);
    let size = |v: [f64; 3]| arr(v).len();
    let (t_acc, max_acc) = peak_of(&mut inertial.iter().map(|s| (s.time, size(s.acceleration))));
    let (t_w, max_w) = peak_of(&mut inertial.iter().map(|s| (s.time, size(s.angular_velocity))));
    let (t_alpha, max_alpha) = peak_of(&mut inertial.iter().map(|s| (s.time, size(s.angular_acceleration))));
    let (t_f, max_f) = peak_of(&mut inertial.iter().map(|s| (s.time, size(s.inertial_force))));
    let at = |t: f64, v: f64| if v > 0.0 { t } else { first_time };
    let own_world = own.map(|b| (b.center, b.inertia));
    let (com0, inertia0) = own_world.unwrap_or((placed.center, None));
    let inertia_local = {
        let basis = part.axes;
        basis.transpose().mul(&Mat3(inertia0.unwrap_or([[0.0; 3]; 3]))).mul(&basis).0
    };
    let occurrence_mass = mass.occurrences.iter().find(|o| o.occurrence == target).and_then(|o| o.mass);
    Ok(LoadCaseResult {
        occurrence: target,
        name,
        group,
        mass_kg: occurrence_mass.map_or(0.0, |m| m.mass_kg),
        center_of_mass: v3(part.point(com0)),
        inertia_kg_mm2: inertia_local,
        gravity: v3(set.gravity),
        instants: traj.samples.len(),
        interfaces,
        inertial: InertialLoads {
            weight_n: set.gravity.len() * own_mass * N_PER_SOLVER,
            max_acceleration: max_acc,
            time_of_max_acceleration: at(t_acc, max_acc),
            max_angular_velocity: max_w,
            time_of_max_angular_velocity: at(t_w, max_w),
            max_angular_acceleration: max_alpha,
            time_of_max_angular_acceleration: at(t_alpha, max_alpha),
            max_inertial_force: max_f,
            time_of_max_inertial_force: at(t_f, max_f),
            samples: inertial,
        },
        bolt_groups,
        balance,
        steps: 0,
        max_constraint_error: 0.0,
        warnings: Vec::new(),
        param_warnings: Vec::new(),
        output_path: None,
    })
}

/// The sum of loads' wrenches, referred to a point.
fn sum_at<'a>(of: impl Iterator<Item = &'a Load>, point: Vec3) -> Wrench {
    of.fold(Wrench::new(point, Vec3::ZERO, Vec3::ZERO), |sum, l| sum.plus(l.wrench))
}

/// One bolt group's summary from every bolt's instants.
fn bolt_group(bg: &Bolts, per_bolt: Vec<Vec<BoltSample>>, interface: String, bending_carried: bool, torsion_carried: bool) -> BoltGroupResult {
    let n = bg.positions.len().max(1) as f64;
    let sum = bg.positions.iter().fold(Vec3::ZERO, |acc, p| acc + *p);
    let bolts = per_bolt
        .into_iter()
        .enumerate()
        .map(|(index, samples)| {
            let axial = math::range(samples.iter().map(|s| (s.time, s.axial))).unwrap_or(ComponentRange {
                min: 0.0,
                max: 0.0,
                time_of_min: 0.0,
                time_of_max: 0.0,
            });
            let shear = math::range(samples.iter().map(|s| (s.time, loads::shear_size(s.shear)))).unwrap_or(axial);
            BoltLoad {
                index,
                position: bg.positions.get(index).map_or([0.0; 3], |p| v3(*p)),
                in_plane: bg.plane.get(index).copied().unwrap_or([0.0; 2]),
                min_axial: axial.min,
                time_of_min_axial: axial.time_of_min,
                max_axial: axial.max,
                time_of_max_axial: axial.time_of_max,
                max_shear: shear.max,
                time_of_max_shear: shear.time_of_max,
                samples,
            }
        })
        .collect();
    BoltGroupResult { name: bg.name.clone(), interface, centroid: v3(sum * (1.0 / n)), bending_carried, torsion_carried, bolts }
}
