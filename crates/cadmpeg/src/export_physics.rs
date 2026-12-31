//! The design's joints, grounding and masses as CADIR records, for an OpenUSD export that asks
//! for them ([`crate::ExportOptions::physics`]): joints as joint features of the design's root
//! definition (CADIR 11's design layer), mass and rigid bodies as physics records; cadmpeg's writer
//! writes them as `UsdPhysics` joints, rigid bodies and mass.
//!
//! Joints: each joint is written between the two placements it joins, at the first placement of
//! each (the one the design's own joint solver moves). Its two frames are those the solver
//! mates: A's frame with its lateral offset, and B's frame with the mate (turn, offset and flip)
//! taken off, so at the joint's zero the two frames coincide and its values and limits mean what
//! they mean in SolidCraft. A side on the design itself is the world. Rigid, revolute, slider,
//! cylindrical, planar and ball joints have an OpenUSD form; the writer keeps the limits of
//! revolute and slider joints only. A joint of another kind and a suppressed joint are left out,
//! each with a warning. A grounded placement is fixed to the world, in every placement written.
//!
//! Motion links: with [`crate::CouplingForm::Mimic`], each linear link (gears, a rack and pinion,
//! a screw) is a mimic constraint on its follower joint (`PhysxMimicJointAPI`, which Newton and
//! PhysX read), so the coupling stays inside the articulation ([`mimics`]). Between two joints of
//! one kind the mimic is also written as Newton's own (`NewtonMimicAPI`) with MuJoCo's equality
//! parameters (`MjcEqualityJointAPI`), stiff enough that a coupling under load holds in Newton's
//! MuJoCo solver ([`COUPLING_SOLREF`], [`COUPLING_SOLIMP`]). A chain of links is composed down to its
//! farthest written driver, as URDF's `<mimic>` is: a mimic of a mimic is not solved. A follower
//! without limits gets its leader's range through the coupling, widened by
//! [`crate::Simulation::follower_margin`], since PhysX applies a mimic only to a limited joint; a
//! link whose driver has no limits, or whose joints are not in one articulation, is written as a
//! PhysX coupling joint instead, with a warning.
//! With [`crate::CouplingForm::Joint`], the default, a gear link between two revolute joints and a
//! rack-and-pinion link between a revolute joint and a slider become PhysX gear and
//! rack-and-pinion joints beside the articulation ([`coupling`]). Another link (a cam, a link
//! with no coupling) is left out with a warning.
//!
//! [`crate::Simulation::floating_base`] leaves the grounded placements free (no fixed joint to the
//! world); the articulation is still rooted at the grounded placement. A scene is written unless
//! [`crate::Simulation::scene`] is off.
//!
//! Mass: each component placed in the design gets its bodies' mass, centre of mass and principal
//! inertia, from each body's density (its material's) and its closed mesh at standard quality, as
//! URDF export's links, and each placement of such a component is a rigid body, joined or not.
//! The design's own bodies get none: they never move.

use std::collections::{BTreeMap, HashMap};

