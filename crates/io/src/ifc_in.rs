//! IFC files (IFC2X3, IFC4, IFC4X3) as bodies under the building's storeys, with the building
//! model they show.
//!
//! The whole file comes in: extrusions, breps, face sets, mapped shapes and boolean results, with
//! every element's openings cut out of it and its surface styles as the bodies' looks. An element
//! is one body, or one for each of its looks (a window's frame and its glass); a storey is a
//! component, and so is an element that has parts or several bodies.
//!
//! [`IfcBodies::Meshes`] makes every body a mesh: the same thing a glTF file gives, a mesh
//! feature with a component plan and looks. [`IfcBodies::Solids`] makes what is a single straight
//! extrusion (a wall, a slab, a beam, a column) an exact solid, its openings cut by the kernel,
//! and hands those over as a STEP file for an Import feature beside the mesh feature, as a KiCad
//! board's substrate is; whatever the kernel can't build that way stays a mesh. Either way the
//! bodies are the same and have the same names: what its openings cut in two is two bodies.
//!
//! The model ([`solidcraft_ifc::IfcModel`]) keeps what the file says beyond shape: the spatial
//! structure and each element's class, GlobalId, material, layers, property sets and
//! quantities. Its elements name the bodies made here.
//!
//! The file is untrusted, as every import's: the reader reports what it leaves out, and a body
//! the kernel refuses is skipped with a warning.

use std::collections::HashSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use solidcraft_doc::appearance::Look;
use solidcraft_doc::{IDENTITY, MeshData};
use solidcraft_geom::prelude::*;
use solidcraft_ifc::sweep::{Frame, Region, Ring, Sweep};
use solidcraft_ifc::{Extrusion, IfcModel, Shape, Watch};
use solidcraft_kernel::api::{Loop2, Plane, Region2, Vec2, Vec3};
use solidcraft_kernel::{Body, BoolOp};

use crate::gltf_in::{MeshPlan, PlanPlace};
use crate::{IoError, MeshFeature, Result};

/// Most warnings kept; the rest are counted.
const MAX_WARNINGS: usize = 1_000;
/// The least opacity a body is shown in: what the file makes wholly clear (an air gap) would
/// be a body no one can see or pick.
const FAINTEST: f64 = 0.1;
/// Most threads the bodies of a file are built on.
const BUILD_THREADS: usize = 16;
/// How far a mesh made of an exact solid may stand off it (mm): a round hole of 16 mm is some
/// twenty sides.
const MESH_CHORD: f64 = 0.1;
/// Most bodies of a file built as exact solids. The kernel reads no more than
/// [`solidcraft_kernel::IMPORT_MAX_BODIES`] bodies of a STEP file and leaves out the rest, and an
/// exact solid takes some tens of times what its mesh does to build; in a larger file the first
/// solids in the file's order are exact and the others are meshes. Some room is left over for
/// the pieces an opening cuts a body into.
const MOST_SOLIDS: usize = 8_000;
const _: () = assert!(MOST_SOLIDS < solidcraft_kernel::IMPORT_MAX_BODIES);
/// How many bodies are built, or put together, between one report of the work and the next.
const PROGRESS_EVERY: usize = 64;

/// Is this an IFC file (`.ifc`, any case)?
pub fn is_ifc_path(path: &str) -> bool {
    std::path::Path::new(path).extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("ifc"))
}

/// What an IFC file's elements are made as.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum IfcBodies {
    /// Every body a triangle mesh.
    #[default]
    Meshes,
    /// Straight extrusions as exact solids, everything else as meshes.
    Solids,
}

impl IfcBodies {
    /// By the name commands take: `mesh` or `brep`.
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "mesh" => Some(Self::Meshes),
            "brep" => Some(Self::Solids),
            _ => None,
        }
    }
}

/// An exact solid of an IFC import, in the order of [`IfcImport::step`]'s bodies.
#[derive(Clone, Debug, PartialEq)]
pub struct IfcSolid {
    pub name: String,
    /// The component it goes into, as [`MeshPlan::bodies`] says for a mesh body.
    pub slot: Option<usize>,
    pub look: Option<Look>,
}

/// An IFC file read for import.
pub struct IfcImport {
    /// The MeshImport feature: the bodies that are meshes.
    pub feature: MeshFeature,
    /// The storeys and assemblies as components, and where the mesh bodies go.
    pub plan: MeshPlan,
    /// Each mesh body's look (`None`: the file gives it none).
    pub looks: Vec<Option<Look>>,
    /// The exact solids as a STEP file; `None` when there are none.
    pub step: Option<String>,
    /// What each solid of `step` is, in its order.
    pub solids: Vec<IfcSolid>,
    /// The building model, its elements naming the bodies above.
    pub model: IfcModel,
}

/// What a body of the file is made as: exact solids, or meshes; the pieces its openings leave
/// of it, each a body of its own (a wall a doorway cuts through is two).
#[derive(Default)]
struct Made {
    solids: Vec<Body>,
    meshes: Vec<solidcraft_ifc::Mesh>,
    /// Why it is a mesh, where it was to be a solid.
    refused: Option<String>,
    warnings: Vec<String>,
}

/// One body of the file, built. An extrusion with openings is cut by the kernel: as an exact
/// solid when solids are asked for, and for a mesh when the reader's own triangles are not
/// whole (many round holes in a thin profile are more than it cuts cleanly).
fn make(body: &solidcraft_ifc::Body, how: IfcBodies, limit: f64) -> Made {
    let mut made = Made::default();
    let (extrusion, openings) = match &body.shape {
        Shape::Mesh(mesh) => {
            made.meshes.push(mesh.clone());
            return made;
        }
        Shape::Solid { extrusion, openings } => (extrusion, openings),
    };
    let own = |warnings: &mut Vec<String>| {
        let mesh = body.shape.mesh(&body.name, warnings);
        match solidcraft_ifc::mend::solids(&mesh) {
            Ok(pieces) => (pieces, true),
            Err(why) => {
                warnings.push(format!("{}: shell contact could not be verified: {why}; shells kept separate", body.name));
                (solidcraft_ifc::mend::islands(&mesh), false)
            }
        }
    };
    match how {
        IfcBodies::Solids => match solid(extrusion, openings, limit) {
            Ok(pieces) => made.solids = pieces,
            Err(reason) => {
                made.refused = Some(reason);
                made.meshes = own(&mut made.warnings).0;
            }
        },
        IfcBodies::Meshes => {
            let mut said = Vec::new();
            let (meshes, contact_verified) = own(&mut said);
            let whole = said.is_empty() && meshes.iter().all(|mesh| mesh.is_empty() || solidcraft_ifc::mend::shown_closed(mesh));
            let exact = if whole || !contact_verified {
                None
            } else {
                solid(extrusion, openings, limit).ok().and_then(|pieces| pieces.iter().map(triangles_of).collect::<Option<Vec<_>>>())
            };
            match exact {
                Some(pieces) => made.meshes = pieces,
                None => {
                    made.meshes = meshes;
                    made.warnings = said;
                }
            }
        }
    }
    made.meshes.retain(|mesh| !mesh.is_empty());
    // The pieces in one order whichever they are, so that each has the same name either way.
    if made.solids.len() > 1 {
        let places: Vec<f64> = made
            .solids
            .iter()
            .map(|piece| solidcraft_kernel::measure(piece).map_or(0.0, |m| place_of([m.centroid.x, m.centroid.y, m.centroid.z])))
            .collect();
        made.solids = in_order(std::mem::take(&mut made.solids), &places);
    }
    if made.meshes.len() > 1 {
        let places: Vec<f64> = made.meshes.iter().map(|piece| place_of(piece.middle())).collect();
        made.meshes = in_order(std::mem::take(&mut made.meshes), &places);
    }
    made
}

