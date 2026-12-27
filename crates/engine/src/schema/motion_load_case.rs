//! Contract and result types for `motion.load_case` (`cmd/motion_load_case.rs`): the loads a
//! simulated motion puts on one part, for a structural solver.
//!
//! Units: mm, N, N·m, mm/s², rad/s, rad/s², s. Every vector is in the part's own axes (the axes of
//! its occurrence frame, which turn with it), every point is in the part's own coordinates, and a
//! force or moment is what the neighbour, the weight or an applied load puts ON the part.

use schemars::JsonSchema;
use serde::Serialize;

use crate::schema::motion_simulate::SimulateParams;
use crate::schema::types::IdOrName;

/// The loads one part carries during a simulated motion: every interface wrench (moving joints,
/// forces cut across rigid joints, springs and loads applied to the part), the weight and the
/// inertial loads, the worst instants and the envelope of each, and optionally how the wrench of
/// an interface splits over a group of bolts. Read-only: the design does not move.
#[derive(Debug, solidcraft_derive::DeserializePath, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct LoadCaseParams {
    /// The part (occurrence id or name) whose loads are wanted. It must be in a moving rigid group.
    pub occurrence: IdOrName,
    /// The run, with the inputs `motion.simulate` takes ({duration, step?, output_interval?,
    /// gravity?, integrator?, drives?, study?, forces?, use_joint_dynamics?, end_stops?,
    /// dampers?}). Its `output_path`, `summary_only` and `include_reactions` are not accepted here.
    pub simulation: SimulateParams,
    /// The rigid joints to cut (ids or names, as `joint.list` gives them; a rigid group's joints
    /// are named after the group). Each must touch the part: another is refused, and a repeat is
    /// cut once. Default: every rigid joint that ties the part to a neighbour in its rigid group.
    /// An empty list cuts none. Each cut gives the wrench the far side of the joint puts on the
    /// part, found by Newton-Euler equilibrium of the far side alone; a joint on a closed loop of
    /// rigid joints is statically indeterminate and is left out with a warning. A part tied to its
    /// group by nesting rather than a joint has that interface unreported: `balance.complete` is
    /// false, with a warning.
    pub rigid_joints: Option<Vec<IdOrName>>,
    /// Bolt groups: how the wrench of an interface splits over bolts (see `BoltGroupParam`).
    pub bolts: Option<Vec<BoltGroupParam>>,
    /// Return the wrench of every interface at every output instant (default false: the peaks and
    /// the envelope only). A file written with `output_path` always holds every instant.
    pub include_samples: Option<bool>,
    /// Also write the load case to this file (the files an agent may write only): JSON, the whole
    /// result with every instant, or CSV, one row per instant and interface (see `format`).
    pub output_path: Option<String>,
    /// "json" or "csv" (default: "csv" for a path ending in .csv, otherwise "json").
    pub format: Option<ExportFormat>,
}

/// A group of bolts at an interface. The interface wrench is distributed over the bolts as over a
/// rigid group of fasteners clamping two rigid plates: the plates stay rigid and plane, each bolt
/// has the same stiffness and no preload or prying is modelled. Axial: N/n plus bending, the
/// moment about the group's centroid shared as `M·y/Σy²` (the 2 × 2 form with the product term
/// when the group is not symmetric). Shear: in-plane force/n plus torsion, `T·r/Σr²` along the
/// perpendicular of each bolt's radius.
#[derive(Clone, Debug, solidcraft_derive::DeserializePath, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct BoltGroupParam {
    /// A name for the group in the result (default "bolts N").
    pub name: Option<String>,
    /// The interface: a joint (id or name) that is one of the interfaces of the result (a rigid cut
    /// or a moving joint). The bolts are in the plane through the joint's frame, normal to its z.
    pub interface: IdOrName,
    /// Bolt positions, world mm at the start of the run; each is projected onto the interface plane.
    pub positions: Option<Vec<[f64; 3]>>,
    /// Bolt parts seated at the interface (occurrence ids or names): the origin of each part's
    /// frame at the start is its position. A bolt farther than `seat_tolerance` from the interface
    /// plane is used all the same, with a warning.
    pub occurrences: Option<Vec<IdOrName>>,
    /// How far from the interface plane a seated bolt's origin may be, mm (default 1).
    pub seat_tolerance: Option<f64>,
}

/// The file format of `output_path`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, solidcraft_derive::DeserializePath, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ExportFormat {
    /// The result as JSON, every instant included.
    Json,
    /// One row per output instant and source, columns `time_s,source,name,fx,fy,fz,mx,my,mz`
    /// (forces in N, moments in N·m; a bolt row has its shear along x and y and its axial force
    /// along z, and no moments).
    Csv,
}

