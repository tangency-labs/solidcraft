//! Mass, centre of mass and inertia tensor per occurrence and per rigid group (#9715): what a
//! multibody dynamics solver needs of each moving part.
//!
//! Bodies are measured as `component.properties` measures them (docs/assembly-properties.md):
//! volume and centre from the kernel's measurement, the inertia from how the welded export mesh
//! spreads that volume (`solidcraft_geom::inertia`), at the body's material density (the default
//! material's when none is assigned). Each body is measured once however often it is placed;
//! each placement moves its centre and turns its tensor, and an occurrence's bodies combine by
//! the parallel-axis theorem. An open body adds no mass and is counted.
//!
//! Rigid groups are the occurrences that move as one body: those an unsuppressed rigid joint
//! ties together, and a nested occurrence that no joint places with the occurrence it sits in
//! (the joint solver leaves it where its parent puts it). A group holding the design itself or
//! a grounded occurrence is fixed. Occurrences are taken where the joint solver places them, so
//! an occurrence inside a subassembly placed more than once is listed at the subassembly's first
//! placement (a warning says so). With `every_placement`, it is listed again for each further
//! placement, by its `path`, so the subassembly weighs what it holds wherever it is placed. A
//! further placement stands in the groups as the first one does: what a joint is on there is
//! not taken as one body with what it is inside. A design with more placements than the walk
//! of them takes is refused then, not weighed in part.
//! Inside a linked subassembly, the copy that a flexible occurrence's joints move is a group of
//! its own, and what they do not move belongs to the occurrence's group.

use solidcraft_geom::prelude::*;
use std::collections::{BTreeMap, HashMap, HashSet};

use cad_values::Vec3;
use serde_json::Value;
use solidcraft_doc::joints::{self, JointKind, MAX_JOINTS};
use solidcraft_doc::{
    Component, Document, IDENTITY, MAX_PLACEMENT_DEPTH, MAX_PLACEMENTS, MassGapReason, Mat, ModelState, Occurrence, OverrideMode, PhysicalOverride,
    WorldNames, apply_point, mat_inverse, mat_mul,
};
use solidcraft_geom::inertia::{self, Tensor3};

use super::CommandSpec;
use crate::params::bad;
use crate::schema::mass_properties::{
    AssemblyMassParams, AssemblyMassResult, BodyMassEntry, IncompleteMassBody, MassFrame, MassOverrideApplied, OccurrenceMass, RigidGroupMass,
    RigidMass,
};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

const CMD: &str = "assembly.mass_properties";
const CONTRACT: TypedContract<AssemblyMassParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[CommandSpec::new(CMD, "Mass Properties", crate::checked!("assembly.mass_properties", run))
    .icon("measure")
    .noundo()
    .contract(&CONTRACT)
    .output(output_schema_for::<AssemblyMassResult>)
    .params(
        "every_placement?: bool (default false: an occurrence inside a subassembly placed more than once is listed at the \
         subassembly's first placement only, with a warning; true: at each of its placements, by its path, in the \
         groups as at the first; refused for a design of 100000 placements or more); apply_overrides?: bool (default false: the \
         bodies' mass alone, as before; true: a component with mass values saved by component.physical_override (replace: they \
         stand for its own bodies; add: they come on top) counts by them at every depth, with its centre of mass and inertia when \
         given; a replacing mass saved for a linked subassembly's own component, whose parts are weighed on their own, is left out \
         with a warning) → occurrences: \
         [{occurrence (0: the design's own bodies), name, component, path, group, fixed, frame \
         {origin, x, y, z}, bodies: [{name, material, density_g_cm3, closed, volume_mm3, mass_kg}], open_bodies_skipped, mass, \
         mass_override? (with apply_overrides: {mode, source?, reference?})}], \
         groups: [{group, occurrences, fixed, frame_occurrence, frame, mass}] (occurrences an unsuppressed rigid joint ties \
         together, and a nested occurrence no joint places with its parent; fixed: holds the design or a grounded occurrence), \
         warnings, mass_complete?: false and incomplete_mass_bodies?: [{component, body, reason}] (with apply_overrides, only when an \
         open body without a replacing override adds 0 kg or a body is made of the default material). mass: {mass_kg, \
         center_of_mass_mm (world), center_of_mass_local_mm, inertia_world_kg_mm2, \
         inertia_local_kg_mm2 (about the centre of mass, in world and frame axes; integrated on the exact surfaces, a mesh \
         body's summed over its triangles; null when a closed body's inertia is unknown (a mesh body whose mesh does not \
         close, or a failed exact integration, named in warnings) and no replacing override gives the inertia, then the \
         occurrence or group lists inertia_omitted_bodies and, unless a saved mass of it leaves its inertia unknown, \
         partial_inertia_world_kg_mm2 and partial_inertia_local_kg_mm2 hold the tensor of the other bodies about the same \
         centre)} or null when massless. Read-only; pending \
         moves count; each body at its material's density (the default material's when none is assigned)",
    )];