use cadmpeg_ir::design::construction::{
    Construction, ConstructionInput, FrameAxis, FrameValue, InputReference, InputRole, PostStep, Relation, Subject,
};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureDefinition, FeatureOperation};
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ops::shared::{
    AxisLimits, Bounds, Coupling as Coupled, DriveAxis, DriveMode, Joint as DesignJoint, JointConnector, JointDrive, JointKind as DesignKind,
    JointMotion, JointOffset,
};
use cadmpeg_ir::design::selection::{Anchor, Members, OccurrencePath, PathStep, PickContext, PickTarget, Picked, Picks, Selection, StepRef};
use cadmpeg_ir::design::units::Quantity;
use cadmpeg_ir::ids::{ArticulationId, MassPropertiesId, OccurrenceId, PhysicsSceneId, ProductDefinitionId, RigidBodyId, SolverSettingsId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::physics::solver::{SolverSettings, SolverTarget, SolverValue};
use cadmpeg_ir::physics::{Articulation, MassProperties, PhysicsScene, PhysicsTarget, PrincipalInertia, RigidBody};
use cadmpeg_ir::references::InstanceTarget;
use cadmpeg_ir::scalar::{Angle, FiniteReal, Length, NonNegativeReal, PositiveReal};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::units::{FinitePoint3, UnitVector3};
use solidcraft_doc::joints::{Coupling, Joint, JointDynamics, JointKind, MotionLink};
use solidcraft_doc::{IDENTITY, Mat};

use crate::{BodyMass, CouplingForm, ExportPhysics, ExportPlacement, Side, Simulation};

/// The physics records of a design, and what they leave out: its joints are design features of
/// the root definition, `root`.
#[derive(Default)]
pub(crate) struct Physics {
    pub joints: Vec<Feature>,
    pub masses: Vec<MassProperties>,
    pub rigid_bodies: Vec<RigidBody>,
    pub articulations: Vec<Articulation>,
    pub scenes: Vec<PhysicsScene>,
    /// Solver settings: the mimic constraints, each as PhysX's and, between joints of one kind, as
    /// Newton's with MuJoCo's equality parameters.
    pub settings: Vec<SolverSettings>,
    /// The design's joints written.
    pub written: Vec<Written>,
    pub warnings: Vec<String>,
}

/// A joint of the design that was written.
pub(crate) struct Written {
    /// The design's joint.
    pub joint: u64,
    pub feature: FeatureId,
    /// The joint its limits come from through a motion link, when it saves none.
    pub limits_from: Option<u64>,
    /// A motion link that was written, as a mimic or a coupling joint, drives it.
    pub linked: bool,
}

/// An id of this design's model, as [`crate::export_build`] makes them.
fn id<T: TryFrom<String>>(kind: &str, key: usize) -> Result<T, String> {
    let s = format!("solidcraft:design:{kind}#{key:09}");
    T::try_from(s.clone()).map_err(|_| format!("{s} is not a CADIR identity"))
}

/// `m` (column-major, mm) as a CADIR transform, when finite.
fn transform(m: &Mat) -> Option<Transform> {
    let row = |r: usize| [m[0][r], m[1][r], m[2][r], m[3][r]];
    Transform::affine([row(0), row(1), row(2)])
}

/// The frame value of a rigid transform.
fn frame_value(frame: &Transform) -> Option<FrameValue> {
    let [r0, r1, r2] = frame.affine_rows();
    let column = |c: usize| UnitVector3::normalized(Vector3::new(r0[c], r1[c], r2[c]));
    Some(FrameValue { origin: FinitePoint3::new(Point3::new(r0[3], r1[3], r2[3]))?, x_axis: column(0)?, y_axis: column(1)?, z_axis: column(2)? })
}

/// A joint connector: `frame` on the whole placed part the occurrence path `path` (from the root
/// definition) reaches, or on the root's own frame (the world) when `None`, as cadmpeg's OpenUSD
/// reader states a joint's sides.
fn connector(path: Option<&[OccurrenceId]>, frame: Transform) -> Option<JointConnector> {
    let inputs = match path {
        None => Vec::new(),
        Some(path) => {
            let steps = path.iter().map(|o| PathStep { occurrence: StepRef::Occurrence(o.clone()), configuration: None }).collect();
            let pick = Picked {
                target: PickTarget::Component,
                context: Some(PickContext::Occurrence(OccurrencePath(steps))),
                native: None,
                domain: None,
                witness: None,
                resolved: None,
                resolution: None,
            };
            let members = Members::new(vec![pick]).ok()?;
            vec![ConstructionInput {
                role: Some(InputRole { subject: Subject::Whole, relation: Relation::Coincident }),
                reference: Some(InputReference::Picks(Selection { at: Anchor::Current, picks: Picks::Named(members), native: None })),
                value: None,
                reversed: None,
            }]
        }
    };
    Some(JointConnector::Frame(Construction {
        inputs,
        after: vec![PostStep::Fixed(frame)],
        solution: None,
        mode: None,
        resolved: frame_value(&frame),
        resolved_in: BTreeMap::new(),
    }))
}

/// Joint feature `key` of definition `root`, named `name`.
fn feature(key: usize, root: &ProductDefinitionId, name: String, kind: DesignKind, connectors: [JointConnector; 2]) -> Result<Feature, String> {
    let joint = DesignJoint { connectors, kind, alignment: None, native_options: BTreeMap::new(), source_settings: BTreeMap::new() };
    Ok(Feature {
        unstated: None,
        id: id::<FeatureId>("joint", key)?,
        name: Some(name),
        suppressed: None,
        definition: FeatureDefinition { operation: FeatureOperation::Joint(Box::new(joint)), assembly: None, refine: None, fuzzy_tolerance: None },
        placement: None,
        component: Some(root.clone()),
        driven_by: None,
        native_ref: None,
    })
}

/// A joint of motion `motion` with `limits` and no drive.
fn motion(motion: JointMotion, limits: Vec<AxisLimits>) -> DesignKind {
    DesignKind::Motion { motion, axes: None, offset: JointOffset { x: None, y: None, z: None, angle: None }, limits, drives: Vec::new() }
}

/// The CADIR drive of a revolute (`turns`) or slider joint's saved dynamics `d`, in canonical
/// units (mm, kg, rad, s) from SI: its output is limited by the joint's effort.
fn drive(d: &JointDynamics, turns: bool) -> Option<JointDrive> {
    let saved = d.drive?;
    // Torques and their gains carry m², forces m, positions m: canonical mm.
    let (gain, force, position) = if turns { (1e6, 1e6, 1.0) } else { (1.0, 1e3, 1e3) };
    let axis = if turns { DriveAxis::Rotation { axis: FrameAxis::Z } } else { DriveAxis::Translation { axis: FrameAxis::Z } };
    Some(JointDrive {
        axis,
        mode: DriveMode::Force,
        target_position: FiniteReal::new(saved.target * position),
        target_velocity: None,
        stiffness: NonNegativeReal::new(saved.stiffness * gain),
        damping: NonNegativeReal::new(saved.damping * gain),
        max_force: d.effort.and_then(|e| NonNegativeReal::new(e * force)),
    })
}

/// The solver settings of a revolute (`turns`) or slider joint's saved dynamics `d` on its written
/// joint `joint`, in canonical units from SI: `PhysxJointAPI`'s armature and speed limit, and the
/// saved friction (a torque or a force) as `PhysxJointAxisAPI`'s static and dynamic friction
/// effort, which carry an effort, unlike `PhysxJointAPI`'s friction coefficient; and the same
/// with the passive damping as Newton's `NewtonJointAPI`, which Newton reads in place of PhysX's
/// attributes. Empty when it saves none of them.
fn joint_settings(key: usize, joint: &FeatureId, d: &JointDynamics, turns: bool) -> Result<Vec<SolverSettings>, String> {
    let real = |value: f64, dimension: Quantity| FiniteReal::new(value).map(|value| SolverValue::Real { value, dimension });
    let (armature, speed, friction, damping) = if turns {
        (
            d.armature.and_then(|a| real(a * 1e6, Quantity::of(2, 1, 0, 0))),
            d.velocity.and_then(|v| real(v, Quantity::of(0, 0, 1, -1))),
            d.friction.and_then(|f| real(f * 1e6, Quantity::of(2, 1, 0, -2))),
            d.damping.and_then(|c| real(c * 1e6, Quantity::of(2, 1, -1, -1))),
        )
    } else {
        (
            d.armature.and_then(|a| real(a, Quantity::of(0, 1, 0, 0))),
            d.velocity.and_then(|v| real(v * 1e3, Quantity::of(1, 0, 0, -1))),
            d.friction.and_then(|f| real(f * 1e3, Quantity::of(1, 1, 0, -2))),
            d.damping.and_then(|c| real(c, Quantity::of(0, 1, 0, -1))),
        )
    };
    let newton = vec![
        ("newton:armature".to_owned(), armature.clone()),
        ("newton:damping".to_owned(), damping),
        ("newton:friction".to_owned(), friction.clone()),
        ("newton:velocityLimit".to_owned(), speed.clone()),
    ];
    let values = |pairs: Vec<(String, Option<SolverValue>)>| -> BTreeMap<String, SolverValue> {
        pairs.into_iter().filter_map(|(k, v)| Some((k, v?))).collect()
    };
    let target = InstanceTarget::new(SolverTarget::Joint { joint: joint.clone() });
    let mut out = Vec::new();
    let joint_values = values(vec![("physxJoint:armature".into(), armature), ("physxJoint:maxJointVelocity".into(), speed)]);
    if !joint_values.is_empty() {
        out.push(SolverSettings {
            id: id::<SolverSettingsId>("joint-settings", key)?,
            solver: "physx".into(),
            schema: "PhysxJointAPI".into(),
            target: target.clone(),
            values: joint_values,
        });
    }
    let axis = if turns { "angular" } else { "linear" };
    let axis_values = values(vec![
        (format!("physxJointAxis:{axis}:staticFrictionEffort"), friction.clone()),
        (format!("physxJointAxis:{axis}:dynamicFrictionEffort"), friction),
    ]);
    if !axis_values.is_empty() {
        out.push(SolverSettings {
            id: id::<SolverSettingsId>("joint-axis-settings", key)?,
            solver: "physx".into(),
            schema: format!("PhysxJointAxisAPI:{axis}"),
            target: target.clone(),
            values: axis_values,
        });
    }
    let newton_values = values(newton);
    if !newton_values.is_empty() {
        out.push(SolverSettings {
            id: id::<SolverSettingsId>("joint-newton-settings", key)?,
            solver: "newton".into(),
            schema: "NewtonJointAPI".into(),
            target,
            values: newton_values,
        });
    }
    Ok(out)
}

/// Joint `j` as feature `key` holds it: its kind, with its limits and drive, and the solver
/// settings of its saved dynamics. `None` for a joint OpenUSD has no form of, with a warning.
pub(crate) fn joint_record(key: usize, j: &Joint, warnings: &mut Vec<String>) -> Result<Option<(DesignKind, Vec<SolverSettings>)>, String> {
    let Some(kind) = design_kind(j, warnings) else { return Ok(None) };
    let settings = if matches!(j.kind, JointKind::Revolute | JointKind::Slider) {
        let dynamics = j.dynamics.first().copied().flatten().unwrap_or_default().sane();
        joint_settings(key, &id::<FeatureId>("joint", key)?, &dynamics, j.kind == JointKind::Revolute)?
    } else {
        Vec::new()
    };
    Ok(Some((kind, settings)))
}

/// `min..max` as limits of quantities `value` makes, when both are finite and in order.
fn bounds<Q>((min, max): (f64, f64), value: impl Fn(f64) -> Option<Q>) -> Option<Bounds<Q>> {
    if !(min.is_finite() && max.is_finite() && min <= max) {
        return None;
    }
    Some(Bounds { min: value(min).map(Dimension::Literal), max: value(max).map(Dimension::Literal) })
}

/// The joints, grounding and masses of the design `physics` describes (`placements` are its
/// placements). `placed` gives, for each placement path, the CADIR occurrences along it (outermost
/// first; each path its own occurrences) and where it puts its part in the world; `root` is the
/// design's root definition; `masses` each component's bodies' masses in its frame.
pub(crate) fn build(
    physics: &ExportPhysics,
    placements: &[ExportPlacement],
    placed: &HashMap<Vec<u64>, (Vec<OccurrenceId>, Mat)>,
    root: &ProductDefinitionId,
    masses: &HashMap<u64, Vec<BodyMass>>,
    simulation: &Simulation,
) -> Result<Physics, String> {
    let mut out = Physics::default();
    let all = &physics.joints;
    // The base frame's point: what the placement's frame moves by (mm), for its mass and joints.
    let shift = |path: &[u64]| -> Mat {
        let mut m = IDENTITY;
        if let Some((_, [x, y, z])) = physics.base_frame.as_ref().filter(|(p, _)| p.as_slice() == path) {
            m[3] = [-x, -y, -z, 1.0];
        }
        m
    };
    // The mimic constraints, worked out before the joints so a follower's limits come from them.
    let mimics = match simulation.couplings {
        CouplingForm::Mimic => mimics(physics, simulation.follower_margin, &mut out.warnings),
        CouplingForm::Joint => Vec::new(),
    };
    let follower_limits: HashMap<u64, (f64, f64)> = mimics.iter().filter_map(|m| Some((m.follower, m.limits?))).collect();
    // A side's written placement, as its occurrence path: `Some(None)` for the design itself (the
    // world).
    let end = |side: &Side| -> Option<Option<&[OccurrenceId]>> {
        if side.occurrence == 0 {
            return Some(None);
        }
        placed.get(&side.path).map(|(path, _)| Some(path.as_slice()))
    };
    // The occurrence a path ends at: the placement the writer gives the joint's side.
    let last = |path: Option<&[OccurrenceId]>| path.and_then(|p| p.last().cloned());
    // The written joints' ends, for the articulations.
    let mut edges: Vec<(Option<OccurrenceId>, Option<OccurrenceId>, String)> = Vec::new();
    // Each written joint's feature and kind, by the design's joint, for the motion links.
    let mut written: HashMap<u64, (FeatureId, JointKind)> = HashMap::new();
    // Each written joint's place in `edges`, to find its articulation.
    let mut edge_of: HashMap<u64, usize> = HashMap::new();
    for e in all.iter() {
        let j = &e.joint;
        if j.suppressed {
            out.warnings.push(format!("joint `{}`: suppressed: left out of the physics", j.name));
            continue;
        }
        // A follower with no limits of its own takes its leader's range through the coupling.
        let limited;
        let j = match follower_limits.get(&j.id) {
            Some(&range) if j.limits.first().copied().flatten().is_none() => {
                let mut with = j.clone();
                match with.limits.first_mut() {
                    Some(first) => *first = Some(range),
                    None => with.limits.push(Some(range)),
                }
                limited = with;
                &limited
            }
            _ => j,
        };
        let Some((kind, settings)) = joint_record(out.joints.len(), j, &mut out.warnings)? else { continue };
        let sides = match (connectors(e, &shift(&e.a.path), &shift(&e.b.path)), end(&e.a), end(&e.b)) {
            (Some([fa, fb]), Some(a), Some(b)) if e.a.occurrence != e.b.occurrence => {
                connector(a, fa).zip(connector(b, fb)).map(|(ca, cb)| ([ca, cb], (last(a), last(b))))
            }
            _ => None,
        };
        let Some((connectors, (a, b))) = sides else {
            out.warnings.push(format!(
                "joint `{}`: its origins don't resolve, its placements are not written, or it joins a placement to itself: left out of the physics",
                j.name
            ));
            continue;
        };
        let joint = feature(out.joints.len(), root, j.name.clone(), kind, connectors)?;
        out.settings.extend(settings);
        written.insert(j.id, (joint.id.clone(), j.kind));
        let own_limits = e.joint.limits.first().copied().flatten().is_some();
        let leader = mimics.iter().find(|m| m.follower == j.id && m.limits.is_some() && !own_limits).map(|m| m.leader);
        out.written.push(Written { joint: j.id, feature: joint.id.clone(), limits_from: leader, linked: false });
        out.joints.push(joint);
        edge_of.insert(j.id, edges.len());
        edges.push((a, b, j.name.clone()));
    }
    // Every written placement of a grounded occurrence is fixed where it is: a subassembly placed
    // twice grounds its grounded part in both, as the design does. The world's frame is the
    // part's world placement, so the two frames coincide at the joint's zero.
    let grounded: HashMap<u64, &str> = placements.iter().filter(|o| o.grounded).map(|o| (o.id, o.name.as_str())).collect();
    let mut paths: Vec<(&Vec<u64>, &(Vec<OccurrenceId>, Mat))> = placed.iter().collect();
    paths.sort_by(|a, b| a.0.cmp(b.0));
    let mut anchored: Vec<OccurrenceId> = Vec::new();
    for (path, (occurrences, world)) in &paths {
        let Some(name) = path.last().and_then(|o| grounded.get(o)) else { continue };
        let Some(occurrence) = occurrences.last() else { continue };
        // A floating base roots its articulation where the grounding is, with no joint to the world.
        if simulation.floating_base {
            anchored.push(occurrence.clone());
            continue;
        }
        let Some(at) = transform(world) else {
            out.warnings.push(format!("`{name}`: its placement is not finite: not grounded in the physics"));
            continue;
        };
        anchored.push(occurrence.clone());
        let (Some(part), Some(world)) = (connector(Some(occurrences), Transform::identity()), connector(None, at)) else {
            continue;
        };
        let joint =
            feature(out.joints.len(), root, format!("{} grounded", name.replace('/', "_")), motion(JointMotion::Rigid, Vec::new()), [part, world])?;
        out.joints.push(joint);
    }
    // Every written placement of a component with mass moves as a rigid body, joined or not
    // (the writer makes rigid bodies of joined placements alone), carrying its component's mass;
    // the design itself stays put. Each placement path is its own occurrence.
    let component_of: HashMap<u64, u64> = placements.iter().map(|o| (o.id, o.component)).collect();
    for (path, (occurrences, _)) in &paths {
        let Some(component) = path.last().and_then(|o| component_of.get(o)) else { continue };
        let Some(bodies) = masses.get(component).filter(|b| !b.is_empty()) else { continue };
        let Some(occurrence) = occurrences.last() else { continue };
        out.rigid_bodies.push(RigidBody {
            id: id::<RigidBodyId>("rigid-body", out.rigid_bodies.len())?,
            target: InstanceTarget::new(PhysicsTarget::Occurrence { occurrence: occurrence.clone() }),
            kinematic: false,
            enabled: true,
            linear_velocity: None,
            angular_velocity: None,
            starts_asleep: false,
        });
        let bodies: Vec<solidcraft_geom::inertia::BodyMass> = bodies.iter().map(|m| (m.mass, m.centre, m.inertia)).collect();
        let Some(inertial) = solidcraft_geom::inertia::combine(&bodies, &shift(path)) else { continue };
        // kg m² back to kg mm².
        let tensor = inertial.inertia.map(|row| row.map(|x| x * 1e6));
        let inertia = principal(tensor).and_then(|(moments, axes)| match moments.map(|m| NonNegativeReal::new(m.max(0.0))) {
            [Some(a), Some(b), Some(c)] => Some(PrincipalInertia { moments: [a, b, c], axes }),
            _ => None,
        });
        out.masses.push(MassProperties {
            id: id::<MassPropertiesId>("mass", out.masses.len())?,
            target: InstanceTarget::new(PhysicsTarget::Occurrence { occurrence: occurrence.clone() }),
            mass: PositiveReal::new(inertial.mass),
            density: None,
            center_of_mass: FinitePoint3::new(Point3::new(inertial.com.x, inertial.com.y, inertial.com.z)),
            inertia,
            material: None,
        });
    }
    let (found, roots) = articulations(&edges, &anchored, simulation.floating_base, &mut out.warnings)?;
    out.articulations = found;
    // A mimic holds only between two joints of one articulation (PhysX's rule): a link whose
    // joints are in different articulations, or in none, is written as a PhysX coupling joint
    // beside them instead, where it has one.
    let articulation_of = |joint: u64| edge_of.get(&joint).and_then(|&k| roots.get(k)).cloned().flatten();
    let mut apart: std::collections::HashSet<u64> = std::collections::HashSet::new();
    // The joints a link that is written drives.
    let mut linked: std::collections::HashSet<u64> = std::collections::HashSet::new();
    for m in &mimics {
        let (Some((follower, _)), Some((leader, _))) = (written.get(&m.follower), written.get(&m.leader)) else {
            out.warnings.push(format!("the motion link to `{}`: its joints are not both written: left out of the physics", m.name));
            continue;
        };
        if !m.limited {
            out.warnings.push(format!(
                "the motion link to `{}`: its driver `{}` has no limits, which PhysX needs for a mimic: written as a PhysX coupling joint, where it has one",
                m.name, m.leader_name
            ));
            apart.insert(m.follower);
            continue;
        }
        match (articulation_of(m.follower), articulation_of(m.leader)) {
            (Some(f), Some(l)) if f == l => {
                let settings = m.settings(out.settings.len(), follower, leader)?;
                out.settings.extend(settings);
                linked.insert(m.follower);
            }
            _ => {
                out.warnings.push(format!(
                    "the motion link to `{}`: its joints are not in one articulation, which a mimic needs: written as a PhysX coupling joint, where it has one",
                    m.name
                ));
                apart.insert(m.follower);
            }
        }
    }
    // Each coupling joint joins the parts its two joints turn or slide: each joint's moving side
    // (the side not grounded, as the assembly solver moves it). It runs outside the
    // articulations, so it adds no edge.
    let coupled_joints = simulation.couplings == CouplingForm::Joint;
    for (n, link) in physics.links.iter().enumerate().filter(|(_, l)| coupled_joints || apart.contains(&l.b)) {
        let name = |id: u64| all.iter().find(|e| e.joint.id == id).map_or_else(|| format!("#{id}"), |e| e.joint.name.replace('/', "_"));
        let what = format!("motion link {} between `{}` and `{}`", n + 1, name(link.a), name(link.b));
        // A link that fell back from a mimic keeps a coupling joint whatever its kind: a screw
        // between a revolute joint and a slider is PhysX's rack and pinion, one ratio of travel
        // per turn, as the rack's is.
        let found = if apart.contains(&link.b) { fallback_coupling(link, &written) } else { coupling(link, &written) };
        let (coupled, joints) = match found {
            Ok(found) => found,
            Err(reason) => {
                out.warnings.push(format!("{what}: {reason}: left out of the physics"));
                continue;
            }
        };
        // The part each joint moves, as the assembly solver takes it: not the grounded side.
        let moving =
            |id: u64| all.iter().find(|e| e.joint.id == id).and_then(|e| end(&e.moving)).and_then(|path| connector(path, Transform::identity()));
        let (Some(a), Some(b)) = (moving(joints[0]), moving(joints[1])) else {
            out.warnings.push(format!("{what}: its parts are not written: left out of the physics"));
            continue;
        };
        let picks = joints
            .iter()
            .filter_map(|j| written.get(j))
            .map(|(feature, _)| Picked {
                target: PickTarget::Feature(feature.clone()),
                context: None,
                native: None,
                domain: None,
                witness: None,
                resolved: None,
                resolution: None,
            })
            .collect();
        let selection = Members::new(picks).ok().map(|members| Selection { at: Anchor::Current, picks: Picks::Named(members), native: None });
        let kind = DesignKind::Coupling { coupling: coupled, joints: selection };
        let joint = feature(out.joints.len(), root, format!("{}_{}", name(link.a), name(link.b)), kind, [a, b])?;
        out.joints.push(joint);
        linked.insert(link.b);
    }
    for w in &mut out.written {
        w.linked = linked.contains(&w.joint);
    }
    if let Some(on) = simulation.self_collision {
        for (k, a) in out.articulations.iter().enumerate() {
            out.settings.push(SolverSettings {
                id: id::<SolverSettingsId>("articulation-settings", k)?,
                solver: "physx".into(),
                schema: "PhysxArticulationAPI".into(),
                target: InstanceTarget::new(SolverTarget::Articulation { articulation: a.id.clone() }),
                values: BTreeMap::from([("physxArticulation:enabledSelfCollisions".to_string(), SolverValue::Bool { value: on })]),
            });
        }
    }
    if !simulation.scene {
        return Ok(out);
    }
    out.scenes.push(PhysicsScene {
        id: id::<PhysicsSceneId>("scene", 0)?,
        name: Some("PhysicsScene".into()),
        gravity_direction: None,
        gravity_magnitude: None,
    });
    Ok(out)
}

/// The articulations of the joints `edges` (each joint's two ends: a placement, or `None` for the
/// world) with the placements `anchored` fixed to the world: one for each group of placements the
/// joints connect that forms a tree. Its root is the group's anchor (a placement fixed to the world
/// or jointed to it), else the first joint's A side, as URDF export anchors a floating group. A
/// group with a closed loop, through two anchors and the world included, has no articulation, with
/// a warning: PhysX would solve its joints apart. With `floating`, the anchored placements are not
/// fixed to anything: they only choose their group's root. Also returns each edge's articulation
/// root, `None` for an edge in no articulation.
pub(crate) fn articulations(
    edges: &[(Option<OccurrenceId>, Option<OccurrenceId>, String)],
    anchored: &[OccurrenceId],
    floating: bool,
    warnings: &mut Vec<String>,
) -> Result<(Vec<Articulation>, Vec<Option<OccurrenceId>>), String> {
    // Union-find over the placements the joints touch, in the order the joints first touch them,
    // halving each path it walks, so a long chain of unions is walked once.
    let mut order: Vec<OccurrenceId> = Vec::new();
    let mut parent: HashMap<OccurrenceId, OccurrenceId> = HashMap::new();
    fn find(parent: &mut HashMap<OccurrenceId, OccurrenceId>, mut x: OccurrenceId) -> OccurrenceId {
        while let Some(p) = parent.get(&x).filter(|p| **p != x).cloned() {
            let up = parent.get(&p).cloned().unwrap_or_else(|| p.clone());
            parent.insert(x, up.clone());
            x = up;
        }
        x
    }
    for (a, b, _) in edges {
        for id in [a, b].into_iter().flatten() {
            if !parent.contains_key(id) {
                parent.insert(id.clone(), id.clone());
                order.push(id.clone());
            }
        }
        if let (Some(a), Some(b)) = (a, b) {
            let (ra, rb) = (find(&mut parent, a.clone()), find(&mut parent, b.clone()));
            if ra != rb {
                parent.insert(rb, ra);
            }
        }
    }
    // Each group's members, joints and world joints, gathered in one pass over the placements
    // and one over the joints, the groups in the order of their first placements.
    struct Group<'e> {
        first: OccurrenceId,
        members: Vec<OccurrenceId>,
        joints: Vec<&'e str>,
        internal: usize,
        to_world: Vec<OccurrenceId>,
    }
    let mut groups: Vec<Group> = Vec::new();
    let mut group_of: HashMap<OccurrenceId, usize> = HashMap::new();
    for o in &order {
        let root = find(&mut parent, o.clone());
        let k = *group_of.entry(root).or_insert_with(|| {
            groups.push(Group { first: o.clone(), members: Vec::new(), joints: Vec::new(), internal: 0, to_world: Vec::new() });
            groups.len() - 1
        });
        if let Some(g) = groups.get_mut(k) {
            g.members.push(o.clone());
        }
    }
    // Each edge's group, by its place in `groups`.
    let mut edge_group: Vec<Option<usize>> = Vec::with_capacity(edges.len());
    for (a, b, name) in edges {
        let k = a.as_ref().or(b.as_ref()).and_then(|side| group_of.get(&find(&mut parent, side.clone())).copied());
        edge_group.push(k);
        let Some(g) = k.and_then(|k| groups.get_mut(k)) else { continue };
        g.joints.push(name.as_str());
        match (a, b) {
            (Some(_), Some(_)) => g.internal += 1,
            (Some(o), None) | (None, Some(o)) => g.to_world.push(o.clone()),
            (None, None) => {}
        }
    }
    let anchored: std::collections::HashSet<&OccurrenceId> = anchored.iter().collect();
    let mut out = Vec::new();
    // Each group's articulation root, `None` for a group with no articulation.
    let mut rooted: Vec<Option<OccurrenceId>> = Vec::with_capacity(groups.len());
    for g in groups {
        let fixed: Vec<&OccurrenceId> = g.members.iter().filter(|m| anchored.contains(m)).collect();
        let fixing = if floating { 0 } else { fixed.len() };
        if g.internal + 1 != g.members.len() || g.to_world.len() + fixing > 1 {
            warnings.push(format!(
                "joints `{}` close a loop (two fixed or world-jointed parts close one through the world): written without an articulation, so PhysX solves them as separate joints",
                g.joints.join("`, `")
            ));
            rooted.push(None);
            continue;
        }
        let root = fixed.first().map(|m| (*m).clone()).or_else(|| g.to_world.first().cloned()).unwrap_or(g.first);
        rooted.push(Some(root.clone()));
        out.push(Articulation {
            id: id::<ArticulationId>("articulation", out.len())?,
            root: InstanceTarget::new(PhysicsTarget::Occurrence { occurrence: root }),
        });
    }
    let roots = edge_group.into_iter().map(|k| k.and_then(|k| rooted.get(k).cloned().flatten())).collect();
    Ok((out, roots))
}

