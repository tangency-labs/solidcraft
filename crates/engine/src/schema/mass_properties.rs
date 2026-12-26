//! Contracts and result types for the commands in `cmd/mass_properties.rs`.
//!
//! The reply types are also the Rust API a dynamics solver reads (`Session::mass_properties`):
//! units are kg, mm and kg·mm² throughout.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Mass, centre of mass and inertia tensor of every occurrence of the design and of every rigid
/// group (occurrences joined by rigid joints, which move as one body), from each body's material
/// density. Read-only.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct AssemblyMassParams {
    /// Use the mass values saved with `component.physical_override` (a catalogue or weighed mass,
    /// optionally with its centre of mass and inertia) in place of, or added to, those worked out
    /// from each component's own bodies, for every occurrence at any depth. Also lists the bodies
    /// a total cannot weigh (`mass_complete`, `incomplete_mass_bodies`): an open body without a
    /// replacing override, which adds 0 kg, and any body on the Default material, whose density is
    /// a placeholder, which makes `mass_complete` false. Default false: the
    /// reply is the bodies' alone, as before.
    #[serde(default)]
    pub apply_overrides: Option<bool>,
    /// List an occurrence inside a subassembly that is placed more than once at each of its
    /// placements, by its `path`, so the subassembly weighs what it holds wherever it is placed.
    /// Default: false: such an occurrence is listed at the subassembly's first placement only,
    /// and a warning says so.
    #[serde(default)]
    pub every_placement: Option<bool>,
}

/// A body whose mass a total cannot count properly (only with `apply_overrides`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct IncompleteMassBody {
    /// The component that owns the body (0: the design).
    pub component: u64,
    pub body: String,
    /// Why: `open body: adds 0 kg` or `default material: its density is a placeholder`.
    pub reason: String,
}

/// The mass values applied to an occurrence's component (only with `apply_overrides`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct MassOverrideApplied {
    /// `replace` (the values stand for the component's own bodies) or `add` (they come on top).
    pub mode: String,
    /// `catalogue`, `weighed` or `computed`, when saved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// The saved reference text, when there is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference: Option<String>,
}

/// A placed coordinate frame in world coordinates (mm): its origin and its unit axes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct MassFrame {
    pub origin: [f64; 3],
    pub x: [f64; 3],
    pub y: [f64; 3],
    pub z: [f64; 3],
}

/// Mass, centre of mass and inertia tensor of one rigid body (or of several taken as one).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct RigidMass {
    /// Mass in kg.
    pub mass_kg: f64,
    /// Centre of mass in world coordinates, mm.
    pub center_of_mass_mm: [f64; 3],
    /// Centre of mass in the frame's coordinates, mm.
    pub center_of_mass_local_mm: [f64; 3],
    /// Inertia tensor about the centre of mass, world axes, kg·mm², row by row: the moments on
    /// the diagonal (Ixx = ∫ (y² + z²) dm …), the negated products of inertia off it
    /// (−∫ x y dm …), as URDF and most dynamics libraries take it. `null` when a closed body's
    /// inertia is unknown: a mesh body whose mesh does not close, or a failed exact integration
    /// (a warning names it).
    pub inertia_world_kg_mm2: Option<[[f64; 3]; 3]>,
    /// The same tensor in the frame's axes, kg·mm². `null` as above, or when the frame is
    /// scaled (its axes are not a rotation).
    pub inertia_local_kg_mm2: Option<[[f64; 3]; 3]>,
    /// Present only when `inertia_world_kg_mm2` is `null` because some closed bodies' meshes do
    /// not close (`inertia_omitted_bodies` on the occurrence or group names them): the tensor of
    /// the bodies whose inertia is known, in the same world axes, about the same point as the
    /// full tensor would be (this record's `center_of_mass_mm`, the centre of ALL the closed
    /// bodies, the omitted ones' mass included) and in the same units. It is not the tensor
    /// about the centre of mass of the known bodies alone, so that the full tensor is this one
    /// plus the omitted bodies' own terms about the same point. It is a lower bound of the
    /// truth, never the inertia: `inertia_world_kg_mm2` stays `null`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub partial_inertia_world_kg_mm2: Option<[[f64; 3]; 3]>,
    /// `partial_inertia_world_kg_mm2` in the frame's axes, kg·mm². Absent as it is, or when the
    /// frame is scaled.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub partial_inertia_local_kg_mm2: Option<[[f64; 3]; 3]>,
}