/// One rigid body's mass properties: mass (kg), centre of mass (mm, world) and the inertia
/// tensor about it (kg·mm², world axes; `None` when a closed body's inertia is unknown: a mesh
/// body whose mesh did not close, or a failed exact integration).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MassBody {
    pub mass: f64,
    pub center: Vec3,
    pub inertia: Option<Tensor3>,
}

impl MassBody {
    pub fn is_finite(&self) -> bool {
        self.mass.is_finite() && self.center.is_finite() && self.inertia.is_none_or(|i| i.iter().flatten().all(|x| x.is_finite()))
    }

    /// Bodies taken as one: the masses add, the centre is mass-weighted, and each tensor moves to
    /// the common centre by the parallel-axis theorem. The tensor is `None` when any part's is.
    /// `None` when the total mass is not positive or a value is not finite.
    pub fn combine(parts: &[MassBody]) -> Option<MassBody> {
        let mass: f64 = parts.iter().map(|p| p.mass).sum();
        if !(mass > 0.0 && mass.is_finite()) {
            return None;
        }
        let center = parts.iter().fold(Vec3::ZERO, |acc, p| acc + p.center * p.mass) * (1.0 / mass);
        let inertia = parts.iter().try_fold([[0.0f64; 3]; 3], |sum, p| {
            let i = inertia::shifted(&p.inertia?, p.mass, p.center - center);
            Some([0, 1, 2].map(|r| [0, 1, 2].map(|k| sum[r][k] + i[r][k])))
        });
        let out = MassBody { mass, center, inertia };
        out.is_finite().then_some(out)
    }
}

/// The 3 × 3 linear part of a placement, row by row (`Mat` is column-major).
fn linear(m: &Mat) -> Tensor3 {
    [0, 1, 2].map(|i| [0, 1, 2].map(|j| m[j][i]))
}

fn transpose(a: &Tensor3) -> Tensor3 {
    [0, 1, 2].map(|i| [0, 1, 2].map(|j| a[j][i]))
}

fn det3(a: &Tensor3) -> f64 {
    a[0][0] * (a[1][1] * a[2][2] - a[1][2] * a[2][1]) - a[0][1] * (a[1][0] * a[2][2] - a[1][2] * a[2][0])
        + a[0][2] * (a[1][0] * a[2][1] - a[1][1] * a[2][0])
}

/// The rotation (or reflection) a placement's axes make, when they are orthonormal.
fn rotation(m: &Mat) -> Option<Tensor3> {
    let a = linear(m);
    let ata = inertia::transformed(&[[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]], &transpose(&a));
    let ok = (0..3).all(|i| (0..3).all(|j| (ata[i][j] - if i == j { 1.0 } else { 0.0 }).abs() <= 1e-9));
    ok.then_some(a)
}

fn xyz(v: Vec3) -> [f64; 3] {
    [v.x, v.y, v.z]
}

fn frame_of(m: &Mat) -> MassFrame {
    let axis = |k: usize| {
        let v = Vec3::new(m[k][0], m[k][1], m[k][2]);
        let len = v.len();
        xyz(if len > 0.0 && len.is_finite() { v * (1.0 / len) } else { v })
    };
    MassFrame { origin: [m[3][0], m[3][1], m[3][2]], x: axis(0), y: axis(1), z: axis(2) }
}

/// A world [`MassBody`] as the frame `m` sees it. `partial` is, when `b.inertia` is unknown, the
/// tensor of the parts whose inertia is known, about `b.center` (see [`known_inertia_about`]).
fn rigid_mass(b: &MassBody, m: &Mat, partial: Option<Tensor3>) -> RigidMass {
    let local = mat_inverse(m).map(|inv| apply_point(&inv, b.center)).unwrap_or(b.center);
    // Rᵀ I R: a world tensor in the frame's axes.
    let in_frame = |i: Tensor3| rotation(m).map(|r| inertia::transformed(&i, &transpose(&r)));
    RigidMass {
        mass_kg: b.mass,
        center_of_mass_mm: xyz(b.center),
        center_of_mass_local_mm: xyz(local),
        inertia_world_kg_mm2: b.inertia,
        inertia_local_kg_mm2: b.inertia.and_then(in_frame),
        partial_inertia_world_kg_mm2: partial,
        partial_inertia_local_kg_mm2: partial.and_then(in_frame),
    }
}

/// The tensor, about `point`, of the parts whose own inertia is known (each moved there by the
/// parallel-axis theorem), skipping the others. `None` when no part's is known or a value is not
/// finite. About `point` = the centre of all the parts, this is what the full tensor would be
/// without the unknown parts' terms.
fn known_inertia_about(parts: &[MassBody], point: Vec3) -> Option<Tensor3> {
    let mut sum = [[0.0f64; 3]; 3];
    let mut any = false;
    for p in parts {
        let Some(own) = p.inertia else { continue };
        let moved = inertia::shifted(&own, p.mass, p.center - point);
        sum = [0, 1, 2].map(|r| [0, 1, 2].map(|k| sum[r][k] + moved[r][k]));
        any = true;
    }
    (any && sum.iter().flatten().all(|x| x.is_finite())).then_some(sum)
}

/// Union-find over occurrence indices; the lower index roots a group, so the design (index 0)
/// roots its own.
struct Groups(Vec<usize>);