/// MuJoCo's `solref` (time constant in seconds, damping ratio) of a coupling written for Newton: a
/// stiff, critically damped equality, so a coupling under load (a pantograph carrying the robot)
/// stays within a fraction of a degree; MuJoCo's default (0.02 s) lets such a coupling fold tens
/// of degrees. MuJoCo raises a time constant below two timesteps to two timesteps, so a coarse
/// timestep still holds a stable (softer) coupling.
pub(crate) const COUPLING_SOLREF: [f64; 2] = [0.005, 1.0];
/// MuJoCo's `solimp` (impedance at zero and full violation, its width, midpoint and power) of a
/// coupling written for Newton: nearly hard from the start.
pub(crate) const COUPLING_SOLIMP: [f64; 5] = [0.9999, 0.9999, 0.001, 0.5, 2.0];

/// A motion link as a mimic constraint: the follower's value is `ratio · leader + offset`, in the
/// joints' own units (radians, mm), the leader being the first driver of a chain of links.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Mimic {
    pub follower: u64,
    pub leader: u64,
    /// The follower's name, for warnings.
    pub name: String,
    pub ratio: f64,
    pub offset: f64,
    /// Each joint turns (true) or slides.
    pub follower_turns: bool,
    pub leader_turns: bool,
    /// The follower's range when it has no limits of its own: its leader's through the coupling,
    /// widened by the margin; `None` when the leader has none either.
    pub limits: Option<(f64, f64)>,
    /// The leader's name, for warnings.
    pub leader_name: String,
    /// The leader has limits: PhysX applies a mimic only between limited joints.
    pub limited: bool,
}