/// Where a piece lies, as one number to put pieces in order by: its centre of mass along a
/// line that runs square to no axis, so pieces side by side along any of them differ.
fn place_of(centre: [f64; 3]) -> f64 {
    centre[0] + 0.754_877_666_2 * centre[1] + 0.569_840_290_9 * centre[2]
}

/// `pieces` by their `places`, least first.
fn in_order<T>(pieces: Vec<T>, places: &[f64]) -> Vec<T> {
    let mut placed: Vec<(f64, T)> = places.iter().copied().zip(pieces).collect();
    placed.sort_by(|a, b| a.0.total_cmp(&b.0));
    placed.into_iter().map(|(_, piece)| piece).collect()
}

/// A solid as a closed mesh, at the fineness a design shows it in; `None` when its triangles do
/// not close.
fn triangles_of(body: &Body) -> Option<solidcraft_ifc::Mesh> {
    let solidcraft_geom::Mesh { positions, triangles, .. } = body.mesh(&solidcraft_kernel::MeshTolerance::chord(MESH_CHORD)).ok()?;
    let mesh = solidcraft_ifc::Mesh::new(positions.iter().map(|p| [p.x, p.y, p.z]).collect(), triangles);
    let joined = solidcraft_ifc::mend::join(&[mesh]);
    solidcraft_ifc::mend::shown_closed(&joined).then_some(joined)
}

/// The watch over an import, as the IFC reader takes it: the kernel's (the Cancel of the window
/// that waits, and the bar it fills), when the import is watched at all. All the steps of an
/// import fill one bar, [`WHOLE`] long, each its share of it ([`share`]).
struct Watched {
    watch: Option<Arc<dyn solidcraft_kernel::watch::Watch>>,
    /// Whether some bodies are built as solids, which take most of the time they are built in:
    /// as asked until the file's bodies are known, then whether any of them can be one.
    solids: AtomicBool,
}

/// The length of the bar, in steps.
const WHOLE: usize = 1_000;

/// Where each step of an import lies on the bar, from where it starts to where it ends. The
/// shares are what the steps took on large files: for 70 MB of building services (61 000
/// bodies) 1.2 s to parse, 4 s to read the elements, 32 s to shape them, 2 s to build the
/// meshes and 2 s to finish; as solids, 86 s to build 8000 of them, and 3 s to write them as
/// STEP, which the bar does not count.
fn share(stage: &str, solids: bool) -> (usize, usize) {
    match (stage, solids) {
        ("parsing", false) => (0, 60),
        ("importing", false) => (60, 170),
        ("shapes", false) => (170, 870),
        ("building", false) => (870, 970),
        (_, false) => (970, WHOLE - 1),
        ("parsing", true) => (0, 30),
        ("importing", true) => (30, 80),
        ("shapes", true) => (80, 380),
        ("building", true) => (380, 920),
        (_, true) => (920, 940),
    }
}

impl solidcraft_ifc::Watch for Watched {
    fn cancelled(&self) -> bool {
        self.watch.as_ref().is_some_and(|watch| watch.cancelled())
    }

    fn progress(&self, stage: &'static str, done: usize, total: usize) {
        let Some(watch) = &self.watch else { return };
        let (from, to) = share(stage, self.solids.load(Ordering::Relaxed));
        // In 64 bits: what is parsed is counted in bytes, which would not fit a 32-bit product.
        let along = (to - from) as u64 * done.min(total) as u64 / total.max(1) as u64;
        watch.progress("reading", from + along as usize, WHOLE);
    }
}

/// The error an import its watch stopped ends with.
fn stopped() -> IoError {
    IoError::Invalid(solidcraft_ifc::CANCELLED.into())
}

/// How many bodies of a file are made as exact solids, and how many solids go to the kernel as
/// one STEP file ([`MOST_SOLIDS`] and what the kernel reads of one).
#[derive(Clone, Copy)]
struct Caps {
    built: usize,
    kept: usize,
}

/// Why a mesh cannot be a mesh body of a design: it lies further out than a design holds, or the
/// kernel refuses it.
fn refusal(mesh: &solidcraft_ifc::Mesh, limit: f64) -> Option<String> {
    let (positions, triangles) = (mesh.positions(), mesh.triangles());
    if !positions.iter().flatten().all(|c| c.is_finite() && c.abs() <= limit) {
        return Some("it lies further from the origin than a design holds".into());
    }
    let positions: Vec<Vec3> = positions.iter().map(|&[x, y, z]| Vec3::new(x, y, z)).collect();
    solidcraft_kernel::mesh_body(&positions, triangles).err().map(|e| e.to_string())
}

/// A mesh as a mesh body of a design.
fn mesh_data(name: String, mesh: &solidcraft_ifc::Mesh, look: Option<&Look>) -> MeshData {
    let (positions, triangles) = (mesh.positions(), mesh.triangles());
    MeshData {
        name,
        positions: positions.iter().flatten().copied().collect(),
        triangles: triangles.iter().flatten().copied().collect(),
        color: look.map(Look::rgb),
        corner_normals: Default::default(),
    }
}

/// Read an IFC file as bodies with its storeys as components, and the building model.
///
/// What a window shows of the work is the bar of the kernel's watch, when there is one
/// ([`solidcraft_kernel::watch`]); its Cancel stops the work at its next step, the error being
/// [`solidcraft_ifc::CANCELLED`].
pub fn read_ifc(bytes: &[u8], file: &str, bodies: IfcBodies) -> Result<IfcImport> {
    read_capped(bytes, file, bodies, Caps { built: MOST_SOLIDS, kept: solidcraft_kernel::IMPORT_MAX_BODIES })
}