impl Groups {
    fn root(&self, mut i: usize) -> usize {
        // Bounded: each step goes to a lower index.
        for _ in 0..self.0.len() {
            match self.0.get(i) {
                Some(&parent) if parent != i => i = parent,
                _ => break,
            }
        }
        i
    }
    fn join(&mut self, a: usize, b: usize) {
        let (ra, rb) = (self.root(a), self.root(b));
        if let Some(slot) = self.0.get_mut(ra.max(rb)) {
            *slot = ra.min(rb);
        }
    }
}

/// World transform and canonical occurrence path (top down), as `joints::occurrence_world` walks them.
fn occurrence_world_and_path(occ: u64, occ_by_id: &HashMap<u64, &Occurrence>, first_occ_by_comp: &HashMap<u64, &Occurrence>) -> (Mat, Vec<u64>) {
    let mut world = IDENTITY;
    let mut path = Vec::new();
    let mut cur = occ_by_id.get(&occ).copied();
    for _ in 0..1000 {
        let Some(o) = cur else { break };
        world = mat_mul(&o.transform, &world);
        path.push(o.id);
        if o.parent == 0 {
            break;
        }
        cur = first_occ_by_comp.get(&o.parent).copied();
    }
    path.reverse();
    (world, path)
}

fn out_of_range() -> EngineError {
    bad(CMD, "mass properties exceed supported numeric range")
}

/// What a mass report may do beyond weighing the bodies.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MassOptions {
    /// Count a component with saved mass values (`component.physical_override`) by them, and
    /// list the bodies a total cannot weigh. Off: the bodies' mass alone, as every reply before.
    pub apply_overrides: bool,
    /// List an occurrence inside a subassembly placed more than once at each of its placements
    /// (`every_placement`), not at the first one only.
    pub every_placement: bool,
}

/// The warning for a linked subassembly's component whose replacing mass values are left out
/// ([`Document::mass_values_of`]).
pub(crate) fn ignored_override(component: &str) -> String {
    format!(
        "`{component}` keeps the components of its linked design, which are weighed on their own: its replacing mass override is left out, as it would count them twice. Give the mass to its parts here, or use mode add for what comes on top (overrides inside the linked design affect reports run on that design)"
    )
}

/// The warning for a component whose saved inertia no body can have ([`Document::impossible_inertias`]),
/// as the robot exports word it.
pub(crate) fn impossible_inertia(component: &str) -> String {
    format!("the inertia of `{component}` is not physically possible: check its mass override")
}

/// How a [`MassGapReason`] reads in a reply.
pub(crate) fn gap_reason(reason: MassGapReason) -> &'static str {
    match reason {
        MassGapReason::Open => "open body: adds 0 kg",
        MassGapReason::DefaultMaterial => "default material: its density is a placeholder",
    }
}

impl Session {
    /// Mass, centre of mass and inertia of every occurrence and rigid group of the design, as
    /// `assembly.mass_properties` returns them (kg, mm, kg·mm²), pending moves included.
    pub fn mass_properties(&self) -> Result<AssemblyMassResult> {
        self.mass_properties_with(MassOptions::default())
    }

    /// [`Self::mass_properties`]. With `every_placement`, an occurrence inside a subassembly
    /// placed more than once is listed at each of its placements, not at the first one only.
    pub fn mass_properties_listing(&self, every_placement: bool) -> Result<AssemblyMassResult> {
        self.mass_properties_with(MassOptions { every_placement, ..MassOptions::default() })
    }

    /// [`Self::mass_properties`] with `options`.
    pub fn mass_properties_with(&self, options: MassOptions) -> Result<AssemblyMassResult> {
        let mut doc = self.doc.active_assembly().into_owned();
        for occurrence in &mut doc.occurrences {
            if let Some(transform) = self.pending_moves.get(&occurrence.id) {
                occurrence.transform = *transform;
            }
        }
        let state = self.model.state();
        assembly_with(&doc, &state, options)
    }
}

/// What mass values saved for a component make of the mass its own bodies give, in the world
/// frame `world` (kg, mm, kg·mm²). Replace: the saved mass at the saved centre (else the bodies',
/// else the component's origin), with the saved inertia (kg m², along the component's axes) or the
/// bodies' scaled to the saved mass; unknown when it has neither. Add: the saved mass as one more
/// body, a point mass unless it has an inertia, centred as above. `None` when a value is not finite.
/// `mass_scale` is the mass unit asked for in kg (1 for kg and kg·mm², 1000 for the g and g·mm² of
/// `component.properties`); `computed` is in that unit too.
pub(super) fn overridden(o: &PhysicalOverride, mode: OverrideMode, computed: Option<MassBody>, world: &Mat, mass_scale: f64) -> Option<MassBody> {
    let center = match (o.com, computed) {
        (Some([x, y, z]), _) => apply_point(world, Vec3::new(x, y, z)),
        (None, Some(c)) => c.center,
        (None, None) => apply_point(world, Vec3::ZERO),
    };
    let mass = o.mass * mass_scale;
    // kg m² to kg mm² (and g mm²), from the component's axes to the world's (a scaled frame has
    // no tensor).
    let given: Option<Tensor3> = o.inertia.and_then(|[xx, yy, zz, xy, xz, yz]| {
        let local = [[xx, xy, xz], [xy, yy, yz], [xz, yz, zz]].map(|row| row.map(|x| x * 1e6 * mass_scale));
        rotation(world).map(|r| inertia::transformed(&local, &r))
    });
    let out = match mode {
        OverrideMode::Replace => {
            let spread = match (o.inertia, computed) {
                (Some(_), _) => given,
                (None, Some(c)) if c.mass > 0.0 => c.inertia.map(|i| i.map(|row| row.map(|x| x * mass / c.mass))),
                (None, _) => None,
            };
            MassBody { mass, center, inertia: spread }
        }
        OverrideMode::Add => {
            let added = MassBody { mass, center, inertia: if o.inertia.is_some() { given } else { Some([[0.0; 3]; 3]) } };
            match computed {
                Some(c) => MassBody::combine(&[c, added])?,
                None => added,
            }
        }
    };
    out.is_finite().then_some(out)
}