impl Mimic {
    /// The mimic's settings on the follower's written joint `follower`, referring to the leader's
    /// `leader`, their ids numbered from `key`: PhysX's `PhysxMimicJointAPI`, which holds
    /// `follower + gearing · leader + offset = 0`; and, between two joints of one kind (Newton's
    /// rule), Newton's `NewtonMimicAPI`, `follower = coef0 + coef1 · leader`, with the stiffness of
    /// MuJoCo's equality (`MjcEqualityJointAPI`).
    fn settings(&self, key: usize, follower: &FeatureId, leader: &FeatureId) -> Result<Vec<SolverSettings>, String> {
        // PhysX names a mimic's instance and reference axis rotX, rotY or rotZ whatever the joint;
        // a single-value joint's own axis is the one it acts on.
        let axis = |_turns: bool| "rotZ";
        let real = |value: f64, dimension: Quantity| {
            FiniteReal::new(value)
                .map(|value| SolverValue::Real { value, dimension })
                .ok_or_else(|| format!("`{}`: its coupling is not finite", self.name))
        };
        let unit = |turns: bool| if turns { Quantity::ANGLE } else { Quantity::LENGTH };
        let (f, l) = (unit(self.follower_turns), unit(self.leader_turns));
        let gearing = Quantity::of(f.length - l.length, 0, f.angle - l.angle, 0);
        let joint = |id: &FeatureId| InstanceTarget::new(SolverTarget::Joint { joint: id.clone() });
        let values = BTreeMap::from([
            ("physxMimicJoint:{}:referenceJoint".replace("{}", axis(self.follower_turns)), SolverValue::Targets { targets: vec![joint(leader)] }),
            (
                "physxMimicJoint:{}:referenceJointAxis".replace("{}", axis(self.follower_turns)),
                SolverValue::Token { value: axis(self.leader_turns).into() },
            ),
            ("physxMimicJoint:{}:gearing".replace("{}", axis(self.follower_turns)), real(-self.ratio, gearing)?),
            ("physxMimicJoint:{}:offset".replace("{}", axis(self.follower_turns)), real(-self.offset, f)?),
        ]);
        let mut out = vec![SolverSettings {
            id: id::<SolverSettingsId>("mimic", key)?,
            solver: "physx".into(),
            schema: format!("PhysxMimicJointAPI:{}", axis(self.follower_turns)),
            target: joint(follower),
            values,
        }];
        if self.follower_turns == self.leader_turns {
            let reals = |values: &[f64]| {
                values
                    .iter()
                    .map(|&v| FiniteReal::new(v))
                    .collect::<Option<Vec<_>>>()
                    .map(|values| SolverValue::Reals { values, dimension: Quantity::REAL })
                    .ok_or_else(|| format!("`{}`: its coupling is not finite", self.name))
            };
            out.push(SolverSettings {
                id: id::<SolverSettingsId>("mimic", key + 1)?,
                solver: "newton".into(),
                schema: "NewtonMimicAPI".into(),
                target: joint(follower),
                values: BTreeMap::from([
                    ("newton:mimicJoint".to_owned(), SolverValue::Targets { targets: vec![joint(leader)] }),
                    ("newton:mimicCoef0".to_owned(), real(self.offset, f)?),
                    ("newton:mimicCoef1".to_owned(), real(self.ratio, Quantity::REAL)?),
                ]),
            });
            out.push(SolverSettings {
                id: id::<SolverSettingsId>("mimic", key + 2)?,
                solver: "mujoco".into(),
                schema: "MjcEqualityJointAPI".into(),
                target: joint(follower),
                values: BTreeMap::from([("mjc:solref".to_owned(), reals(&COUPLING_SOLREF)?), ("mjc:solimp".to_owned(), reals(&COUPLING_SOLIMP)?)]),
            });
        }
        Ok(out)
    }
}