fn read_capped(bytes: &[u8], file: &str, bodies: IfcBodies, caps: Caps) -> Result<IfcImport> {
    let _span = solidcraft_profile::span("import", "read_ifc");
    let watch = Watched { watch: solidcraft_kernel::watch::current(), solids: AtomicBool::new(bodies == IfcBodies::Solids) };
    let text = String::from_utf8_lossy(bytes);
    let built = solidcraft_ifc::build_watched(&text, &watch).map_err(IoError::Invalid)?;
    let solidcraft_ifc::Built { mut model, slots, bodies: shapes, issues: mut warnings } = built;

    let mut plan = MeshPlan::default();
    for (slot, place) in slots.iter().enumerate() {
        plan.slots.push(place.name.clone());
        plan.places.push(PlanPlace { slot, parent: place.parent, transform: IDENTITY, name: None });
    }

    let limit = solidcraft_doc::point_cloud::MAX_COORD;
    // How each body is built: as asked, but only the first `caps.built` of the bodies that could
    // be solids are; the others are meshes.
    let mut could_be = 0;
    let jobs: Vec<(&solidcraft_ifc::Body, IfcBodies)> = shapes
        .iter()
        .map(|body| match (bodies, &body.shape) {
            (IfcBodies::Solids, Shape::Solid { .. }) => {
                could_be += 1;
                (body, if could_be <= caps.built { IfcBodies::Solids } else { IfcBodies::Meshes })
            }
            _ => (body, bodies),
        })
        .collect();
    watch.solids.store(could_be > 0, Ordering::Relaxed);
    if could_be > caps.built {
        warnings.push(format!(
            "{could_be} bodies could be built as solids: the first {} are, the other {} are meshes",
            caps.built,
            could_be - caps.built
        ));
    }
    // Each body is built on its own, so they are built side by side.
    let built = AtomicUsize::new(0);
    let made = solidcraft_kernel::map_on_threads(&jobs, BUILD_THREADS, |&(body, how)| {
        if watch.cancelled() {
            return Made::default();
        }
        let made = make(body, how, limit);
        let done = built.fetch_add(1, Ordering::Relaxed) + 1;
        if done.is_multiple_of(PROGRESS_EVERY) {
            watch.progress("building", done, jobs.len());
        }
        made
    });
    if watch.cancelled() {
        return Err(stopped());
    }
    let mut taken: HashSet<String> = shapes.iter().map(|body| body.name.clone()).collect();
    let (mut meshes, mut looks) = (Vec::new(), Vec::new());
    let mut exact: Vec<(Body, IfcSolid)> = Vec::new();
    let mut dropped: HashSet<String> = HashSet::new();
    // Solids the kernel could not build, which are meshes instead: how many, and the first's reason.
    let mut refused: (usize, Option<String>) = (0, None);
    for (at, (body, made)) in shapes.iter().zip(made).enumerate() {
        if at.is_multiple_of(PROGRESS_EVERY) {
            if watch.cancelled() {
                return Err(stopped());
            }
            watch.progress("finishing", at, shapes.len());
        }
        let solidcraft_ifc::Body { name, slot, look, element, .. } = body;
        let Some(Made { solids, meshes: triangles, refused: why, warnings: said }) = made else {
            warnings.push(format!("{name}: building it failed; left out"));
            dropped.insert(name.clone());
            continue;
        };
        warnings.extend(said);
        if let Some(reason) = why {
            refused.0 += 1;
            refused.1.get_or_insert_with(|| format!("{name}: {reason}"));
        }
        let look = look.as_ref().map(look_of);
        // The first piece under the body's name, the others under names of their own.
        let mut names: Vec<String> = Vec::new();
        let mut next = |taken: &mut HashSet<String>| {
            let mut called = name.clone();
            let mut n = names.len() + 1;
            while n > 1 {
                called = format!("{name} ({n})");
                n = if taken.insert(called.clone()) { 0 } else { n + 1 };
            }
            names.push(called.clone());
            called
        };
        for solid in solids {
            exact.push((solid, IfcSolid { name: next(&mut taken), slot: *slot, look: look.clone() }));
        }
        let mut left_out = false;
        for mesh in triangles {
            if let Some(reason) = refusal(&mesh, limit) {
                warnings.push(format!("{name}: {reason}; left out"));
                left_out = true;
                continue;
            }
            meshes.push(mesh_data(next(&mut taken), &mesh, look.as_ref()));
            looks.push(look.clone());
            plan.bodies.push(*slot);
        }
        match names.split_first() {
            None => {
                if !left_out {
                    warnings.push(format!("{name}: its openings left nothing of it"));
                }
                dropped.insert(name.clone());
            }
            Some((_, more)) => add_pieces(&mut model, *element, name, more),
        }
    }
    // The solids past what the kernel reads of one STEP file are meshes after all.
    let spare = exact.split_off(caps.kept.min(exact.len()));
    if !spare.is_empty() {
        warnings.push(format!("{} solids are meshes: a STEP file holds no more than {} bodies", spare.len(), caps.kept));
    }
    for (body, IfcSolid { name, slot, look }) in spare {
        let reason = match triangles_of(&body) {
            Some(mesh) => match refusal(&mesh, limit) {
                Some(reason) => reason,
                None => {
                    meshes.push(mesh_data(name, &mesh, look.as_ref()));
                    looks.push(look);
                    plan.bodies.push(slot);
                    continue;
                }
            },
            None => "its triangles do not close".to_string(),
        };
        warnings.push(format!("{name}: {reason}; left out"));
        dropped.insert(name);
    }
    if meshes.is_empty() && exact.is_empty() {
        return Err(IoError::Invalid("the IFC file has no geometry this import reads".into()));
    }
    if let (count, Some(first)) = refused {
        warnings.push(format!("{count} bodies are meshes: they could not be built as solids (the first, {first})"));
    }
    forget_bodies(&mut model, &dropped);

    let path = std::path::Path::new(file);
    let name = path.file_stem().map(|s| s.to_string_lossy().trim().to_string()).filter(|s| !s.is_empty()).unwrap_or_else(|| "IFC".into());
    let file_name = path.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| file.to_string());
    let step = if exact.is_empty() {
        None
    } else {
        if watch.cancelled() {
            return Err(stopped());
        }
        Some(step_of(&exact, &name)?)
    };
    let solids = exact.into_iter().map(|(_, solid)| solid).collect();

    if warnings.len() > MAX_WARNINGS {
        let more = warnings.len() - MAX_WARNINGS;
        warnings.truncate(MAX_WARNINGS);
        warnings.push(format!("{more} more IFC warnings omitted"));
    }
    let body_names = meshes.iter().map(|m: &MeshData| m.name.clone()).collect();
    Ok(IfcImport {
        feature: MeshFeature { name, body_names, kind: solidcraft_doc::FeatureKind::MeshImport { file: file_name, meshes }, warnings },
        plan,
        looks,
        step,
        solids,
        model,
    })
}

/// A look of the file as a design keeps one.
fn look_of(look: &solidcraft_ifc::Look) -> Look {
    let called = label(&look.name);
    Look::imported(look.rgb, look.opacity.clamp(FAINTEST, 1.0), (!called.is_empty()).then_some(called.as_str()))
}

/// A look's name as a design keeps one: no control characters, not long.
fn label(name: &str) -> String {
    name.chars().filter(|c| !c.is_control()).take(120).collect::<String>().trim().to_string()
}

/// The solids as one STEP file, each under its name and in its colour.
fn step_of(exact: &[(Body, IfcSolid)], name: &str) -> Result<String> {
    let exports: Vec<solidcraft_kernel::ExportBody<'_>> = exact
        .iter()
        .map(|(body, solid)| solidcraft_kernel::ExportBody { name: solid.name.clone(), body, color: solid.look.as_ref().map(Look::rgb) })
        .collect();
    let header = solidcraft_kernel::StepHeader { file_name: format!("{name}.step"), organization: "SolidCraft".into(), ..Default::default() };
    let step = solidcraft_kernel::step_export_bodies(&exports, &header)
        .map_err(|e| IoError::Invalid(format!("the IFC file's solids could not be written: {e}; open it as meshes")))?;
    if step.len() > crate::MAX_STEP_BYTES {
        return Err(IoError::Invalid(format!(
            "the IFC file's solids exceed the STEP size limit ({} MB); open it as meshes",
            crate::MAX_STEP_BYTES >> 20
        )));
    }
    Ok(step)
}

/// An element's extrusion as exact solids: the pieces the openings that reach it leave of it
/// (none, when they leave nothing).
///
/// Openings that run through the same slab of space (a row of holes punched through a
/// profile's web) are taken out together, as one tool ([`solidcraft_ifc::sweep::slabs`]): each
/// cut goes over the whole body, so a thousand holes one by one are a thousand passes over a
/// body that grows with each.
fn solid(extrusion: &Extrusion, openings: &[Extrusion], limit: f64) -> std::result::Result<Vec<Body>, String> {
    let mut body = prism(extrusion, limit)?;
    for slab in solidcraft_ifc::sweep::slabs(extrusion, openings)? {
        let tools = Swept::of(&slab);
        let whole = tools.together().and_then(|tool| cut(&body, &tool).ok());
        body = match whole {
            Some(Some(left)) => left,
            Some(None) => return Ok(Vec::new()),
            // What cannot be one tool (holes that touch each other) goes one by one.
            None => {
                let mut left = body;
                for region in &tools.regions {
                    let hole = tools.one(region)?;
                    match cut(&left, &hole)? {
                        Some(rest) => left = rest,
                        None => return Ok(Vec::new()),
                    }
                }
                left
            }
        };
    }
    body.lumps().map_err(|e| e.to_string())
}

fn cut(body: &Body, tool: &Body) -> std::result::Result<Option<Body>, String> {
    solidcraft_kernel::guard("IFC opening", || solidcraft_kernel::boolean(body, tool, BoolOp::Cut)).map_err(|e| e.to_string())
}