/// A body measured once: closed, and if so its volume (mm³), centre (mm) and spread, all in its
/// component's frame before its offset.
struct Shape {
    closed: bool,
    volume: f64,
    centroid: Vec3,
    gyration: Option<Tensor3>,
    measure_error: Option<String>,
    inertia_error: Option<String>,
}

/// Every placement of the design ([`Document::placements`]), for a listing that must have them
/// all. That walk gives up past [`MAX_PLACEMENTS`] placements and goes no deeper than
/// [`MAX_PLACEMENT_DEPTH`] levels, without a word, and what is listed from part of a design
/// weighs part of it: an error when the walk stopped at either.
fn all_placements(doc: &Document) -> Result<Vec<(u64, Vec<u64>, Mat)>> {
    let all = doc.placements();
    // The design itself is the first entry, so more entries than the limit is where the walk
    // gives up. A branch is left at the depth limit when what stands there places something.
    let cut_short = all.len() > MAX_PLACEMENTS
        || all.iter().any(|(component, path, _)| path.len() > MAX_PLACEMENT_DEPTH && doc.occurrences.iter().any(|o| o.parent == *component));
    if cut_short {
        return Err(bad(
            CMD,
            format!(
                "the design has more placements than `every_placement` lists ({MAX_PLACEMENTS} or more, or more than {} levels deep): leave it out to list each occurrence at its first placement",
                MAX_PLACEMENT_DEPTH + 1
            ),
        ));
    }
    Ok(all)
}

/// [`Session::mass_properties_listing`] of a document and its evaluated state.
pub fn assembly(doc: &Document, state: &ModelState, every_placement: bool) -> Result<AssemblyMassResult> {
    assembly_with(doc, state, MassOptions { every_placement, ..MassOptions::default() })
}