/// The motion links of `physics` as mimic constraints, each follower's chain of linear links
/// composed down to its first driver; links that have none are warnings. `margin` (degrees for
/// a revolute follower, mm for a slider) widens the ranges followers take from their leaders.
pub(crate) fn mimics(physics: &ExportPhysics, margin: f64, warnings: &mut Vec<String>) -> Vec<Mimic> {
    let joint = |id: u64| physics.joints.iter().find(|e| e.joint.id == id && !e.joint.suppressed).map(|e| &e.joint);
    let one_value = |id: u64| joint(id).and_then(|j| matches!(j.kind, JointKind::Revolute | JointKind::Slider).then_some(j));
    let linear: HashMap<(u64, usize), &MotionLink> = physics.links.iter().filter(|l| l.coupling_is_linear()).map(|l| ((l.b, l.ib), l)).collect();
    let mut out = Vec::new();
    for l in &physics.links {
        let name = joint(l.b).map_or_else(|| format!("#{}", l.b), |j| j.name.replace('/', "_"));
        if !l.coupling_is_linear() {
            warnings.push(format!("the cam driving `{name}` has no OpenUSD physics form: `{name}` is left free"));
            continue;
        }
        let Some(follower) = one_value(l.b).filter(|_| l.ib == 0) else {
            warnings.push(format!("the motion link to `{name}`: a mimic couples revolute and slider joints: left out of the physics"));
            continue;
        };
        // Back along the chain to the farthest written driver, as URDF's <mimic> is: b = ratio ·
        // driver + offset. A driver past a suppressed or unwritten joint is not reached, so the
        // nearest written one drives.
        let (mut driver, mut ratio, mut offset) = ((l.a, l.ia), l.ratio, l.offset);
        let written_driver = |d: (u64, usize)| one_value(d.0).filter(|_| d.1 == 0);
        let mut found = written_driver(driver).map(|j| (j, ratio, offset));
        let mut seen = std::collections::HashSet::from([(l.b, l.ib)]);
        let mut cycle = false;
        while let Some(prev) = linear.get(&driver) {
            if !seen.insert(driver) {
                cycle = true;
                break;
            }
            offset += ratio * prev.offset;
            ratio *= prev.ratio;
            driver = (prev.a, prev.ia);
            if let Some(j) = written_driver(driver) {
                found = Some((j, ratio, offset));
            }
        }
        if cycle {
            warnings.push(format!("motion links form a cycle through `{name}`: it is left free in the physics"));
            continue;
        }
        let Some((leader, ratio, offset)) = found else {
            warnings.push(format!("the joint driving `{name}` is not a revolute or slider joint written: `{name}` is left free in the physics"));
            continue;
        };
        if !(ratio.is_finite() && offset.is_finite()) || ratio == 0.0 {
            warnings.push(format!("the motion link to `{name}` is not usable numbers: `{name}` is left free in the physics"));
            continue;
        }
        let margin = if follower.kind == JointKind::Revolute { margin.to_radians() } else { margin };
        let limits = leader.limits.first().copied().flatten().map(|(lo, hi)| {
            let (a, b) = (ratio * lo + offset, ratio * hi + offset);
            (a.min(b) - margin, a.max(b) + margin)
        });
        out.push(Mimic {
            follower: follower.id,
            leader: leader.id,
            name,
            ratio,
            offset,
            follower_turns: follower.kind == JointKind::Revolute,
            leader_turns: leader.kind == JointKind::Revolute,
            limits,
            leader_name: leader.name.replace('/', "_"),
            limited: leader.limits.first().copied().flatten().is_some(),
        });
    }
    out
}