/// A sweep ([`solidcraft_ifc::sweep::Sweep`]) as the kernel takes one: an element's prism, or the
/// openings swept through one slab of space.
struct Swept {
    /// The plane its profiles are drawn on, and how far along its normal they run.
    plane: Plane,
    start: f64,
    end: f64,
    /// The profiles, on that plane.
    regions: Vec<Region2>,
}

impl Swept {
    fn of(sweep: &Sweep) -> Self {
        let Sweep { frame: Frame { origin, x, y }, start, end, regions } = sweep;
        let point = |&[a, b, c]: &[f64; 3]| Vec3::new(a, b, c);
        let plane = Plane { origin: point(origin), x: point(x), y: point(y) };
        Swept { plane, start: *start, end: *end, regions: regions.iter().map(region_of).collect() }
    }

    /// All of them as one tool; `None` when there is one only, or the kernel will not make
    /// one of them.
    fn together(&self) -> Option<Body> {
        (self.regions.len() > 1).then(|| solidcraft_kernel::extrude_planar_regions(&self.plane, &self.regions, self.start, self.end).ok()).flatten()
    }

    fn one(&self, region: &Region2) -> std::result::Result<Body, String> {
        let mut bodies =
            solidcraft_kernel::guard("IFC opening", || solidcraft_kernel::extrude(&self.plane, std::slice::from_ref(region), self.start, self.end))
                .map_err(|e| e.to_string())?;
        match (bodies.pop(), bodies.is_empty()) {
            (Some(body), true) => Ok(body),
            _ => Err("an opening's profile is not one region".into()),
        }
    }
}

/// A region of a profile as the kernel's.
fn region_of(region: &Region) -> Region2 {
    Region2 { outer: loop_of(&region.outer), holes: region.holes.iter().map(loop_of).collect() }
}

/// A ring of a profile as the kernel's loop: a circle is one curve, so a round hole is one
/// cylinder, not a prism of many sides.
fn loop_of(ring: &Ring) -> Loop2 {
    match ring {
        Ring::Circle { centre, radius, counter_clockwise } => {
            let circle = Loop2::circle(Vec2::new(centre[0], centre[1]), *radius);
            if *counter_clockwise { circle } else { circle.reversed() }
        }
        Ring::Polygon(points) => Loop2::polygon(&points.iter().map(|p| Vec2::new(p[0], p[1])).collect::<Vec<_>>()),
    }
}

/// A straight extrusion as a prism ([`solidcraft_ifc::sweep::prism`]): its profile, on the plane
/// its placement gives, swept along that plane's normal (or against it, for one extruded
/// downwards).
fn prism(extrusion: &Extrusion, limit: f64) -> std::result::Result<Body, String> {
    let Swept { plane, start, end, regions } = Swept::of(&solidcraft_ifc::sweep::prism(extrusion, limit)?);
    let mut bodies =
        solidcraft_kernel::guard("IFC extrusion", || solidcraft_kernel::extrude(&plane, &regions, start, end)).map_err(|e| e.to_string())?;
    match (bodies.pop(), bodies.is_empty()) {
        (Some(body), true) => Ok(body),
        _ => Err("its profile is not one region".into()),
    }
}

/// The pieces a body came in as, beyond the first: the element it shows is shown by them too,
/// each in the look the body has.
fn add_pieces(model: &mut IfcModel, element: usize, body: &str, more: &[String]) {
    let Some(element) = model.elements.get_mut(element).filter(|_| !more.is_empty()) else { return };
    if element.bodies.is_empty() {
        element.bodies.push(element.source.clone());
    }
    let Some(at) = element.bodies.iter().position(|known| known == body) else { return };
    let look = element.looks.get(at).cloned();
    for (k, name) in more.iter().enumerate() {
        element.bodies.insert(at + 1 + k, name.clone());
        if let Some(look) = &look {
            element.looks.insert(at + 1 + k, look.clone());
        }
    }
}