/// What an interface is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, solidcraft_derive::DeserializePath, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum InterfaceKind {
    /// A joint between the part's rigid group and another body (or the ground) that is solved:
    /// the constraint wrench plus what motors, joint springs and drives apply across it.
    MovingJoint,
    /// A rigid joint inside the part's rigid group, cut: the wrench of the far side on the part.
    RigidCut,
    /// A spring or a load applied to the part by the run's `forces`.
    AppliedLoad,
}

/// A force (N) and a moment (N·m) at one instant.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, solidcraft_derive::DeserializePath, JsonSchema)]
pub struct WrenchSample {
    /// s.
    pub time: f64,
    /// N, in the part's axes.
    pub force: [f64; 3],
    /// N·m about the interface's point, in the part's axes.
    pub moment: [f64; 3],
}

/// A face that carries an interface, as a joint origin names it (a persistent face name).
#[derive(Clone, Debug, PartialEq, Serialize, solidcraft_derive::DeserializePath, JsonSchema)]
pub struct FaceRef {
    /// "near" (the joint origin on the part's side of the interface) or "far" (the neighbour's).
    pub side: String,
    /// The occurrence the face belongs to.
    pub occurrence: u64,
    /// The face's persistent name.
    pub face: String,
    /// What the joint origin uses it for: "face" (the face itself), "end" (the face across the
    /// rim of a hole), "edge_face" (the face an edge origin lies on).
    pub role: String,
}

/// An interface's frame in the part's coordinates: where the wrench is referred to and its axes
/// (z is the joint's axis, the normal of the interface).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, solidcraft_derive::DeserializePath, JsonSchema)]
pub struct InterfaceFrame {
    /// mm.
    pub origin: [f64; 3],
    pub x: [f64; 3],
    pub y: [f64; 3],
    pub z: [f64; 3],
}

/// One instant that is worst by some measure.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, solidcraft_derive::DeserializePath, JsonSchema)]
pub struct Peak {
    /// s.
    pub time: f64,
    /// The measure at this instant: the force's size (N), the moment's size (N·m), or for the
    /// combined peak `|F|/max|F| + |M|/max|M|` over the run (0 to 2).
    pub score: f64,
    pub force: [f64; 3],
    pub moment: [f64; 3],
}

/// The worst instants of an interface.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, solidcraft_derive::DeserializePath, JsonSchema)]
pub struct InterfacePeaks {
    /// Largest force magnitude.
    pub max_force: Peak,
    /// Largest moment magnitude.
    pub max_moment: Peak,
    /// Largest of force and moment taken together (each over its own peak).
    pub combined: Peak,
}

/// The smallest and the largest value of one component over the run.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, solidcraft_derive::DeserializePath, JsonSchema)]
pub struct ComponentRange {
    pub min: f64,
    pub max: f64,
    /// s.
    pub time_of_min: f64,
    pub time_of_max: f64,
}

/// The min/max envelope of the six components of an interface wrench (N and N·m).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, solidcraft_derive::DeserializePath, JsonSchema)]
pub struct Envelope {
    pub fx: ComponentRange,
    pub fy: ComponentRange,
    pub fz: ComponentRange,
    pub mx: ComponentRange,
    pub my: ComponentRange,
    pub mz: ComponentRange,
}

/// One interface of the part and what it carries.
#[derive(Clone, Debug, PartialEq, Serialize, solidcraft_derive::DeserializePath, JsonSchema)]
pub struct Interface {
    /// A name for the interface: the joint's, or "spring 0" / "load 1" (the index in `forces`).
    pub name: String,
    pub kind: InterfaceKind,
    /// The joint's id (not for an applied load).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub joint: Option<u64>,
    /// The joint's kind ("rigid", "revolute", ...).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub joint_kind: Option<String>,
    /// The occurrence on the other side of the joint.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub other_occurrence: Option<u64>,
    /// The interface's frame; the wrench is referred to its origin. For an applied load the
    /// origin is the load's point at the start and the axes are the part's.
    pub frame: InterfaceFrame,
    /// The faces that carry the interface, where the joint origins name them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub faces: Vec<FaceRef>,
    pub peaks: InterfacePeaks,
    pub envelope: Envelope,
    /// The wrench at every output instant (with `include_samples`, and in files).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub samples: Vec<WrenchSample>,
}

/// The weight and the inertial loads of the part at one instant (d'Alembert: the loads that make
/// the interface wrenches balance).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, solidcraft_derive::DeserializePath, JsonSchema)]
pub struct InertialSample {
    /// s.
    pub time: f64,
    /// Gravity, mm/s², in the part's axes.
    pub gravity: [f64; 3],
    /// Acceleration of the part's centre of mass, mm/s², in the part's axes (the frame's linear
    /// acceleration).
    pub acceleration: [f64; 3],
    /// rad/s.
    pub angular_velocity: [f64; 3],
    /// rad/s² (the frame's angular acceleration).
    pub angular_acceleration: [f64; 3],
    /// m·g, N.
    pub weight: [f64; 3],
    /// −m·a, N.
    pub inertial_force: [f64; 3],
    /// −(I·α + ω×(I·ω)), N·m about the centre of mass.
    pub inertial_moment: [f64; 3],
}