/// The CADIR coupling of motion link `link` between the written joints `written` (each design
/// joint's written feature and kind), with the design joints it couples in CADIR's order (the
/// gears' a and b; the pinion's, then the rack's), or why it has none. CADIR states each ratio
/// signed: a gear ratio is the second joint's angle per the first's (negative where the gears
/// turn opposite ways, as external gears do), a rack-and-pinion ratio the pinion's turn (radians)
/// per millimetre of the rack along its slider; cadmpeg writes PhysX's gear and rack-and-pinion
/// joints from them.
pub(crate) fn coupling(link: &MotionLink, written: &HashMap<u64, (FeatureId, JointKind)>) -> Result<(Coupled, [u64; 2]), String> {
    let joint = |id: u64| written.get(&id).ok_or("its joints are not written");
    let ((_, ka), (_, kb)) = (joint(link.a)?, joint(link.b)?);
    let ratio = |r: f64| {
        FiniteReal::new(r).filter(|r| r.get() != 0.0).map(Dimension::Literal).ok_or_else(|| format!("its ratio {} has no PhysX form", link.ratio))
    };
    match &link.coupling {
        Some(Coupling::Gear { .. }) => {
            if (*ka, *kb) != (JointKind::Revolute, JointKind::Revolute) {
                return Err("PhysX gears couple two revolute joints".into());
            }
            Ok((Coupled::Gear { ratio: Some(ratio(link.ratio)?), radii: [None, None] }, [link.a, link.b]))
        }
        Some(Coupling::RackPinion { .. }) => {
            // The rack's travel (mm) per radian of the pinion, and the two joints in that order.
            let (travel, pinion, rack) = match (ka, kb) {
                (JointKind::Revolute, JointKind::Slider) if link.ia == 0 && link.ib == 0 => (link.ratio, link.a, link.b),
                (JointKind::Slider, JointKind::Revolute) if link.ia == 0 && link.ib == 0 => (1.0 / link.ratio, link.b, link.a),
                _ => return Err("a PhysX rack and pinion couples a revolute joint and a slider".into()),
            };
            Ok((Coupled::RackPinion { ratio: Some(ratio(1.0 / travel)?), pitch_radius: None }, [pinion, rack]))
        }
        Some(Coupling::Screw { .. }) => Err("a screw has no OpenUSD physics form".into()),
        Some(Coupling::Cam(_)) => Err("a cam has no OpenUSD physics form".into()),
        None => Err("a link with no gear or rack has no OpenUSD physics form".into()),
    }
}

/// [`coupling`] for a link that could not be a mimic: a screw between a revolute joint and a slider
/// is written as the rack and pinion of the same ratio, travel per radian, which PhysX has.
fn fallback_coupling(link: &MotionLink, written: &HashMap<u64, (FeatureId, JointKind)>) -> Result<(Coupled, [u64; 2]), String> {
    match &link.coupling {
        Some(Coupling::Screw { reverse, .. }) => {
            let as_rack = MotionLink {
                coupling: Some(Coupling::RackPinion { radius: solidcraft_doc::joints::Size::Length(0.0), reverse: *reverse }),
                ..link.clone()
            };
            coupling(&as_rack, written)
        }
        _ => coupling(link, written),
    }
}

/// The two connector frames of `j`, each in its placement's component frame: A's frame with its
/// lateral offset, and B's frame with the mate taken off, so the two coincide at the joint's zero;
/// each taken by its side's base-frame shift (`shift_a`, `shift_b`).
fn connectors(e: &crate::ExportJoint, shift_a: &Mat, shift_b: &Mat) -> Option<[Transform; 2]> {
    let [a, b] = e.frames.as_ref()?;
    Some([transform(&solidcraft_doc::mat_mul(shift_a, a))?, transform(&solidcraft_doc::mat_mul(shift_b, b))?])
}