/// One body of an occurrence.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BodyMassEntry {
    /// The body's world name (matching `inspect.measure`: qualified with its occurrence path for
    /// further placements).
    pub name: String,
    /// Its physical material (the default material when none is assigned).
    pub material: String,
    pub density_g_cm3: f64,
    /// A closed solid: an open body (a surface) has no volume and adds no mass.
    pub closed: bool,
    /// Volume in mm³ and mass in kg, for a closed body only.
    pub volume_mm3: Option<f64>,
    pub mass_kg: Option<f64>,
}

/// One occurrence (0: the design's own bodies, which never move).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct OccurrenceMass {
    pub occurrence: u64,
    pub name: String,
    /// The component it places.
    pub component: u64,
    /// Occurrence ids from the top of the assembly down (empty for 0).
    pub path: Vec<u64>,
    /// Index of its rigid group in `groups`.
    pub group: usize,
    /// Grounded, or the design itself.
    pub fixed: bool,
    /// The occurrence's frame (its component's origin and axes as placed).
    pub frame: MassFrame,
    pub bodies: Vec<BodyMassEntry>,
    /// Bodies left out because they are not closed solids.
    pub open_bodies_skipped: usize,
    /// The closed bodies whose inertia is unknown (a mesh body whose mesh does not close, or a
    /// failed exact integration):
    /// they count in `mass`, but their inertia is unknown, which leaves `mass.inertia_*` `null`.
    /// Omitted when every closed body has one. `mass.partial_inertia_*` then holds the tensor
    /// of the others.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub inertia_omitted_bodies: Vec<String>,
    /// Its own bodies' totals in its frame; `null` when it holds no closed body.
    pub mass: Option<RigidMass>,
    /// With `apply_overrides`: the saved mass values `mass` was worked out with, when its
    /// component has them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mass_override: Option<MassOverrideApplied>,
}

/// Occurrences that move as one body.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct RigidGroupMass {
    /// Its index in `groups`.
    pub group: usize,
    /// The occurrences it holds, ascending (0: the design's own bodies).
    pub occurrences: Vec<u64>,
    /// Holds the design itself or a grounded occurrence: it does not move.
    pub fixed: bool,
    /// The occurrence whose frame `frame` is: 0 (world) for a fixed group holding the design,
    /// else the group's lowest occurrence id.
    pub frame_occurrence: u64,
    pub frame: MassFrame,
    /// Totals of all its occurrences in `frame` (parallel-axis theorem); `null` when massless.
    pub mass: Option<RigidMass>,
    /// The bodies (world names) of its occurrences whose inertia is unknown, as
    /// `inertia_omitted_bodies` on each occurrence: they leave `mass.inertia_*` `null`, and
    /// `mass.partial_inertia_*` holds the tensor of the others. Omitted when there are none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub inertia_omitted_bodies: Vec<String>,
}

/// What `assembly.mass_properties` returns.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AssemblyMassResult {
    /// Every occurrence, the design's own bodies (0) first, then by occurrence id. With
    /// `every_placement`, the further placements of the occurrences inside a component that is
    /// placed more than once follow, each with its `path`.
    pub occurrences: Vec<OccurrenceMass>,
    /// The rigid groups, in order of their lowest occurrence id.
    pub groups: Vec<RigidGroupMass>,
    /// Approximations made (open bodies, repeated subassemblies, scaled frames).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    /// With `apply_overrides`, present (false) only when a total leaves a body out or guesses its
    /// density: `incomplete_mass_bodies` lists them. Left out when every body is weighed, and
    /// without `apply_overrides`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mass_complete: Option<bool>,
    /// The bodies behind `mass_complete: false`, in model order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub incomplete_mass_bodies: Vec<IncompleteMassBody>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