/// The weight and the inertial loads over the run.
#[derive(Clone, Debug, PartialEq, Serialize, solidcraft_derive::DeserializePath, JsonSchema)]
pub struct InertialLoads {
    /// The weight's size, N.
    pub weight_n: f64,
    /// Largest acceleration of the centre of mass, mm/s², and when.
    pub max_acceleration: f64,
    pub time_of_max_acceleration: f64,
    /// Largest angular velocity, rad/s, and when.
    pub max_angular_velocity: f64,
    pub time_of_max_angular_velocity: f64,
    /// Largest angular acceleration, rad/s², and when.
    pub max_angular_acceleration: f64,
    pub time_of_max_angular_acceleration: f64,
    /// Largest inertial force, N, and when.
    pub max_inertial_force: f64,
    pub time_of_max_inertial_force: f64,
    /// Every output instant (with `include_samples`, and in files).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub samples: Vec<InertialSample>,
}

/// What one bolt carries at one instant.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, solidcraft_derive::DeserializePath, JsonSchema)]
pub struct BoltSample {
    /// s.
    pub time: f64,
    /// N along the interface's z: the force the bolt puts on the part, positive along z.
    pub axial: f64,
    /// N along the interface's x and y.
    pub shear: [f64; 2],
}

/// One bolt of a group.
#[derive(Clone, Debug, PartialEq, Serialize, solidcraft_derive::DeserializePath, JsonSchema)]
pub struct BoltLoad {
    pub index: usize,
    /// The bolt in the part's coordinates, mm (on the interface plane).
    pub position: [f64; 3],
    /// The bolt in the interface frame's x and y, mm, from the interface's origin.
    pub in_plane: [f64; 2],
    /// Smallest and largest axial force over the run, N, and when.
    pub min_axial: f64,
    pub time_of_min_axial: f64,
    pub max_axial: f64,
    pub time_of_max_axial: f64,
    /// Largest shear force magnitude, N, and when.
    pub max_shear: f64,
    pub time_of_max_shear: f64,
    /// Every output instant (with `include_samples`, and in files).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub samples: Vec<BoltSample>,
}

/// A bolt group's result.
#[derive(Clone, Debug, PartialEq, Serialize, solidcraft_derive::DeserializePath, JsonSchema)]
pub struct BoltGroupResult {
    pub name: String,
    /// The interface's name.
    pub interface: String,
    /// The group's centroid in the part's coordinates, mm.
    pub centroid: [f64; 3],
    /// False when the bolts cannot carry some bending (a line of bolts, or one bolt) at some instant.
    pub bending_carried: bool,
    /// False when the bolts cannot carry some torsion (one bolt) at some instant.
    pub torsion_carried: bool,
    pub bolts: Vec<BoltLoad>,
}

/// How well the part's loads balance.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, solidcraft_derive::DeserializePath, JsonSchema)]
pub struct Balance {
    /// Whether every interface of the part is in the result (no rigid cut left out), so that the
    /// weight, the inertial loads and the interface wrenches should sum to zero.
    pub complete: bool,
    /// Largest size of that sum over the run: a force (N) and a moment about the centre of mass
    /// (N·m). Near zero when `complete`; otherwise what the left-out interfaces carry.
    pub max_force_residual: f64,
    pub max_moment_residual: f64,
}

/// What `motion.load_case` returns.
#[derive(Clone, Debug, PartialEq, Serialize, solidcraft_derive::DeserializePath, JsonSchema)]
pub struct LoadCaseResult {
    /// The part.
    pub occurrence: u64,
    pub name: String,
    /// Its rigid group, as `assembly.mass_properties` numbers them.
    pub group: usize,
    pub mass_kg: f64,
    /// Centre of mass, mm, in the part's coordinates.
    pub center_of_mass: [f64; 3],
    /// Inertia tensor about the centre of mass in the part's axes, kg·mm².
    pub inertia_kg_mm2: [[f64; 3]; 3],
    /// Gravity of the run, mm/s², world.
    pub gravity: [f64; 3],
    /// The number of output instants.
    pub instants: usize,
    pub interfaces: Vec<Interface>,
    pub inertial: InertialLoads,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bolt_groups: Vec<BoltGroupResult>,
    pub balance: Balance,
    /// Integration steps taken.
    pub steps: usize,
    /// Largest residual of the joint equations at the output instants (mm, rad or unitless).
    pub max_constraint_error: f64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
    /// The file the load case was written to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_path: Option<String>,
}