/// The CADIR form of `j`'s kind, about its frames' z axis, or `None` with a warning when it has
/// none the writer writes.
fn design_kind(j: &Joint, warnings: &mut Vec<String>) -> Option<DesignKind> {
    let limit = |i: usize| j.limits.get(i).copied().flatten();
    let rotation = |i: usize| {
        limit(i).and_then(|l| bounds(l, Angle::new)).map(|limits| AxisLimits::Rotation { axis: FrameAxis::Z, limits: Some(limits), rest: None })
    };
    let translation = |i: usize| {
        limit(i).and_then(|l| bounds(l, Length::new)).map(|limits| AxisLimits::Translation { axis: FrameAxis::Z, limits: Some(limits), rest: None })
    };
    let limited = j.limits.iter().any(Option::is_some);
    // What a joint of more than one value loses: its dynamics, and its limits unless the form `holds_limits`.
    let mut loses = |kind: &str, holds_limits: bool| {
        if limited && !holds_limits {
            warnings.push(format!("joint `{}`: OpenUSD writes a {kind} joint without limits: its limits are left out", j.name));
        }
        if j.dynamics.iter().flatten().any(|d| *d != JointDynamics::default()) {
            warnings.push(format!(
                "joint `{}`: OpenUSD writes a {kind} joint without dynamics: its saved drive, armature, damping, friction, effort and speed are left out",
                j.name
            ));
        }
    };
    Some(match j.kind {
        JointKind::Rigid => motion(JointMotion::Rigid, Vec::new()),
        JointKind::Revolute | JointKind::Slider => {
            let turns = j.kind == JointKind::Revolute;
            let (motion, limits) = if turns {
                (JointMotion::Revolute { axis: FrameAxis::Z }, rotation(0).into_iter().collect())
            } else {
                (JointMotion::Slider { axis: FrameAxis::Z }, translation(0).into_iter().collect())
            };
            let dynamics = j.dynamics.first().copied().flatten().unwrap_or_default().sane();
            let drives = drive(&dynamics, turns).into_iter().collect();
            DesignKind::Motion { motion, axes: None, offset: JointOffset { x: None, y: None, z: None, angle: None }, limits, drives }
        }
        JointKind::Cylindrical => {
            loses("cylindrical", true);
            motion(JointMotion::Cylindrical { axis: FrameAxis::Z }, rotation(0).into_iter().chain(translation(1)).collect())
        }
        JointKind::Planar => {
            loses("planar", false);
            motion(JointMotion::Planar { axis: FrameAxis::Z }, Vec::new())
        }
        JointKind::Ball => {
            loses("ball", false);
            motion(JointMotion::Ball, Vec::new())
        }
        other => {
            warnings.push(format!("joint `{}`: a {other:?} joint has no OpenUSD physics form: left out", j.name));
            return None;
        }
    })
}

/// How close two principal moments are (a share of the largest) to count as equal: round-off
/// only, so the axes written are the tensor's own.
const EQUAL_MOMENTS: f64 = 1e-9;

/// The principal moments of the symmetric tensor `t` and the rotation whose columns are its
/// principal axes (`t = R · diag(moments) · Rᵀ`), `None` when they are the tensor's own axes;
/// [`solidcraft_geom::inertia::principal`] finds them. `None` for a tensor with non-finite entries.
pub(crate) fn principal(t: [[f64; 3]; 3]) -> Option<([f64; 3], Option<Transform>)> {
    let (moments, [a, b, c]) = solidcraft_geom::inertia::principal(&t, EQUAL_MOMENTS)?;
    let own = [a, b, c] == [cad_values::Vec3::X, cad_values::Vec3::Y, cad_values::Vec3::Z];
    let axes = if own { None } else { Transform::affine([[a.x, b.x, c.x, 0.0], [a.y, b.y, c.y, 0.0], [a.z, b.z, c.z, 0.0]]) };
    Some((moments, axes))
}

#[cfg(test)]
mod tests {
    use super::articulations;
    use cad_geom::det::DetMath;
    use cadmpeg_ir::ids::OccurrenceId;
    use cadmpeg_ir::physics::PhysicsTarget;

    fn occ(name: &str) -> OccurrenceId {
        OccurrenceId::try_from(format!("test:physics:occurrence#{name}")).unwrap()
    }

    fn edge(a: Option<&str>, b: Option<&str>, name: &str) -> (Option<OccurrenceId>, Option<OccurrenceId>, String) {
        (a.map(occ), b.map(occ), name.to_string())
    }

    fn roots(edges: &[(Option<OccurrenceId>, Option<OccurrenceId>, String)], anchored: &[&str]) -> (Vec<OccurrenceId>, Vec<String>) {
        let anchored: Vec<OccurrenceId> = anchored.iter().map(|a| occ(a)).collect();
        let mut warnings = Vec::new();
        let (found, _) = articulations(edges, &anchored, false, &mut warnings).unwrap();
        let roots = found
            .into_iter()
            .map(|a| match a.root.entity {
                PhysicsTarget::Occurrence { occurrence } => occurrence,
                other => panic!("{other:?}"),
            })
            .collect();
        (roots, warnings)
    }

    /// A chain fixed at one end is one articulation rooted there; a floating chain is rooted at
    /// its first joint's A side; a part jointed to the world anchors its group.
    #[test]
    fn a_tree_is_one_articulation_rooted_at_its_anchor() {
        let chain = [edge(Some("b"), Some("a"), "j1"), edge(Some("b"), Some("c"), "j2")];
        assert_eq!(roots(&chain, &["a"]), (vec![occ("a")], vec![]));
        assert_eq!(roots(&chain, &[]), (vec![occ("b")], vec![]));
        let to_world = [edge(Some("a"), Some("b"), "j1"), edge(None, Some("b"), "j0")];
        assert_eq!(roots(&to_world, &[]), (vec![occ("b")], vec![]));
    }

    /// Two groups are two articulations.
    #[test]
    fn separate_groups_are_separate_articulations() {
        let edges = [edge(Some("a"), Some("b"), "j1"), edge(Some("c"), Some("d"), "j2")];
        assert_eq!(roots(&edges, &["d"]), (vec![occ("a"), occ("d")], vec![]));
    }

    /// Many groups, and a long chain, take one pass each: 50,000 separate pairs are 50,000
    /// articulations in their order, and a chain of 50,000 joints one, rooted at its anchor.
    #[test]
    fn many_groups_and_a_long_chain_are_grouped_in_one_pass() {
        let pairs: Vec<_> = (0..50_000).map(|k| edge(Some(&format!("a{k}")), Some(&format!("b{k}")), &format!("j{k}"))).collect();
        let (found, warnings) = roots(&pairs, &[]);
        assert_eq!(found.len(), 50_000);
        assert!(warnings.is_empty() && found[0] == occ("a0") && found[49_999] == occ("a49999"));
        let chain: Vec<_> = (0..50_000).map(|k| edge(Some(&format!("c{}", k + 1)), Some(&format!("c{k}")), &format!("j{k}"))).collect();
        assert_eq!(roots(&chain, &["c0"]), (vec![occ("c0")], vec![]));
    }

    /// With a floating base, two grounded parts of one tree only choose its root: the tree keeps
    /// its articulation, rooted at the first.
    #[test]
    fn a_floating_tree_with_two_grounded_parts_keeps_its_articulation() {
        let edges = [edge(Some("a"), Some("b"), "j1"), edge(Some("b"), Some("c"), "j2")];
        let anchored = [occ("a"), occ("c")];
        let mut warnings = Vec::new();
        let (found, roots) = articulations(&edges, &anchored, true, &mut warnings).unwrap();
        assert_eq!(found.len(), 1, "{warnings:?}");
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(roots, vec![Some(occ("a")), Some(occ("a"))]);
        // Fixed to the world, the same two close a loop through it.
        let (found, roots) = articulations(&edges, &anchored, false, &mut warnings).unwrap();
        assert!(found.is_empty() && roots == vec![None, None] && warnings.len() == 1, "{warnings:?}");
    }