/// Bodies that were left out are no longer what their elements are shown as. An element that
/// loses all of them stays, without a shape.
fn forget_bodies(model: &mut IfcModel, dropped: &HashSet<String>) {
    if dropped.is_empty() {
        return;
    }
    for element in &mut model.elements {
        element.cavity_bodies.retain(|name| !dropped.contains(name));
        if element.bodies.is_empty() {
            // Its one body is known by its source: without it, it is bound to none.
            if dropped.contains(&element.source) {
                element.source.clear();
                element.looks.clear();
            }
            continue;
        }
        if element.bodies.iter().all(|body| !dropped.contains(body)) {
            continue;
        }
        let looks: Vec<Option<solidcraft_ifc::Look>> = (0..element.bodies.len()).map(|at| element.look_of_body(at).cloned()).collect();
        let (bodies, looks): (Vec<String>, Vec<Option<solidcraft_ifc::Look>>) =
            std::mem::take(&mut element.bodies).into_iter().zip(looks).filter(|(body, _)| !dropped.contains(body)).unzip();
        element.looks = if looks.iter().all(Option::is_none) { Vec::new() } else { looks };
        element.source = bodies.first().cloned().unwrap_or_default();
        // One body under the element's source needs no list.
        element.bodies = if bodies.len() > 1 { bodies } else { Vec::new() };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcraft_ifc::{Element, ElementClass, ExportElement, ExportInput, GlobalId, IfcVersion, Placement, Storey};

    /// A wall 4 m long, 200 mm thick and 3 m high, standing on the XY plane.
    fn wall() -> Extrusion {
        Extrusion {
            profile: vec![[0.0, 0.0], [4000.0, 0.0], [4000.0, 200.0], [0.0, 200.0]],
            holes: Vec::new(),
            analytic_rings: Vec::new(),
            depth_mm: 3000.0,
            direction: [0.0, 0.0, 1.0],
            placement: Placement::default(),
        }
    }

    /// A window opening 1 m wide and 1 m high through the wall, 1 m above its foot: extruded
    /// across the wall, from in front of it to behind it.
    fn opening() -> Extrusion {
        Extrusion {
            profile: vec![[1000.0, 1000.0], [2000.0, 1000.0], [2000.0, 2000.0], [1000.0, 2000.0]],
            holes: Vec::new(),
            analytic_rings: Vec::new(),
            depth_mm: 400.0,
            direction: [0.0, 0.0, 1.0],
            // The profile's plane is the wall's face: X along the wall, Y up, normal into it.
            placement: Placement { origin: [0.0, 300.0, 0.0], x_axis: [1.0, 0.0, 0.0], z_axis: [0.0, -1.0, 0.0] },
        }
    }

    /// The wall as an IFC file with one storey.
    fn file() -> Vec<u8> {
        let mut model = IfcModel::default();
        model.storeys.push(Storey::new("Ground floor", 0.0));
        let mut element = Element::new(GlobalId::from_u128(7), "Wall", ElementClass::Wall);
        element.storey = Some("Ground floor".into());
        model.elements.push(element);
        let geometry = vec![ExportElement { source: "Wall".into(), meshes: Vec::new(), extrusion: Some(wall()), ..Default::default() }];
        solidcraft_ifc::export_ifc(&ExportInput { model: &model, geometry, version: IfcVersion::Ifc4, file_name: "wall.ifc".into() })
            .expect("valid IFC fixture")
            .into_bytes()
    }

    fn volume(body: &Body) -> f64 {
        solidcraft_kernel::measure(body).unwrap().volume
    }

    fn one(mut pieces: Vec<Body>) -> Body {
        assert_eq!(pieces.len(), 1, "one piece");
        pieces.pop().unwrap()
    }

    /// A circle of radius `r` about (`x`, `y`) as the reader gives it: 36 points.
    fn circle(x: f64, y: f64, r: f64) -> Vec<[f64; 2]> {
        (0..36).map(|k| f64::from(k) / 36.0 * std::f64::consts::TAU).map(|a| [x + r * a.cos(), y + r * a.sin()]).collect()
    }

    #[test]
    fn an_extrusion_is_a_solid_of_its_profile_times_its_depth_less_its_openings() {
        let limit = solidcraft_doc::point_cloud::MAX_COORD;
        let whole = one(solid(&wall(), &[], limit).unwrap());
        assert!(!whole.is_mesh());
        assert!((volume(&whole) - 4000.0 * 200.0 * 3000.0).abs() < 1.0, "{}", volume(&whole));

        let cut = one(solid(&wall(), &[opening()], limit).unwrap());
        assert!((volume(&cut) - (4000.0 * 200.0 * 3000.0 - 1000.0 * 200.0 * 1000.0)).abs() < 1.0, "{}", volume(&cut));

        // Extruded against its plane's normal, it is the same size below the plane, whichever
        // way its profile turns.
        let mut down = wall();
        down.direction = [0.0, 0.0, -1.0];
        down.profile.reverse();
        let below = one(solid(&down, &[], limit).unwrap());
        assert!((volume(&below) - 4000.0 * 200.0 * 3000.0).abs() < 1.0);
        let measure = solidcraft_kernel::measure(&below).unwrap();
        assert!((measure.centroid.z + 1500.0).abs() < 1e-6, "{measure:?}");
    }

    #[test]
    fn holes_through_one_slab_are_cut_together_and_round_ones_are_round() {
        // A strip of sheet 2 mm thick with five round holes and a square one punched through
        // it, and a sixth round one given from the other side.
        let limit = solidcraft_doc::point_cloud::MAX_COORD;
        let strip = Extrusion { profile: vec![[0.0, 0.0], [400.0, 0.0], [400.0, 100.0], [0.0, 100.0]], depth_mm: 2.0, ..wall() };
        let through = |profile: Vec<[f64; 2]>, analytic: bool| Extrusion {
            profile,
            analytic_rings: vec![analytic],
            depth_mm: 12.0,
            placement: Placement { origin: [0.0, 0.0, -5.0], ..Placement::default() },
            ..wall()
        };
        let mut holes: Vec<Extrusion> = (0..5).map(|k| through(circle(40.0 + 50.0 * f64::from(k), 50.0, 8.0), true)).collect();
        holes.push(through(vec![[300.0, 40.0], [320.0, 40.0], [320.0, 60.0], [300.0, 60.0]], false));
        // From above, looking down: its X the same, its Y the other way.
        holes.push(Extrusion {
            profile: circle(360.0, -50.0, 8.0),
            analytic_rings: vec![true],
            depth_mm: 12.0,
            placement: Placement { origin: [0.0, 0.0, 7.0], x_axis: [1.0, 0.0, 0.0], z_axis: [0.0, 0.0, -1.0] },
            ..wall()
        });
        let slabs = solidcraft_ifc::sweep::slabs(&strip, &holes).unwrap();
        assert_eq!((slabs.len(), slabs[0].regions.len()), (1, 7));
        assert!(Swept::of(&slabs[0]).together().is_some(), "one tool of them all");

        let punched = one(solid(&strip, &holes, limit).unwrap());
        let want = (400.0 * 100.0 - 6.0 * std::f64::consts::PI * 64.0 - 400.0) * 2.0;
        // A hole of 36 flat sides would be half a percent short of the circle.
        assert!((volume(&punched) - want).abs() < 1e-3, "{} against {want}", volume(&punched));
        // A round profile is a cylinder.
        let bar =
            one(solid(&Extrusion { profile: circle(0.0, 0.0, 10.0), analytic_rings: vec![true], depth_mm: 100.0, ..wall() }, &[], limit).unwrap());
        assert!((volume(&bar) - std::f64::consts::PI * 100.0 * 100.0).abs() < 1e-3, "{}", volume(&bar));
        // Literal polygons stay faceted even when they have the circle sampler's 36 sides.
        for count in [20, 36] {
            let sides: Vec<[f64; 2]> =
                (0..count).map(|k| f64::from(k) / f64::from(count) * std::f64::consts::TAU).map(|a| [150.0 * a.cos(), 150.0 * a.sin()]).collect();
            let pile = one(solid(&Extrusion { profile: sides, depth_mm: 1000.0, ..wall() }, &[], limit).unwrap());
            let area = 0.5 * f64::from(count) * 150.0 * 150.0 * (std::f64::consts::TAU / f64::from(count)).sin();
            assert!((volume(&pile) - area * 1000.0).abs() < 1e-3, "{count} sides: {}", volume(&pile));
        }
        // A point given twice, the second time with its last digits changed, is one point.
        let mut twice = wall();
        twice.profile.insert(2, [4000.0 - 3e-7, 2e-7]);
        let whole = one(solid(&twice, &[], limit).unwrap());
        assert!((volume(&whole) - 4000.0 * 200.0 * 3000.0).abs() < 1.0, "{}", volume(&whole));
    }

    #[test]
    fn what_its_openings_cut_apart_is_a_solid_each_and_what_they_take_whole_is_none() {
        let limit = solidcraft_doc::point_cloud::MAX_COORD;
        let mut doorway = opening();
        doorway.profile = vec![[1000.0, -100.0], [2000.0, -100.0], [2000.0, 3100.0], [1000.0, 3100.0]];
        let mut halves = solid(&wall(), &[doorway.clone()], limit).unwrap();
        halves.sort_by(|a, b| volume(a).total_cmp(&volume(b)));
        assert_eq!(halves.len(), 2);
        assert!((volume(&halves[0]) - 1000.0 * 200.0 * 3000.0).abs() < 1.0 && (volume(&halves[1]) - 2000.0 * 200.0 * 3000.0).abs() < 1.0);

        doorway.profile = vec![[-100.0, -100.0], [4100.0, -100.0], [4100.0, 3100.0], [-100.0, 3100.0]];
        assert!(solid(&wall(), &[doorway], limit).unwrap().is_empty());
    }

    /// The window's outline swept across the wall (its faces at y = 0 and y = 200) from `from` to `to`.
    fn across(from: f64, to: f64) -> Extrusion {
        Extrusion { depth_mm: from - to, placement: Placement { origin: [0.0, from, 0.0], ..opening().placement }, ..opening() }
    }

    #[test]
    fn an_opening_that_ends_a_hair_inside_a_face_it_is_meant_to_reach_goes_through_it() {
        let limit = solidcraft_doc::point_cloud::MAX_COORD;
        let (whole, window) = (4000.0 * 200.0 * 3000.0, 1000.0 * 1000.0);
        let taken = |opening: Extrusion, deep: f64| {
            let left = one(solid(&wall(), &[opening], limit).unwrap());
            assert!((volume(&left) - (whole - window * deep)).abs() < 1.0, "{} of {whole}", volume(&left));
            left.shell_count()
        };
        // As a CAD's file gives one: a recess 26 mm deep in the front face, or in the back one, whose
        // mouth is 5 nm inside the face, so that it left a skin as thin over a cavity; and a hole
        // across the wall that is that short of the front face.
        assert_eq!(taken(across(26.0, 5.3e-6), 26.0), 1);
        assert_eq!(taken(across(200.0 - 5.3e-6, 174.0), 26.0), 1);
        assert_eq!(taken(across(300.0, 5.3e-6), 200.0), 1);
        // A cavity well inside the wall is the file's own.
        assert_eq!(taken(across(100.0, 20.0), 80.0), 2);
    }

    #[test]
    fn what_the_kernel_cannot_build_is_refused_with_a_reason() {
        let limit = solidcraft_doc::point_cloud::MAX_COORD;
        let mut flat = wall();
        flat.profile = vec![[0.0, 0.0], [4000.0, 0.0], [8000.0, 0.0]];
        assert_eq!(solid(&flat, &[], limit).unwrap_err(), "its profile has no area");
        let mut slanted = wall();
        slanted.direction = [1.0, 0.0, 1.0];
        assert_eq!(solid(&slanted, &[], limit).unwrap_err(), "it is not extruded straight");
        let mut far = wall();
        far.placement.origin = [limit * 2.0, 0.0, 0.0];
        assert!(solid(&far, &[], limit).unwrap_err().contains("further from the origin"));
    }

    #[test]
    fn a_file_comes_in_as_meshes_under_its_storey_with_its_model() {
        let read = read_ifc(&file(), "house/wall.ifc", IfcBodies::Meshes).unwrap();
        let solidcraft_doc::FeatureKind::MeshImport { file, meshes } = &read.feature.kind else {
            panic!("a mesh feature");
        };
        assert_eq!((file.as_str(), read.feature.name.as_str()), ("wall.ifc", "wall"));
        assert_eq!(read.feature.body_names, ["Wall"]);
        assert_eq!((meshes.len(), read.looks.len(), read.solids.len(), read.step.is_none()), (1, 1, 0, true));
        assert_eq!((read.plan.slots.as_slice(), read.plan.bodies.as_slice()), (&["Ground floor".to_string()][..], &[Some(0)][..]));
        assert!((mesh_volume(&meshes[0]).1 - 2.4e9).abs() < 1.0);

        let element = &read.model.elements[0];
        assert_eq!((element.source.as_str(), element.class, element.storey.as_deref()), ("Wall", ElementClass::Wall, Some("Ground floor")));
        assert_eq!(element.global_id, GlobalId::from_u128(7));
    }

    #[test]
    fn with_solids_an_extrusion_is_a_step_body_and_no_mesh() {
        let read = read_ifc(&file(), "wall.ifc", IfcBodies::Solids).unwrap();
        let solidcraft_doc::FeatureKind::MeshImport { meshes, .. } = &read.feature.kind else {
            panic!("a mesh feature");
        };
        assert!(meshes.is_empty() && read.plan.bodies.is_empty());
        assert_eq!(read.solids, [IfcSolid { name: "Wall".into(), slot: Some(0), look: None }]);
        let step = read.step.as_deref().unwrap();
        let back = solidcraft_kernel::step_import_shared(step).unwrap();
        assert_eq!(back.bodies.len(), 1);
        assert_eq!(read.model.elements[0].source, "Wall");
    }

    #[test]
    fn an_explicitly_open_surface_is_neither_capped_nor_promoted_to_a_solid() {
        let text = "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION((''),'2;1');\n\
            FILE_NAME('open.ifc','',(''),(''),'','','');\nFILE_SCHEMA(('IFC4'));\nENDSEC;\nDATA;\n\
            #1=IFCSIUNIT(*,.LENGTHUNIT.,.MILLI.,.METRE.);\n#2=IFCUNITASSIGNMENT((#1));\n\
            #10=IFCCARTESIANPOINT((0.,0.,0.));\n#11=IFCAXIS2PLACEMENT3D(#10,$,$);\n#12=IFCLOCALPLACEMENT($,#11);\n\
            #13=IFCGEOMETRICREPRESENTATIONCONTEXT($,'Model',3,0.001,#11,$);\n\
            #14=IFCPROJECT('0000000000000000000001',$,'Project',$,$,$,$,(#13),#2);\n\
            #20=IFCCARTESIANPOINTLIST3D(((0.,0.,0.),(10.,0.,0.),(0.,10.,0.),(0.,0.,10.)));\n\
            #21=IFCTRIANGULATEDFACESET(#20,$,.F.,((1,3,2),(1,2,4),(1,4,3)),$);\n\
            #22=IFCSHAPEREPRESENTATION(#13,'Body','Tessellation',(#21));\n#23=IFCPRODUCTDEFINITIONSHAPE($,$,(#22));\n\
            #24=IFCBUILDINGELEMENTPROXY('0000000000000000000002',$,'Open shell',$,$,#12,#23,$,$);\n\
            ENDSEC;\nEND-ISO-10303-21;\n";
        for how in [IfcBodies::Meshes, IfcBodies::Solids] {
            let read = read_ifc(text.as_bytes(), "open.ifc", how).unwrap();
            assert!(read.solids.is_empty() && read.step.is_none(), "{how:?}");
            let solidcraft_doc::FeatureKind::MeshImport { meshes, .. } = &read.feature.kind else { panic!("mesh feature") };
            assert_eq!(meshes.len(), 1, "{how:?}");
            assert_eq!(meshes[0].triangles.len(), 9, "{how:?}: retain the three faces, without a closing fourth face");
        }
    }

    #[test]
    fn an_element_forgets_the_bodies_left_out() {
        let mut model = IfcModel::default();
        let mut window = Element::new(GlobalId::from_u128(1), "Window", ElementClass::Window);
        window.bodies = vec!["Window".into(), "Window (Glass)".into(), "Window (Sill)".into()];
        let glass = solidcraft_ifc::Look { name: "Glass".into(), rgb: [200, 220, 255], opacity: 0.3 };
        window.looks = vec![None, Some(glass.clone()), None];
        let mut door = Element::new(GlobalId::from_u128(2), "Door", ElementClass::Door);
        door.bodies = vec!["Door".into(), "Door (Leaf)".into()];
        model.elements = vec![window, door];

        forget_bodies(&mut model, &["Window".to_string(), "Door (Leaf)".to_string()].into_iter().collect());
        let window = &model.elements[0];
        assert_eq!((window.source.as_str(), window.geometry_refs()), ("Window (Glass)", vec!["Window (Glass)", "Window (Sill)"]));
        assert_eq!(window.looks, [Some(glass), None]);
        let door = &model.elements[1];
        assert_eq!((door.source.as_str(), door.bodies.is_empty(), door.looks.is_empty()), ("Door", true, true));

        // One that loses its only body is bound to none: its name may be another's body.
        forget_bodies(&mut model, &["Door".to_string(), "Window (Glass)".to_string(), "Window (Sill)".to_string()].into_iter().collect());
        assert!(model.elements.iter().all(|element| element.source.is_empty() && element.geometry_refs().is_empty()));
    }

    /// A file of one element 2 m long, 100 mm wide and `thick` high about the origin, with
    /// `openings` in it: each an opening element's solid, by the profile it names and where
    /// it starts, swept upwards.
    fn file_with_openings(thick: f64, profiles: &str, openings: &[(&str, [f64; 3], f64)]) -> Vec<u8> {
        let mut text = format!(
            "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION((''),'2;1');\nFILE_NAME('f','',(''),(''),'','','');\nFILE_SCHEMA(('IFC4'));\nENDSEC;\nDATA;\n\
             #1= IFCSIUNIT(*,.LENGTHUNIT.,.MILLI.,.METRE.);\n#6= IFCUNITASSIGNMENT((#1));\n\
             #10= IFCCARTESIANPOINT((0.,0.,0.));\n#11= IFCAXIS2PLACEMENT3D(#10,$,$);\n#12= IFCLOCALPLACEMENT($,#11);\n#13= IFCDIRECTION((0.,0.,1.));\n\
             #22= IFCRECTANGLEPROFILEDEF(.AREA.,$,$,2000.,100.);\n#23= IFCEXTRUDEDAREASOLID(#22,#11,#13,{thick:?});\n\
             #24= IFCSHAPEREPRESENTATION($,'Body','SweptSolid',(#23));\n#25= IFCPRODUCTDEFINITIONSHAPE($,$,(#24));\n\
             #26= IFCMEMBER('0000000000000000000001',$,'Strip',$,$,#12,#25,$,$);\n{profiles}\n"
        );
        for (k, (profile, [x, y, z], depth)) in openings.iter().enumerate() {
            let id = 100 + 10 * k;
            text.push_str(&format!(
                "#{id}= IFCCARTESIANPOINT(({x:?},{y:?},{z:?}));\n#{}= IFCAXIS2PLACEMENT3D(#{id},$,$);\n#{}= IFCEXTRUDEDAREASOLID({profile},#{},#13,{depth:?});\n\
                 #{}= IFCSHAPEREPRESENTATION($,'Body','SweptSolid',(#{}));\n#{}= IFCPRODUCTDEFINITIONSHAPE($,$,(#{}));\n\
                 #{}= IFCOPENINGELEMENT('{:022}',$,'Hole',$,$,#12,#{},$,$);\n#{}= IFCRELVOIDSELEMENT('{:022}',$,$,$,#26,#{});\n",
                id + 1,
                id + 2,
                id + 1,
                id + 3,
                id + 2,
                id + 4,
                id + 3,
                id + 5,
                2 * k + 2,
                id + 4,
                id + 6,
                2 * k + 3,
                id + 5,
            ));
        }
        text.push_str("ENDSEC;\nEND-ISO-10303-21;\n");
        text.into_bytes()
    }

    fn mesh_volume(mesh: &MeshData) -> (bool, f64) {
        let positions: Vec<Vec3> = mesh.positions.as_chunks::<3>().0.iter().map(|p| Vec3::new(p[0], p[1], p[2])).collect();
        let triangles: Vec<[u32; 3]> = mesh.triangles.as_chunks::<3>().0.to_vec();
        let body = solidcraft_kernel::mesh_body(&positions, &triangles).unwrap();
        (body.is_closed_mesh(), volume(&body))
    }

    /// `count` walls of the one storey, each 4 m long, a metre apart.
    fn walls(count: usize) -> Vec<u8> {
        let mut model = IfcModel::default();
        model.storeys.push(Storey::new("Ground floor", 0.0));
        let mut geometry = Vec::new();
        for k in 0..count {
            let name = format!("Wall {k}");
            let mut element = Element::new(GlobalId::from_u128(k as u128 + 1), name.clone(), ElementClass::Wall);
            element.storey = Some("Ground floor".into());
            model.elements.push(element);
            let mut extrusion = wall();
            extrusion.placement.origin = [0.0, 1000.0 * k as f64, 0.0];
            geometry.push(ExportElement { source: name, meshes: Vec::new(), extrusion: Some(extrusion), ..Default::default() });
        }
        solidcraft_ifc::export_ifc(&ExportInput { model: &model, geometry, version: IfcVersion::Ifc4, file_name: "walls.ifc".into() })
            .expect("valid IFC fixture")
            .into_bytes()
    }

    #[test]
    fn only_the_first_solids_of_a_large_file_are_built_exact_and_the_rest_are_meshes() {
        let read = read_capped(&walls(5), "walls.ifc", IfcBodies::Solids, Caps { built: 3, kept: 100 }).unwrap();
        assert_eq!(read.solids.iter().map(|solid| solid.name.as_str()).collect::<Vec<_>>(), ["Wall 0", "Wall 1", "Wall 2"]);
        assert_eq!(read.feature.body_names, ["Wall 3", "Wall 4"]);
        assert_eq!(read.feature.warnings, ["5 bodies could be built as solids: the first 3 are, the other 2 are meshes"]);
        let back = solidcraft_kernel::step_import_shared(read.step.as_deref().unwrap()).unwrap();
        assert_eq!(back.bodies.len(), 3);
        // Each element has its body, whichever it is made as.
        let sources: Vec<&str> = read.model.elements.iter().map(|element| element.source.as_str()).collect();
        assert_eq!(sources, ["Wall 0", "Wall 1", "Wall 2", "Wall 3", "Wall 4"]);
    }

    #[test]
    fn solids_past_what_a_step_file_holds_are_meshes_after_all() {
        let read = read_capped(&walls(5), "walls.ifc", IfcBodies::Solids, Caps { built: 5, kept: 3 }).unwrap();
        assert_eq!(read.solids.iter().map(|solid| solid.name.as_str()).collect::<Vec<_>>(), ["Wall 0", "Wall 1", "Wall 2"]);
        assert_eq!(read.feature.body_names, ["Wall 3", "Wall 4"]);
        assert_eq!(read.feature.warnings, ["2 solids are meshes: a STEP file holds no more than 3 bodies"]);
        let solidcraft_doc::FeatureKind::MeshImport { meshes, .. } = &read.feature.kind else { panic!("a mesh feature") };
        assert_eq!((meshes.len(), read.looks.len(), read.plan.bodies.len()), (2, 2, 2));
        for mesh in meshes {
            let (closed, volume) = mesh_volume(mesh);
            assert!(closed && (volume - 2.4e9).abs() < 1.0, "{volume}");
        }
        let back = solidcraft_kernel::step_import_shared(read.step.as_deref().unwrap()).unwrap();
        assert_eq!(back.bodies.len(), 3);
        assert_eq!(
            read.model.elements.iter().map(|element| element.source.as_str()).collect::<Vec<_>>(),
            ["Wall 0", "Wall 1", "Wall 2", "Wall 3", "Wall 4"]
        );
    }

    /// The window of an import: the bar it fills, and the Cancel that is pressed once the bar has
    /// got to `cancel_at`.
    struct Window {
        cancel_at: usize,
        furthest: AtomicUsize,
        reports: std::sync::Mutex<Vec<(&'static str, usize, usize)>>,
    }

    impl Window {
        fn new(cancel_at: usize) -> Arc<Self> {
            Arc::new(Self { cancel_at, furthest: AtomicUsize::new(0), reports: Default::default() })
        }
    }

    impl solidcraft_kernel::watch::Watch for Window {
        fn cancelled(&self) -> bool {
            self.furthest.load(Ordering::Relaxed) >= self.cancel_at
        }

        fn progress(&self, stage: &'static str, done: usize, total: usize) {
            self.furthest.fetch_max(done, Ordering::Relaxed);
            self.reports.lock().unwrap().push((stage, done, total));
        }
    }

    #[test]
    fn the_steps_of_an_import_follow_one_another_on_the_bar() {
        for solids in [false, true] {
            let shares: Vec<(usize, usize)> =
                ["parsing", "importing", "shapes", "building", "finishing"].iter().map(|stage| share(stage, solids)).collect();
            assert_eq!(shares[0].0, 0);
            assert!(shares.windows(2).all(|pair| pair[0].1 == pair[1].0), "{shares:?}");
            assert!(shares.iter().all(|(from, to)| from < to) && shares[4].1 < WHOLE, "{shares:?}");
        }
    }

    #[test]
    fn an_import_fills_the_bar_of_its_window_and_stops_when_its_cancel_is_pressed() {
        let file = walls(130);
        let read = |window: &Arc<Window>| solidcraft_kernel::watch::watching(window.clone(), || read_ifc(&file, "walls.ifc", IfcBodies::Solids));
        let stopped = |read: Result<IfcImport>| matches!(read.err(), Some(IoError::Invalid(why)) if why == solidcraft_ifc::CANCELLED);

        // Left alone, it fills one bar from its start towards its end.
        let window = Window::new(usize::MAX);
        assert_eq!(read(&window).unwrap().solids.len(), 130);
        let reports = window.reports.lock().unwrap();
        assert!(reports.iter().all(|&(stage, done, total)| stage == "reading" && total == WHOLE && done < WHOLE), "{reports:?}");
        assert!(reports.first().is_some_and(|first| first.1 < 100) && reports.last().is_some_and(|last| last.1 > 900), "{reports:?}");
        drop(reports);

        // Cancel pressed at the start, or once the bodies are being built: the import ends with
        // its error, the bodies that are left unbuilt.
        assert!(stopped(read(&Window::new(0))));
        assert!(stopped(read(&Window::new(400))));
    }

    #[test]
    fn a_file_with_no_body_that_could_be_a_solid_fills_the_bar_as_one_of_meshes_does() {
        let cube = solidcraft_ifc::Mesh::new(
            (0..8u8).map(|k| [1000.0 * f64::from(k & 1), 1000.0 * f64::from((k >> 1) & 1), 1000.0 * f64::from(k >> 2)]).collect(),
            vec![[0, 2, 1], [1, 2, 3], [4, 5, 6], [5, 7, 6], [0, 1, 4], [1, 5, 4], [2, 6, 3], [3, 6, 7], [0, 4, 2], [2, 4, 6], [1, 3, 5], [3, 7, 5]],
        );
        let mut model = IfcModel::default();
        model.storeys.push(Storey::new("Ground floor", 0.0));
        let mut element = Element::new(GlobalId::from_u128(1), "Box", ElementClass::Wall);
        element.storey = Some("Ground floor".into());
        model.elements.push(element);
        let geometry = vec![ExportElement { source: "Box".into(), meshes: vec![cube], ..Default::default() }];
        let file = solidcraft_ifc::export_ifc(&ExportInput { model: &model, geometry, version: IfcVersion::Ifc4, file_name: "box.ifc".into() })
            .expect("valid IFC fixture")
            .into_bytes();

        let window = Window::new(usize::MAX);
        let read = solidcraft_kernel::watch::watching(window.clone(), || read_ifc(&file, "box.ifc", IfcBodies::Solids)).unwrap();
        assert_eq!((read.solids.len(), read.feature.body_names.len()), (0, 1));
        // Asked for solids, there are none to build: the bar goes on to where one of meshes does,
        // past where one of solids stops (its last step is the solids' own).
        assert!(window.reports.lock().unwrap().last().is_some_and(|last| last.1 > 940));
    }

    #[test]
    fn a_body_cut_in_two_is_two_bodies_of_its_element_by_the_same_names_either_way() {
        // A slot right through the strip, across all its width: two pieces.
        let file = file_with_openings(50.0, "#30= IFCRECTANGLEPROFILEDEF(.AREA.,$,$,200.,300.);", &[("#30", [0.0, 0.0, -10.0], 70.0)]);
        let names = ["Strip".to_string(), "Strip (2)".to_string()];
        let meshes = read_ifc(&file, "strip.ifc", IfcBodies::Meshes).unwrap();
        assert_eq!(meshes.feature.warnings, Vec::<String>::new());
        assert_eq!(meshes.feature.body_names, names);
        let solidcraft_doc::FeatureKind::MeshImport { meshes: made, .. } = &meshes.feature.kind else { panic!("a mesh feature") };
        for mesh in made {
            let (closed, volume) = mesh_volume(mesh);
            assert!(closed && (volume - 900.0 * 100.0 * 50.0).abs() < 1.0, "{volume}");
        }
        let solids = read_ifc(&file, "strip.ifc", IfcBodies::Solids).unwrap();
        assert_eq!(solids.solids.iter().map(|solid| solid.name.clone()).collect::<Vec<_>>(), names);
        let back = solidcraft_kernel::step_import_shared(solids.step.as_deref().unwrap()).unwrap();
        assert_eq!(back.bodies.len(), 2);
        // The same piece under the same name: the first is the one at the lower X.
        assert!(made[0].positions.as_chunks::<3>().0.iter().all(|p| p[0] < 0.0));
        assert!(solidcraft_kernel::measure(&back.bodies[0].body).unwrap().centroid.x < 0.0);
        for read in [&meshes, &solids] {
            let element = &read.model.elements[0];
            assert_eq!((element.source.as_str(), element.bodies.as_slice()), ("Strip", &names[..]));
        }
    }

    #[test]
    fn more_round_holes_than_the_reader_cuts_are_cut_by_the_kernel_for_a_mesh_too() {
        // As a cold-formed profile comes: a thin strip with a row of round holes.
        let holes: Vec<(&str, [f64; 3], f64)> = (0..40).map(|k| ("#30", [-960.0 + 48.0 * f64::from(k), 0.0, -5.0], 12.0)).collect();
        let file = file_with_openings(2.0, "#30= IFCCIRCLEPROFILEDEF(.AREA.,$,$,8.);", &holes);
        let want = (2000.0 * 100.0 - 40.0 * std::f64::consts::PI * 64.0) * 2.0;

        let read = read_ifc(&file, "strip.ifc", IfcBodies::Meshes).unwrap();
        assert_eq!(read.feature.warnings, Vec::<String>::new());
        let solidcraft_doc::FeatureKind::MeshImport { meshes, .. } = &read.feature.kind else { panic!("a mesh feature") };
        assert_eq!(meshes.len(), 1);
        let (closed, volume) = mesh_volume(&meshes[0]);
        // Every hole is there, as round as the mesh's chord lets it be.
        assert!(closed && (volume - want).abs() < 0.02 * 40.0 * std::f64::consts::PI * 64.0 * 2.0, "{volume} against {want}");

        let read = read_ifc(&file, "strip.ifc", IfcBodies::Solids).unwrap();
        assert_eq!((read.feature.warnings.len(), read.solids.len()), (0, 1));
        let back = solidcraft_kernel::step_import_shared(read.step.as_deref().unwrap()).unwrap();
        assert!((self::volume(&back.bodies[0].body) - want).abs() < 1e-3);
    }

    /// How long a file of your own takes, each way, and when the bar of its window passes the
    /// end of each step ([`share`]):
    ///
    ///     IFC_BENCH=<file.ifc> cargo test --release -p solidcraft-io --lib ifc_in -- --ignored --nocapture
    #[test]
    #[ignore = "needs IFC_BENCH, an IFC file"]
    fn the_time_a_file_takes() {
        /// When the bar was at each step, as the window saw it.
        struct Clock(std::sync::Mutex<Vec<(std::time::Instant, usize)>>);
        impl solidcraft_kernel::watch::Watch for Clock {
            fn cancelled(&self) -> bool {
                false
            }

            fn progress(&self, _: &'static str, done: usize, _: usize) {
                self.0.lock().unwrap().push((std::time::Instant::now(), done));
            }
        }

        let Ok(path) = std::env::var("IFC_BENCH") else { return };
        let bytes = std::fs::read(&path).unwrap();
        for how in [IfcBodies::Meshes, IfcBodies::Solids] {
            let started = std::time::Instant::now();
            let clock = Arc::new(Clock(Default::default()));
            let read = solidcraft_kernel::watch::watching(clock.clone(), || read_ifc(&bytes, &path, how)).unwrap();
            let total = started.elapsed().as_secs_f64();
            let solidcraft_doc::FeatureKind::MeshImport { meshes, .. } = &read.feature.kind else { panic!("a mesh feature") };
            let open = meshes.iter().filter(|mesh| !mesh_volume(mesh).0).count();
            println!(
                "{how:?}: {total:.1} s; {} meshes ({open} open), {} solids, STEP {} MB, {} warnings",
                meshes.len(),
                read.solids.len(),
                read.step.as_ref().map_or(0, |step| step.len() >> 20),
                read.feature.warnings.len()
            );
            // The steps' ends, where the bar first gets to them: the seconds from the start.
            let reports = clock.0.lock().unwrap();
            let ends: Vec<String> = ["importing", "shapes", "building", "finishing"]
                .iter()
                .map(|stage| {
                    let (from, _) = share(stage, how == IfcBodies::Solids);
                    let at = reports.iter().find(|&&(_, done)| done >= from).map_or(f64::NAN, |&(instant, _)| (instant - started).as_secs_f64());
                    format!("{stage} from {at:.1}")
                })
                .collect();
            println!(
                "    {}; the last report at {:.1}",
                ends.join(", "),
                reports.last().map_or(f64::NAN, |&(instant, _)| (instant - started).as_secs_f64())
            );
            for warning in read.feature.warnings.iter().take(5) {
                println!("    {warning}");
            }
        }
    }
}