/// [`assembly`] with `options`. A component's saved mass values apply at every placement of it,
/// whatever its depth in the assembly: each occurrence is weighed by its own component, so a
/// linked part's override counts in every subassembly that places it.
pub fn assembly_with(doc: &Document, state: &ModelState, options: MassOptions) -> Result<AssemblyMassResult> {
    let every_placement = options.every_placement;
    if doc.occurrences.len() >= MAX_PLACEMENTS {
        return Err(bad(CMD, format!("assembly exceeds {MAX_PLACEMENTS} occurrences")));
    }
    let mut warnings = Vec::new();
    // Index 0 is the design itself; then the occurrences by id, each at its first placement
    // (through the first occurrence of each component above it, where joints place it); then,
    // when asked for, the further placements of the occurrences inside a component that is
    // placed more than once, so that such a component weighs what it holds wherever it is placed.
    let mut ids: Vec<u64> = doc.occurrences.iter().map(|o| o.id).filter(|id| *id != 0).collect();
    ids.sort_unstable();
    ids.dedup();
    ids.insert(0, 0);
    let index: HashMap<u64, usize> = ids.iter().enumerate().map(|(i, id)| (*id, i)).collect();
    let mut occ_by_id: HashMap<u64, &Occurrence> = HashMap::with_capacity(doc.occurrences.len());
    let mut first_occ_by_comp: HashMap<u64, &Occurrence> = HashMap::new();
    let mut occ_count_by_comp: HashMap<u64, usize> = HashMap::new();
    let mut has_children: HashSet<u64> = HashSet::new();
    for o in &doc.occurrences {
        occ_by_id.entry(o.id).or_insert(o);
        first_occ_by_comp.entry(o.component).or_insert(o);
        *occ_count_by_comp.entry(o.component).or_default() += 1;
        has_children.insert(o.parent);
    }
    // The path each occurrence is listed at (through the first occurrence of each component above
    // it, where joints place it) and where the world shows it, a flexible occurrence's copies
    // included.
    let mut paths: Vec<Vec<u64>> =
        ids.iter().map(|id| if *id == 0 { Vec::new() } else { occurrence_world_and_path(*id, &occ_by_id, &first_occ_by_comp).1 }).collect();
    let mut worlds: Vec<Mat> = ids.iter().map(|id| if *id == 0 { IDENTITY } else { joints::occurrence_world(doc, *id) }).collect();
    let mut further: HashMap<Vec<u64>, usize> = HashMap::new();
    if every_placement && doc.occurrences.iter().any(|o| o.parent != 0) {
        for (_, path, world) in all_placements(doc)? {
            let Some(first) = path.last().and_then(|last| index.get(last)).copied() else { continue };
            if paths.get(first) == Some(&path) {
                continue;
            }
            further.insert(path.clone(), ids.len());
            ids.push(path.last().copied().unwrap_or(0));
            paths.push(path);
            worlds.push(world);
        }
    }
    if !every_placement {
        for c in doc.components.iter().filter(|c| has_children.contains(&c.id)) {
            let copies = occ_count_by_comp.get(&c.id).copied().unwrap_or(0);
            if copies > 1 {
                warnings.push(format!(
                    "`{}` is placed {copies} times: the occurrences inside it are listed at its first placement only, where joints place them",
                    c.name
                ));
            }
        }
    }
    // The entry of the placement at `path`.
    let entry = |paths: &[Vec<u64>], path: &[u64]| -> Option<usize> {
        let first = path.last().and_then(|last| index.get(last)).copied().filter(|at| paths.get(*at).is_some_and(|own| own.as_slice() == path));
        first.or_else(|| further.get(path).copied())
    };

    let mut groups = Groups((0..ids.len()).collect());
    // A rigid group holds its parts as rigid joints would.
    let all = doc.joints_with_rigid_groups();
    let live: Vec<_> = all.iter().filter(|j| !j.suppressed).take(MAX_JOINTS).collect();
    // What each joint side moves with: its occurrence; inside a linked subassembly, the copy
    // that a flexible occurrence's joints move, or the subassembly's occurrence.
    let inside = if doc.links.is_empty() { Vec::new() } else { doc.sides_inside(&live.iter().flat_map(|j| [&j.a, &j.b]).collect::<Vec<_>>()) };
    let anchor = |k: usize, side: &joints::JointOrigin| -> Option<usize> {
        match inside.get(k).copied().unwrap_or(joints::Inside::Outside) {
            joints::Inside::Outside => index.get(&side.occurrence).copied(),
            joints::Inside::With { top } => index.get(&top).copied(),
            joints::Inside::Moved { inner, .. } => {
                let mut full = occurrence_world_and_path(side.occurrence, &occ_by_id, &first_occ_by_comp).1;
                full.extend(&side.inside);
                let cut = full.iter().position(|id| *id == inner)?;
                entry(&paths, full.get(..=cut)?)
            }
            joints::Inside::Elsewhere { .. } => None,
        }
    };
    let anchors: Vec<(Option<usize>, Option<usize>)> = live.iter().enumerate().map(|(k, j)| (anchor(2 * k, &j.a), anchor(2 * k + 1, &j.b))).collect();
    let mut jointed: HashSet<usize> = anchors.iter().flat_map(|(a, b)| [*a, *b]).flatten().collect();
    for (j, (a, b)) in live.iter().zip(&anchors) {
        if j.kind == JointKind::Rigid
            && let (Some(a), Some(b)) = (*a, *b)
        {
            groups.join(a, b);
        }
    }
    // Listed at every placement, what a joint is on at one placement is on that joint wherever
    // it is placed again: the joint solver places a component's occurrences once, and every
    // placement of the component shows them so. A joint side names the last occurrences of
    // its placement (the occurrence it is on; inside a flexible occurrence, that one down to the
    // copy its joints move), and the further placements of the same thing end in those too.
    // Without this a further placement would be one rigid body with what it is inside, whatever
    // joints move its parts.
    if !further.is_empty() {
        let mut ending: HashMap<u64, Vec<usize>> = HashMap::new();
        for (at, path) in paths.iter().enumerate() {
            if let Some(last) = path.last() {
                ending.entry(*last).or_default().push(at);
            }
        }
        // How many occurrences at the end of entry `at`'s placement joint side `k` names.
        let named = |k: usize, at: usize| -> usize {
            let path = paths.get(at).map_or(&[][..], Vec::as_slice);
            match inside.get(k).copied().unwrap_or(joints::Inside::Outside) {
                joints::Inside::Moved { top, .. } => path.iter().rposition(|id| *id == top).map_or(path.len(), |from| path.len() - from),
                _ => 1,
            }
        };
        // The entries whose placements end as entry `at`'s does in its last `tail` occurrences:
        // that entry, and the same thing wherever it is placed again.
        let placed_as = |at: usize, tail: usize| -> Vec<usize> {
            let Some(end) = paths.get(at).and_then(|path| path.get(path.len().saturating_sub(tail)..)) else { return Vec::new() };
            let Some(last) = end.last() else { return Vec::new() };
            ending.get(last).into_iter().flatten().copied().filter(|other| paths.get(*other).is_some_and(|path| path.ends_with(end))).collect()
        };
        for (k, (j, (a, b))) in live.iter().zip(&anchors).enumerate() {
            let sides = [(2 * k, *a), (2 * k + 1, *b)].map(|(side, at)| at.map(|at| (at, named(side, at))));
            for (at, tail) in sides.iter().flatten() {
                jointed.extend(placed_as(*at, *tail));
            }
            // A rigid joint ties its sides together at each placement of what holds them both.
            if j.kind == JointKind::Rigid
                && let [Some((a, tail_a)), Some((b, tail_b))] = sides
                && let (Some(first_a), Some(first_b)) = (paths.get(a), paths.get(b))
            {
                let shared = first_a.iter().zip(first_b).take_while(|(x, y)| x == y).count();
                let (Some(below_a), Some(below_b), Some(end_b)) =
                    (first_a.get(shared..), first_b.get(shared..), first_b.get(first_b.len().saturating_sub(tail_b)..))
                else {
                    continue;
                };
                for again in placed_as(a, tail_a) {
                    // The placement of what holds both sides that this one is under.
                    let Some(holder) = paths.get(again).and_then(|path| path.strip_suffix(below_a)) else { continue };
                    let there: Vec<u64> = holder.iter().chain(below_b).copied().collect();
                    if let Some(mate) = entry(&paths, &there).filter(|mate| paths.get(*mate).is_some_and(|path| path.ends_with(end_b))) {
                        groups.join(again, mate);
                    }
                }
            }
        }
    }
    // A placement no joint is on moves with the placement it is inside.
    for (child, path) in paths.iter().enumerate().skip(1) {
        if path.len() < 2 || jointed.contains(&child) {
            continue;
        }
        if let Some(parent) = path.get(..path.len() - 1).and_then(|above| entry(&paths, above)) {
            groups.join(child, parent);
        }
    }

    // Each placed body measured once, on worker threads.
    let owners = doc.model_body_components(state);
    let world_names = WorldNames::new(doc, state);
    let placed: HashSet<u64> = ids.iter().map(|id| if *id == 0 { 0 } else { occ_by_id.get(id).map_or(u64::MAX, |o| o.component) }).collect();
    // A body left out of the mass (`body.mass`) is not measured and not listed: it adds nothing.
    let adds_mass = |i: usize| state.bodies.get(i).is_some_and(|b| doc.adds_mass(&b.name));
    let measured: Vec<usize> = (0..state.bodies.len()).filter(|i| adds_mass(*i) && owners.get(*i).is_some_and(|c| placed.contains(c))).collect();
    let mut bodies_by_comp: HashMap<u64, Vec<usize>> = HashMap::new();
    for (k, &owner) in owners.iter().enumerate().filter(|(k, _)| adds_mass(*k)) {
        bodies_by_comp.entry(owner).or_default().push(k);
    }
    let shapes = solidcraft_kernel::map_on_threads(&measured, 16, |&i| -> Shape {
        let Some(body) = state.bodies.get(i) else {
            return Shape {
                closed: false,
                volume: 0.0,
                centroid: Vec3::ZERO,
                gyration: None,
                measure_error: Some("body index out of range".into()),
                inertia_error: None,
            };
        };
        let closed = body.is_closed();
        if !closed {
            return Shape { closed, volume: 0.0, centroid: Vec3::ZERO, gyration: None, measure_error: None, inertia_error: None };
        }
        let sheet = state.surface_sheets.iter().find(|sheet| sheet.body == body.definition_name() && !sheet.perforations.is_empty());
        let volume_centroid: Result<(f64, Vec3)> = if sheet.is_some() {
            super::inspect::measure_body(body, Some(state)).map(|measured| (measured.volume, measured.centroid))
        } else {
            solidcraft_kernel::measure_mass(&body.body).map(|measured| (measured.volume, measured.centroid)).map_err(EngineError::from)
        };
        let (volume, centroid) = match volume_centroid {
            Ok(pair) => pair,
            Err(err) => {
                return Shape {
                    closed: false,
                    volume: 0.0,
                    centroid: Vec3::ZERO,
                    gyration: None,
                    measure_error: Some(err.to_string()),
                    inertia_error: None,
                };
            }
        };
        let (gyration, inertia_error) = match solidcraft_io::inertia_properties(&body.body) {
            Ok(Some(mut moments)) => {
                if let Some(sheet) = sheet {
                    match sheet.correct_perforation_mass_properties(&mut moments, &IDENTITY) {
                        Ok(()) => (moments.gyration(), None),
                        Err(err) => (None, Some(err.to_string())),
                    }
                } else {
                    (moments.gyration(), None)
                }
            }
            Ok(None) => (None, None),
            Err(err) => (None, Some(err.to_string())),
        };
        Shape { closed, volume, centroid, gyration, measure_error: None, inertia_error }
    });
    let mut shape: BTreeMap<usize, Shape> = BTreeMap::new();
    for (i, s) in measured.into_iter().zip(shapes) {
        shape.insert(
            i,
            s.unwrap_or_else(|| Shape {
                closed: false,
                volume: 0.0,
                centroid: Vec3::ZERO,
                gyration: None,
                measure_error: Some("measuring this body failed".into()),
                inertia_error: None,
            }),
        );
    }

    // Only a call that applies overrides looks at the components' saved mass values.
    let component_by_id: HashMap<u64, &Component> =
        if options.apply_overrides { doc.components.iter().map(|c| (c.id, c)).collect() } else { HashMap::new() };
    if options.apply_overrides {
        warnings.extend(doc.ignored_replacing_masses().map(|c| ignored_override(&c.name)));
        let placed: HashSet<u64> = ids.iter().filter_map(|id| occ_by_id.get(id)).map(|o| o.component).collect();
        warnings.extend(doc.impossible_inertias().filter(|c| placed.contains(&c.id)).map(|c| impossible_inertia(&c.name)));
    }
    let mut occurrences = Vec::with_capacity(ids.len());
    let mut totals: Vec<Option<MassBody>> = Vec::with_capacity(ids.len());
    // Per occurrence, its bodies whose inertia is known taken as one (all of them when none is
    // unknown): what a rigid group's partial inertia is made of.
    let mut known_totals: Vec<Option<MassBody>> = Vec::with_capacity(ids.len());
    for (i, &id) in ids.iter().enumerate() {
        let (world, path) = (worlds.get(i).copied().unwrap_or(IDENTITY), paths.get(i).cloned().unwrap_or_default());
        let (component, name, fixed) = if id == 0 {
            (0, doc.name.clone(), true)
        } else {
            // Every id came from `doc.occurrences`, so the occurrence is there.
            let o = occ_by_id.get(&id).copied();
            o.map_or((u64::MAX, String::new(), false), |o| (o.component, o.name.clone(), o.grounded))
        };
        if world.iter().flatten().any(|x| !x.is_finite()) {
            return Err(out_of_range());
        }
        let record = component_by_id.get(&component).copied();
        let values = record.and_then(|c| doc.mass_values_of(c));
        // Values that replace the bodies' mass make what the bodies lack (an open body, an
        // unknown inertia) beside the point.
        let replaced = matches!(values, Some((_, OverrideMode::Replace)));
        let (mut bodies, mut parts, mut skipped) = (Vec::new(), Vec::new(), 0);
        // Closed bodies whose inertia is unknown (they still count in the mass and the centre).
        let mut omitted: Vec<String> = Vec::new();
        for k in bodies_by_comp.get(&component).into_iter().flatten().copied() {
            let Some(body) = state.bodies.get(k) else { continue };
            let Some(s) = shape.get(&k) else { continue };
            let density = doc.density(&body.name);
            let mut entry = BodyMassEntry {
                name: world_names.name(&body.name, component, &path),
                material: doc.body_material(&body.name),
                density_g_cm3: density,
                closed: s.closed,
                ..BodyMassEntry::default()
            };
            if s.closed {
                let at = doc.model_body_offset(body).map_or(world, |offset| mat_mul(&world, offset));
                let l = linear(&at);
                let volume = s.volume * det3(&l).abs();
                // g/cm³ × mm³ is mg; kg is 1e-6 of that.
                let mass = volume * density * 1e-6;
                let inertia = s.gyration.map(|g| inertia::from_gyration(&inertia::transformed(&g, &l), mass));
                let part = MassBody { mass, center: apply_point(&at, s.centroid), inertia };
                if !(part.is_finite() && volume.is_finite()) {
                    return Err(out_of_range());
                }
                // Only a saved inertia makes the bodies' unknown one beside the point: the body is
                // then neither warned about nor omitted.
                if inertia.is_none() && !(replaced && values.is_some_and(|(o, _)| o.inertia.is_some())) {
                    omitted.push(entry.name.clone());
                    if let Some(err) = &s.inertia_error {
                        warnings.push(format!("body `{}`: could not compute inertia ({err})", entry.name));
                    } else {
                        warnings.push(format!("body `{}`: its mesh does not close, so its inertia is unknown", entry.name));
                    }
                }
                parts.push(part);
                entry.volume_mm3 = Some(volume);
                entry.mass_kg = Some(mass);
            } else {
                skipped += 1;
                if replaced {
                    // Its component's saved mass stands for it.
                } else if let Some(err) = &s.measure_error {
                    warnings.push(format!("body `{}` could not be measured ({err}): it adds no mass", entry.name));
                } else {
                    warnings.push(format!("body `{}` is not a closed solid: it adds no mass", entry.name));
                }
            }
            bodies.push(entry);
        }
        let computed = MassBody::combine(&parts);
        if computed.is_none() && parts.iter().map(|p| p.mass).sum::<f64>() > 0.0 {
            return Err(out_of_range());
        }
        let (total, mass_override) = match values {
            Some((o, mode)) => {
                let total = overridden(&o, mode, computed, &world, 1.0).ok_or_else(out_of_range)?;
                let (source, reference) = record.map_or((None, None), Component::mass_provenance);
                let applied = MassOverrideApplied {
                    mode: mode.as_str().to_string(),
                    source: source.map(|s| s.as_str().to_string()),
                    reference: reference.map(str::to_string),
                };
                (Some(total), Some(applied))
            }
            None => (computed, None),
        };
        if total.is_some() && rotation(&world).is_none() {
            warnings.push(format!("`{name}` is scaled: its inertia in its own axes is left out"));
        }
        // The bodies whose inertia is known, as one body (its tensor about its own centre), and
        // their tensor about the whole occurrence's centre of mass: the `partial_inertia`. Saved
        // mass values that leave the inertia unknown (a replacing mass without an inertia, or an
        // addition) are not the bodies' own terms, so no tensor of its bodies completes the total:
        // such an occurrence has no partial tensor.
        let known: Vec<MassBody> =
            if omitted.is_empty() || values.is_some() { Vec::new() } else { parts.iter().filter(|p| p.inertia.is_some()).copied().collect() };
        let partial = total.filter(|_| !omitted.is_empty() && values.is_none()).and_then(|t| known_inertia_about(&known, t.center));
        known_totals.push(if omitted.is_empty() { total } else { MassBody::combine(&known) });
        totals.push(total);
        occurrences.push(OccurrenceMass {
            occurrence: id,
            name,
            component,
            path,
            group: i,
            fixed,
            frame: frame_of(&world),
            bodies,
            open_bodies_skipped: skipped,
            inertia_omitted_bodies: omitted,
            mass: total.map(|t| rigid_mass(&t, &world, partial)),
            mass_override,
        });
    }

    // What a total leaves out or guesses, only for a call that asked to apply overrides: the
    // reply of a design that is complete, or of a call that did not ask, gains no key.
    let mut incomplete_mass_bodies = Vec::new();
    if options.apply_overrides {
        let listed: HashSet<u64> = occurrences.iter().map(|o| o.component).collect();
        incomplete_mass_bodies = doc
            .mass_gaps(state, |c| listed.contains(&c))
            .into_iter()
            .map(|g| IncompleteMassBody { component: g.component, body: g.body, reason: gap_reason(g.reason).to_string() })
            .collect();
    }
    let mass_complete = (!incomplete_mass_bodies.is_empty()).then_some(false);

    // Groups in order of their lowest occurrence id (their union-find root).
    let mut by_root: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for i in 0..occurrences.len() {
        by_root.entry(groups.root(i)).or_default().push(i);
    }
    let mut out_groups = Vec::with_capacity(by_root.len());
    for (g, members) in by_root.values().enumerate() {
        let fixed = members.iter().any(|&m| occurrences.get(m).is_some_and(|o| o.fixed));
        let frame_occurrence = members.first().and_then(|&m| ids.get(m)).copied().unwrap_or(0);
        let world = members.first().and_then(|&m| worlds.get(m)).copied().unwrap_or(IDENTITY);
        let parts: Vec<MassBody> = members.iter().filter_map(|&m| totals.get(m).copied().flatten()).collect();
        let total = MassBody::combine(&parts);
        if total.is_none() && !parts.is_empty() {
            return Err(out_of_range());
        }
        for &m in members {
            if let Some(o) = occurrences.get_mut(m) {
                o.group = g;
            }
        }
        // Bodies of its occurrences whose inertia is unknown; the tensor of the others, about the
        // group's centre of mass, is the partial inertia.
        let omitted: Vec<String> =
            members.iter().filter_map(|&m| occurrences.get(m)).flat_map(|o| o.inertia_omitted_bodies.iter().cloned()).collect();
        // Nor has a group holding an occurrence whose saved mass values leave its inertia unknown:
        // over a body whose inertia is unknown, or over no closed body at all (a replacing mass
        // without an inertia, which `known_inertia_about` would skip in silence).
        let completable = members.iter().all(|&m| {
            occurrences.get(m).is_none_or(|o| {
                o.mass_override.is_none()
                    || (o.inertia_omitted_bodies.is_empty() && totals.get(m).copied().flatten().is_some_and(|t| t.inertia.is_some()))
            })
        });
        let partial = total.filter(|_| !omitted.is_empty() && completable).and_then(|t| {
            let known: Vec<MassBody> = members.iter().filter_map(|&m| known_totals.get(m).copied().flatten()).collect();
            known_inertia_about(&known, t.center)
        });
        out_groups.push(RigidGroupMass {
            group: g,
            occurrences: members.iter().filter_map(|&m| ids.get(m).copied()).collect::<std::collections::BTreeSet<u64>>().into_iter().collect(),
            fixed,
            frame_occurrence,
            frame: frame_of(&world),
            mass: total.map(|t| rigid_mass(&t, &world, partial)),
            inertia_omitted_bodies: omitted,
        });
    }
    Ok(AssemblyMassResult { occurrences, groups: out_groups, warnings, mass_complete, incomplete_mass_bodies, param_warnings: Vec::new() })
}

/// `assembly.mass_properties`: reads `every_placement` and `apply_overrides` and replies with what
/// `Session::mass_properties_with` works out.
fn run(s: &mut Session, p: &Value) -> Result<Value> {
    let every_placement = match p.get("every_placement") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(every)) => *every,
        Some(_) => return Err(bad(CMD, "`every_placement` must be true or false")),
    };
    let apply_overrides = crate::params::apply_overrides(CMD, p)?;
    let r = s.mass_properties_with(MassOptions { apply_overrides, every_placement })?;
    serde_json::to_value(r).map_err(|e| EngineError::Other(e.to_string()))
}

#[cfg(test)]
#[path = "mass_properties_tests.rs"]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests;

#[cfg(test)]
#[path = "mass_override_tests.rs"]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod override_tests;