    /// Each edge reports its own group's root.
    #[test]
    fn each_edge_names_its_articulation_root() {
        let edges = [edge(Some("a"), Some("b"), "j1"), edge(Some("c"), Some("d"), "j2")];
        let (_, roots) = articulations(&edges, &[occ("d")], false, &mut Vec::new()).unwrap();
        assert_eq!(roots, vec![Some(occ("a")), Some(occ("d"))]);
    }

    /// A closed loop has no articulation, with a warning naming its joints; two anchors close one
    /// through the world.
    #[test]
    fn a_loop_has_no_articulation() {
        let triangle = [edge(Some("a"), Some("b"), "j1"), edge(Some("b"), Some("c"), "j2"), edge(Some("c"), Some("a"), "j3")];
        let (found, warnings) = roots(&triangle, &[]);
        assert!(found.is_empty());
        assert!(warnings[0].contains("`j1`, `j2`, `j3`"), "{warnings:?}");
        let (found, warnings) = roots(&[edge(Some("a"), Some("b"), "j1")], &["a", "b"]);
        assert!(found.is_empty() && warnings.len() == 1, "{warnings:?}");
        let (found, _) = roots(&[edge(Some("a"), Some("b"), "j1"), edge(None, Some("b"), "j0")], &["a"]);
        assert!(found.is_empty());
    }

    use super::principal;

    /// `R · diag(moments) · Rᵀ` from the rotation's rows.
    fn rebuilt(moments: [f64; 3], rows: [[f64; 4]; 3]) -> [[f64; 3]; 3] {
        let mut t = [[0.0; 3]; 3];
        for (i, row) in t.iter_mut().enumerate() {
            for (j, cell) in row.iter_mut().enumerate() {
                *cell = (0..3).map(|k| rows[i][k] * moments[k] * rows[j][k]).sum();
            }
        }
        t
    }

    #[test]
    fn a_diagonal_tensor_keeps_its_axes() {
        let (moments, axes) = principal([[2.0, 0.0, 0.0], [0.0, 3.0, 0.0], [0.0, 0.0, 4.0]]).unwrap();
        assert_eq!(moments, [2.0, 3.0, 4.0]);
        assert!(axes.is_none());
    }

    /// A box's tensor turned 30° about z: `R diag(Ixx, Iyy, Izz) Rᵀ` with R the turn. The moments
    /// come back, and the axes rebuild the tensor.
    #[test]
    fn a_turned_tensor_gives_its_moments_and_axes() {
        let (ixx, iyy, izz) = (5.0, 13.0, 10.0);
        let (s, c) = 30f64.to_radians().det_sin_cos();
        let t = [[c * c * ixx + s * s * iyy, c * s * (ixx - iyy), 0.0], [c * s * (ixx - iyy), s * s * ixx + c * c * iyy, 0.0], [0.0, 0.0, izz]];
        let (moments, axes) = principal(t).unwrap();
        let mut sorted = moments;
        sorted.sort_by(f64::total_cmp);
        for (got, want) in sorted.iter().zip([ixx, izz, iyy]) {
            assert!((got - want).abs() < 1e-12, "{moments:?}");
        }
        let rows = axes.expect("turned axes").affine_rows();
        let back = rebuilt(moments, rows);
        for (g, w) in back.iter().flatten().zip(t.iter().flatten()) {
            assert!((g - w).abs() < 1e-12, "{back:?} is not {t:?}");
        }
    }

    mod couplings {
        use super::super::coupling;
        use cadmpeg_ir::design::dimension::Dimension;
        use cadmpeg_ir::design::ids::FeatureId;
        use cadmpeg_ir::design::ops::shared::Coupling as Coupled;
        use solidcraft_doc::joints::{Coupling, JointKind, MotionLink, Size};
        use std::collections::HashMap;

        fn joint(n: u64) -> FeatureId {
            FeatureId::try_from(format!("test:physics:joint#{n}")).unwrap()
        }

        /// Joints 1 and 2 are revolute, joint 3 a slider; joint 4 is not written.
        fn written() -> HashMap<u64, (FeatureId, JointKind)> {
            [(1, JointKind::Revolute), (2, JointKind::Revolute), (3, JointKind::Slider)].into_iter().map(|(n, k)| (n, (joint(n), k))).collect()
        }

        fn link(a: u64, b: u64, ratio: f64, coupling: Coupling) -> MotionLink {
            MotionLink { a, ia: 0, b, ib: 0, ratio, offset: 0.0, coupling: Some(coupling), lift: Vec::new(), carried_cam: false, offset_expr: None }
        }

        fn gear() -> Coupling {
            Coupling::Gear { ra: Size::Length(20.0), rb: Size::Length(10.0), internal: false, reverse: false }
        }

        fn rack() -> Coupling {
            Coupling::RackPinion { radius: Size::Length(5.0), reverse: false }
        }

        fn ratio_of(kind: &Coupled) -> f64 {
            match kind {
                Coupled::Gear { ratio: Some(Dimension::Literal(r)), .. } | Coupled::RackPinion { ratio: Some(Dimension::Literal(r)), .. } => r.get(),
                other => panic!("{other:?} is no coupling of a ratio"),
            }
        }

        /// CADIR's gear ratio is signed (cadmpeg 0.7.0): b turns twice a's angle the other way is
        /// −2, written as PhysX's gearRatio 2 with hinge0 a's joint.
        #[test]
        fn opposite_gears_are_a_gear_joint_of_the_signed_ratio() {
            let (kind, coupled) = coupling(&link(1, 2, -2.0, gear()), &written()).unwrap();
            assert!(matches!(kind, Coupled::Gear { .. }));
            assert_eq!(ratio_of(&kind), -2.0);
            assert_eq!(coupled, [1, 2]);
        }

        /// Gears turning the same way (an internal gear) keep their positive ratio.
        #[test]
        fn gears_turning_the_same_way_keep_a_positive_ratio() {
            let (kind, _) = coupling(&link(1, 2, 0.5, gear()), &written()).unwrap();
            assert_eq!(ratio_of(&kind), 0.5);
        }

        #[test]
        fn a_rack_is_coupled_pinion_first_in_radians_per_millimetre() {
            // 5 mm of rack per radian is 0.2 rad/mm, whichever joint drives; a rack moving against
            // the turn is the same ratio negated.
            for (l, want) in
                [(link(1, 3, 5.0, rack()), 0.2), (link(3, 1, 0.2, rack()), 0.2), (link(1, 3, -5.0, rack()), -0.2), (link(3, 1, -0.2, rack()), -0.2)]
            {
                let (kind, coupled) = coupling(&l, &written()).unwrap();
                assert!(matches!(kind, Coupled::RackPinion { .. }));
                assert!((ratio_of(&kind) - want).abs() < 1e-12, "{}", ratio_of(&kind));
                assert_eq!(coupled, [1, 3]);
            }
        }

        #[test]
        fn other_links_have_no_form() {
            let screw = Coupling::Screw { pitch: Size::Length(2.0), reverse: false };
            assert!(coupling(&link(1, 3, 1.0, screw), &written()).is_err());
            assert!(coupling(&link(1, 3, -2.0, gear()), &written()).is_err(), "a gear on a slider");
            assert!(coupling(&link(1, 4, -2.0, gear()), &written()).is_err(), "an unwritten joint");
            assert!(coupling(&link(1, 2, 0.0, gear()), &written()).is_err(), "a ratio of nothing");
            let plain = MotionLink { coupling: None, ..link(1, 2, -1.0, gear()) };
            assert!(coupling(&plain, &written()).is_err());
        }
    }
}
