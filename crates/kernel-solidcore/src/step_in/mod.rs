//! STEP import (ISO 10303-21 files, AP203/AP214/AP242 geometry).
//!
//! Our own reader, written from the public standards: [`p21`] parses the exchange structure,
//! [`solidcore_step::topology`] reads each solid into its schema 4 record, which SMLib takes
//! as the body ([`parallel`]), and this module walks the product structure (products, shape
//! representations, assemblies with their placements, units, colours). STEP files are
//! untrusted: every count and nesting depth is capped, and what cannot be read becomes a
//! warning rather than a failure wherever the rest of the file is still usable.

mod checks;
mod free_curves;
pub mod p21;
mod parallel;
mod pmi;
pub mod records;
mod store;

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::sync::Arc;

use solidcore_step::read::R;
use solidcore_step::{alternative, state, tessellated};

use crate::body::Body;
use crate::{KernelError, Result};
pub use checks::HealedBody;
pub use checks::ImportChecks;
pub use checks::ImportHeals;
use p21::{Entity, Exchange, Param};
pub use pmi::{ReadPmi, step_read_pmi};
/// What an import brought in and its warnings, as values: kernel-api's, so a build without
/// solidcore names them too.
pub use solidcraft_kernel_api::import::{
    ImportCheckProgress, ImportCheckStage, ImportCheckWait, ImportIssue, IssueKind, LeftOut, PartShape, PartState, StepMetadata, StepNode,
};
pub use store::{ImportStore, finish_kept_imports, set_import_store, wait_for_kept_imports, with_import_store};

/// The representation the file's unlisted topology is read as, under an id the reader keeps for
/// it (it is used only when the file's representations hold nothing to read).
const UNLISTED: u64 = u64::MAX;
/// Whether an item of representation `rep` is read as a body: a solid or surface model, a
/// tessellated one (AP242 triangles, read as a mesh body or named in a warning), and in the file's
/// unlisted topology ([`UNLISTED`]) a shell or face on its own too.
fn body_item(rep: u64, name: &str) -> bool {
    solidcore_step::topology::is_solid_item(name) || tessellated::is_name(name) || (rep == UNLISTED && solidcore_step::topology::is_body_item(name))
}

/// Whether the file declares `item` a surface: a surface model read as its open shells (a model
/// with closed shells beside open ones is read as one item per shell, and its open part is the
/// model item), an open shell, a tessellated shell, or a face on its own. Such an item is open by
/// definition, so its open body is no defect. A solid, a closed shell, and a model of closed
/// shells only are declared closed, and an open body made of one is.
fn declared_open(ex: &Exchange, item: u64) -> bool {
    let open_shell = |id: u64| ex.get(id).is_some_and(|e| matches!(e.name(), "OPEN_SHELL" | "ORIENTED_OPEN_SHELL"));
    let Some(e) = ex.get(item) else { return false };
    match e.name() {
        "SHELL_BASED_SURFACE_MODEL" => {
            e.params().get(1).and_then(Param::as_list).is_some_and(|shells| shells.iter().filter_map(Param::as_ref_id).any(open_shell))
        }
        "OPEN_SHELL" | "ORIENTED_OPEN_SHELL" | "TESSELLATED_SHELL" | "ADVANCED_FACE" | "FACE_SURFACE" | "FACE" | "ORIENTED_FACE" => true,
        _ => false,
    }
}

/// An import's limits: the deepest assembly nesting followed, the most body instances, and the
/// most product occurrences and mapped representations visited (kernel-api's, which every reader
/// of an assembly applies alike, the stub build's too).
pub use solidcraft_kernel_api::import_records::{MAX_ASSEMBLY_DEPTH, MAX_BODIES, MAX_VISITS};
/// Most planned solids converted in one go (bounds the geometry held at once).
const MAX_WINDOW: usize = 64;
/// Representations and items looked at, in all, for parts that came in as exact and mesh bodies.
const MAX_NOTE_WORK: usize = 1 << 22;
/// Work limit for the extra representation walks used to find template products and
/// items that are converted exactly once. On reaching it, use the ordinary import walk.
const MAX_CLOSURE_WORK: usize = 1 << 16;
/// Most ways the walk may come to one planned solid that are noted ([`Reader::shown_within`]).
const MAX_WITHIN: usize = 64;

/// A body read from a STEP file (kernel-api's, over this adapter's body).
pub type ImportedBody = solidcraft_kernel_api::import::ImportedBody<Body>;
/// A physical material as a STEP file states it (kernel-api's).
pub use solidcraft_kernel_api::import::FileMaterial;

/// Most free properties a product keeps, and the longest text and name, matching
/// `solidcraft_doc::metadata`'s limits (the kernel cannot depend on the design crate).
const METADATA_MAX_KEYS: usize = 256;
const METADATA_MAX_TEXT_BYTES: usize = 4096;
const METADATA_MAX_NAME_BYTES: usize = 128;

/// SolidCraft's own property names: a STEP property of one of these names is mapped to the
/// matching field, never kept as a free property.
const METADATA_KNOWN: &[&str] = &[
    "project",
    "part_number",
    "revision",
    "author",
    "organization",
    "description",
    "material",
    "finish",
    "license",
    "bom_type",
    "bom_quantity",
    "virtual",
];

/// Result of [`step_import`] (kernel-api's, over this adapter's body and its check of the parts).
pub type StepImport = solidcraft_kernel_api::import::StepImport<Body, ImportChecks>;

/// The import once SMLib's check of its parts has ended (waiting for it): what it found is in
/// `warnings` and `report.issues`, after the read's own, and no check is left running. A token
/// that stopped a check stops the import ("STEP import cancelled").
fn settled(mut imp: StepImport) -> Result<StepImport> {
    let report = imp.report.settled().ok_or_else(|| crate::watch::cancelled_error("STEP import"))?;
    if let Some(heals) = imp.report.checks.wait_heals() {
        heals.apply(&mut imp.bodies);
    }
    imp.warnings.extend(report.issues.iter().skip(imp.report.issues.len()).map(|i| i.detail.clone()));
    imp.report = report;
    Ok(imp)
}

/// What an import made of the file's parts, and its warnings by kind and part (kernel-api's),
/// with SMLib's check of the parts ([`ImportChecks`]), which may still be running after the
/// import ([`step_import_shared`]).
pub type ImportReport = solidcraft_kernel_api::import::ImportReport<ImportChecks>;

/// A warning kept by [`Reader::note`]: what it is about and how often it came.
struct Noted {
    kind: IssueKind,
    item: Option<u64>,
    faces: usize,
    times: usize,
}

/// A solid the walk found, converted later.
struct Planned {
    item: u64,
    units: Units,
    batch: usize,
}

/// Where the solids of a batch go: their placement and names.
struct Batch {
    m: M4,
    path: Vec<String>,
    product: String,
    instance: Option<String>,
    /// The product definition whose shape the walk was reading ([`Reader::walk_owner`]): the
    /// part whose material its bodies get.
    owner: Option<u64>,
}

/// The units of a representation context (GLOBAL_UNIT_ASSIGNED_CONTEXT) and its distance
/// uncertainty (mm) as the file states it.
type Units = solidcore_step::units::Context;

/// Units of a representation context, read by [`solidcore_step::units::context`] (millimetres
/// and radians when the file names none).
fn context_units(ex: &Exchange, ctx: Option<u64>, cache: &mut HashMap<u64, Units>) -> Units {
    let Some(id) = ctx else { return Units::default() };
    *cache.entry(id).or_insert_with(|| solidcore_step::units::context(ex, id))
}

/// Items and context of a representation entity.
fn representation(e: &Entity) -> Option<(Vec<u64>, Option<u64>)> {
    let p = representation_params(e)?;
    let items = p.get(1)?.as_list()?.iter().filter_map(Param::as_ref_id).collect();
    Some((items, p.get(2).and_then(Param::as_ref_id)))
}

/// The attributes (name, items, context) of a representation entity: its own, or in a complex
/// instance those of its `REPRESENTATION` record, which holds them whatever its subtypes are;
/// `None` for anything else.
fn representation_params(e: &Entity) -> Option<&[Param]> {
    if e.is_complex() {
        e.record("REPRESENTATION")
            .or_else(|| e.records.iter().find(|r| r.name.ends_with("REPRESENTATION") && r.params.len() >= 3).map(|r| r.params.as_slice()))
    } else if e.name().ends_with("REPRESENTATION") {
        Some(e.params())
    } else {
        None
    }
}

/// A placement: a column-major 4×4 matrix (columns 0–2 the images of x, y and z, column 3 the
/// translation), millimetres.
type M4 = [[f64; 4]; 4];

/// The diagonal (mm) of the exact box past which a body may be too large to measure: the kernel's
/// mass integration refuses a volume above 1e18 mm³ (a hundredth of its `BIG_DOUBLE`), and a box
/// of diagonal `d` holds at most `(d / sqrt 3)³`, which is 1e18 at 1.7321e6.
const MEASURE_REACH_MM: f64 = 1.7321e6;

/// Why `body` cannot be measured for its size, `None` when it can (or is plainly small enough).
/// Only a body with a long enough box diagonal is measured here, so the usual import pays
/// nothing. A part this large is nearly always a file whose length unit is larger than its part
/// (miles or kilometres for a part drawn in millimetres): the measure, the check on its volume
/// and every operation that reads it would fail with an error that names no cause.
fn too_large_to_measure(body: &Body) -> Option<String> {
    let bounds = body.exact_bounds().ok()?;
    if bounds.diagonal().is_nan() || bounds.diagonal() <= MEASURE_REACH_MM {
        return None;
    }
    let refusal = crate::measure_mass(body).err()?;
    let size = bounds.size();
    Some(format!(
        "its box is {:.3e} x {:.3e} x {:.3e} mm, too large to measure ({refusal}), so its volume, mass and checks that need them will fail; \
         the file's length unit may be larger than the part (kilometres or miles for a part drawn in millimetres)",
        size.x, size.y, size.z
    ))
}

const IDENTITY: M4 = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];

/// `a · b`.
fn mat_mul(a: &M4, b: &M4) -> M4 {
    let mut out = [[0.0; 4]; 4];
    for (col, out_col) in out.iter_mut().enumerate() {
        for (row, cell) in out_col.iter_mut().enumerate() {
            *cell = (0..4).map(|k| a[k][row] * b[col][k]).sum();
        }
    }
    out
}

/// The determinant of a placement's linear part (its first three columns).
fn linear_det(m: &M4) -> f64 {
    let [a, b, c] = [m[0], m[1], m[2]];
    a[0] * (b[1] * c[2] - b[2] * c[1]) - b[0] * (a[1] * c[2] - a[2] * c[1]) + c[0] * (a[1] * b[2] - a[2] * b[1])
}

/// The inverse of a placement: a rotation, scaled (a transformation operator may scale), and a
/// translation. Its linear part is inverted by its adjugate, and the translation taken back
/// through that. Placements are checked non-singular where they are read
/// ([`Reader::placement_matrix`]; a frame's axes are orthonormal).
fn placement_inverse(m: &M4) -> M4 {
    let det = linear_det(m);
    let [a, b, c] = [m[0], m[1], m[2]];
    // The rows of the inverse are the cross products of the columns, over the determinant.
    let cross = |u: [f64; 4], v: [f64; 4]| [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
    let rows = [cross(b, c), cross(c, a), cross(a, b)];
    let mut out = IDENTITY;
    for (i, row) in rows.iter().enumerate() {
        for (j, col) in out.iter_mut().take(3).enumerate() {
            col[i] = row[j] / det;
        }
    }
    // The translation taken back through the inverted linear part.
    let back: [f64; 3] = std::array::from_fn(|i| -(0..3).map(|k| out[k][i] * m[3][k]).sum::<f64>());
    out[3][..3].copy_from_slice(&back);
    out
}

#[cfg(test)]
fn translation(t: [f64; 3]) -> M4 {
    let mut m = IDENTITY;
    m[3] = [t[0], t[1], t[2], 1.0];
    m
}

/// The matrix of an AXIS2_PLACEMENT: its frame's axes and origin.
/// The class of placements under which a part is sent into SMLib, and checked there, once
/// (`Reader::modelling_checked`): every rigid motion is one class (`None`), any other placement
/// (a transformation operator's scale, shear or mirror) its own, by the matrix's exact bits.
///
/// A rigid placement is applied by [`crate::placement::moved`], which moves
/// every point and direction of the part by the same rotation and translation and keeps every
/// tolerance; SMLib's check compares distances, lengths and orientations with those tolerances,
/// which the motion keeps but for the rounding of the coordinates it moves. Any other placement
/// is mapped without its tolerances, so the check can differ: such a placement is checked as it
/// is.
fn check_class(m: &M4) -> Option<[u64; 16]> {
    if crate::placement::Rigid::of_matrix(m).is_some() {
        return None;
    }
    let mut bits = [0u64; 16];
    for (b, x) in bits.iter_mut().zip(m.iter().flatten()) {
        *b = x.to_bits();
    }
    Some(bits)
}

fn frame_matrix(p: &solidcore_step::geom::Placement) -> M4 {
    let (x, y, z, o) = (p.ref_direction, p.y(), p.axis, p.origin);
    [[x[0], x[1], x[2], 0.0], [y[0], y[1], y[2], 0.0], [z[0], z[1], z[2], 0.0], [o[0], o[1], o[2], 1.0]]
}

/// A part's body as the import shows it: in the colours the file gives the item and its faces
/// (with their opacities and names), each face knowing the file face it is.
fn dress_with(
    colors: &HashMap<u64, [f32; 3]>,
    color_names: &HashMap<u64, String>,
    opacity: &HashMap<u64, f32>,
    body: Body,
    item: u64,
    face_origin: &[u64],
) -> Body {
    let color = colors.get(&item).copied();
    // See-through bodies and faces with colours of their own, and the names the file gives
    // those colours.
    let faces = face_origin
        .iter()
        .enumerate()
        .filter_map(|(i, f)| {
            let c = colors.get(f)?;
            Some(crate::FacePaint { face: i, color: *c, opacity: opacity.get(f).copied().unwrap_or(1.0), name: color_names.get(f).cloned() })
        })
        .collect();
    let paint = crate::Paint {
        opacity: opacity.get(&item).copied().unwrap_or(1.0),
        faces,
        name: color.and_then(|_| color_names.get(&item).cloned()),
        layer: None,
    };
    let body = body.with_color(color).with_paint(Some(paint));
    let identities =
        face_origin.iter().map(|face| Some(crate::FaceSource::Imported { item, face: *face, payload_sha256: None, producer: None })).collect();
    body.with_face_sources(Some(std::sync::Arc::new(identities)))
}

/// [`dress_with`] the file's colours `paints`.
fn dress(paints: &checks::Paints, body: Body, item: u64, face_origin: &[u64]) -> Body {
    dress_with(&paints.colors, &paints.color_names, &paints.opacity, body, item, face_origin)
}

/// What a saved product tree says of the shapes it holds: each node's name, the items and the
/// number of its bodies, and the number of its children, level by level.
fn outline(saved: &[StepNode]) -> Vec<(&str, &[u64], usize, usize)> {
    let nodes = solidcraft_kernel_api::import::nodes(saved);
    nodes.into_iter().map(|n| (n.name.as_str(), n.items.as_slice(), n.bodies.len(), n.children.len())).collect()
}

/// The part whose shapes the walk is reading, and which of them: bit `i` is shape `i` of the part's
/// [`alternative::Part::shapes`]. A part in several states is one of its revision, and each bit one
/// of its [`state::States`]; the shapes of that state are the next ones.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Within {
    /// The `PRODUCT_DEFINITION`, or the `PRODUCT_DEFINITION_FORMATION` of a part in several states.
    part: u64,
    shapes: u64,
    /// `shapes` are states.
    states: bool,
    /// A mapping places these shapes for themselves: they come in there whichever the part uses.
    placed: bool,
}

/// The state of a part that a representation shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct StateOf {
    /// The part's `PRODUCT_DEFINITION_FORMATION`.
    part: u64,
    /// The state's `PRODUCT_DEFINITION`.
    state: u64,
    /// Its place among the part's states, the best one first.
    at: usize,
    left_out: bool,
}

/// The bit of shape `i` in [`Within::shapes`]. A part has no more shapes than there are bits.
fn bit(i: usize) -> u64 {
    u32::try_from(i).ok().and_then(|i| 1_u64.checked_shl(i)).unwrap_or_default()
}

/// The shapes of a part, or its states, that `is` says, as the bits of [`Within::shapes`].
fn shapes_that<T>(shapes: &[T], is: impl Fn(&T) -> bool) -> u64 {
    shapes.iter().enumerate().filter(|(_, s)| is(s)).fold(0, |bits, (i, _)| bits | bit(i))
}

struct MappedItem {
    rep: u64,
    origin: u64,
    target: u64,
}

/// The side of a surface a style is looked for on: a file can style a face's outside and its
/// inside apart (`SURFACE_STYLE_USAGE`'s `.POSITIVE.` and `.NEGATIVE.`, `.BOTH.` for the two).
#[derive(Clone, Copy, PartialEq)]
enum Side {
    Outside,
    /// The inside's style too, for an item that has no other.
    Any,
}

impl Side {
    /// Whether what `e` leads to styles only the other side.
    fn leaves_out(self, e: &Entity) -> bool {
        matches!(self, Side::Outside) && e.name() == "SURFACE_STYLE_USAGE" && e.params().first().and_then(Param::as_enum) == Some("NEGATIVE")
    }
}

struct Reader {
    ex: Arc<Exchange>,
    units: HashMap<u64, Units>,
    /// Contexts whose angle unit cannot be read: the warning not yet given (no item of theirs
    /// has read an angle so far) and the entities looked at for one.
    angle_notes: HashMap<u64, (Option<String>, HashSet<u64>)>,
    warnings: BTreeMap<String, Noted>,
    /// Representation → its items and context.
    reps: HashMap<u64, (Vec<u64>, Option<u64>)>,
    /// Plain representation relationships (same product, no placement).
    rep_links: HashMap<u64, Vec<u64>>,
    /// Product definition → its shape representations.
    pd_reps: HashMap<u64, Vec<u64>>,
    /// Product definition → child occurrences (NAUO ids).
    children: HashMap<u64, Vec<u64>>,
    /// Product definition → its `PROPERTY_DEFINITION`s (name, text value), in file order.
    pd_properties: HashMap<u64, Vec<(String, String)>>,
    /// NAUO → placement relationship entity.
    placements: HashMap<u64, u64>,
    /// Styled item → colour.
    colors: HashMap<u64, [f32; 3]>,
    /// Styled item → its colour's name in the file (`COLOUR_RGB`'s name, or a pre-defined
    /// colour's), when the file names it.
    color_names: HashMap<u64, String>,
    /// Opacity of styled items with a transparency (1 = opaque).
    opacity: HashMap<u64, f32>,
    /// Styled item → the item it styles.
    styled_items: HashMap<u64, u64>,
    /// Items, styled items and representations an `INVISIBILITY` record lists.
    invisible_targets: HashSet<u64>,
    /// Items whose bodies the file marks invisible, after resolving the targets above.
    invisible: HashSet<u64>,
    /// Layers (`PRESENTATION_LAYER_ASSIGNMENT`) by name, with the items, styled items and
    /// representations each assigns, in file order.
    layer_targets: Vec<(String, Vec<u64>)>,
    /// Item → the layer its body is on (the first layer that names it), after resolving the
    /// targets above.
    layers: HashMap<u64, String>,
    /// Product definition → the physical material the file states for the part
    /// ([`Reader::read_materials`]).
    part_materials: HashMap<u64, FileMaterial>,
    /// (Product definition, item) → the material a shape aspect of that part states for the item:
    /// it wins over the part's, where that part holds the item.
    aspect_materials: HashMap<(u64, u64), FileMaterial>,
    /// Representation → the product definitions whose own shape it is (one of their shape
    /// representations, or one linked to them), in id order; filled only when the file states a
    /// material or alternative shapes.
    rep_owner: HashMap<u64, Vec<u64>>,
    /// The product definition whose shape the walk is reading: set by [`Reader::node`], and by a
    /// mapped item whose representation is another part's own shape (a mapped-item assembly)
    /// while that is read; `None` outside every product.
    walk_owner: Option<u64>,
    /// Items that gave no part: reported once when the file could not be read, else (the
    /// body could not be made) at every instance, as the message says.
    unreadable: HashMap<u64, Option<String>>,
    /// The tessellated solids and shells that only show an exact body the file gives too: they
    /// keep their place among the part's bodies, as an unreadable one does, and are not imported
    /// a second time as a mesh. Each with the items that body may be read as: once every other
    /// solid is converted and none of them gave a body, the triangles come in after all
    /// ([`Reader::plan_fallbacks`]).
    shown_exactly: HashMap<u64, Vec<u64>>,
    /// The parts the file gives alternative shapes of, in the order of their definitions.
    alternatives: Vec<alternative::Part>,
    /// The shapes of each part of `alternatives` that come in, by its definition
    /// ([`Within::shapes`]).
    in_use: HashMap<u64, u64>,
    /// The shapes each representation is of, by its part's definition and its own id.
    shape_of: HashMap<(u64, u64), u64>,
    /// What the walk is reading, from the outermost part to the innermost: a part's shape can map
    /// another part. A solid comes in where every one of these shapes does.
    within: Arc<[Within]>,
    /// What each planned solid was read within ([`Reader::within`]), once for each way the walk
    /// came to it; none for a solid of no part with alternatives.
    shown_within: HashMap<usize, Vec<Arc<[Within]>>>,
    /// The planned solids of the shapes and states not in use. They are not converted, unless no
    /// other one of the part gives a body ([`Reader::plan_fallbacks`]).
    set_aside: HashSet<usize>,
    /// The parts the file gives in several states, such as folded and flat
    /// ([`Reader::leave_out_states`]).
    states: Vec<state::States>,
    /// Where each of these states is in `states`: the part, and its place there.
    state_at: HashMap<u64, (usize, usize)>,
    /// The states with no place of their own: they are read where the part's others are.
    unplaced: HashSet<u64>,
    /// The representations the file gives those states: no link leads from one state into another
    /// ([`Reader::rep_closure`]).
    state_of: HashMap<u64, StateOf>,
    /// The walk is at the shapes a mapped part does not use, counted apart from `visits`: they
    /// must not use up what the file's own instances may take.
    walk_spare: bool,
    spare_visits: usize,
    /// The planned solid each one planned again stands for: its body goes in that one's place.
    again: HashMap<usize, usize>,
    /// Items the file converts exactly once (see `index`): keeping their parts would hold a
    /// second copy of the whole import for nothing.
    once: HashSet<u64>,
    /// An item placed more than once: its first instance's display, shared by every instance
    /// (with the placement that first instance had), so the part is meshed once.
    shown: HashMap<u64, (Arc<crate::body::SharedDisplay>, M4)>,
    /// How many planned solids place each item.
    uses: HashMap<u64, usize>,
    /// An item placed more than once: read and oriented where the file defines it, so each
    /// later instance is only placed (orienting meshes the whole part).
    oriented: HashMap<u64, Arc<parallel::Part>>,
    used_items: HashSet<u64>,
    /// Items already instanced for the product being read.
    node_items: HashSet<u64>,
    /// Items already instanced for the product being read, each with the placement it got: one
    /// solid mapped several times at different places is one body per place.
    node_placed: HashMap<(u64, [u64; 16]), std::ops::Range<usize>>,
    /// Occurrences and mapped representations visited so far.
    visits: usize,
    /// Items whose meshing was checked.
    unmeshed_checked: HashSet<u64>,
    /// Edges split for sheet faces (`ImportReport::split_edges`), over the parts read.
    split_edges: usize,
    /// Items sent into SMLib as an operation would send them, to say which need repair: each
    /// once per class of the placements of its instances ([`check_class`]).
    modelling_checked: HashSet<(u64, Option<[u64; 16]>)>,
    /// Run SMLib's check on the parts read ([`step_import_unchecked`] does not).
    check_parts: bool,
    /// The bodies SMLib's check is to run on ([`checks`]), one per part and class of its
    /// placements, in read order, and which of them each such pair is.
    check_jobs: Vec<checks::Job>,
    check_of: HashMap<(u64, Option<[u64; 16]>), usize>,
    /// What the checks of `check_jobs` found so far, when the read runs them itself in its
    /// steps (no worker threads: [`StepReading::step`]).
    check_outcomes: Vec<checks::Outcome>,
    bodies: Vec<ImportedBody>,
    /// Each of `bodies`: its item and placement (where a healed part goes: [`checks::Heals`]).
    instances: Vec<(u64, M4)>,
    /// Solids the walk found, in file order, to be converted into bodies afterwards (so the
    /// conversion, the long part, can be done a piece at a time: [`StepReading`]).
    plan: Vec<Planned>,
    /// What the solids of one batch (consecutive solids of one representation) share.
    batches: Vec<Batch>,
    /// Planned solids converted so far.
    converted: usize,
    /// The body each converted planned solid became (`None`: it failed).
    made: Vec<Option<usize>>,
    workers: usize,
    /// Whoever waits for the import (progress, Cancel).
    watch: Option<Arc<dyn crate::watch::Watch>>,
    /// Solid items in the file, the measure of the conversion's progress.
    solid_items: usize,
    /// The watch cancelled the import: the walk stops and the import fails.
    cancelled: bool,
    /// The figures the file states for its parts (its geometric validation properties), checked
    /// against the bodies read ([`Reader::check_stated`]).
    stated: Vec<solidcore_step::validation::Stated>,
    /// Where the file states figures: each product the walk read, at each place it read it, with
    /// its definition, whether it places products of its own, its world placement and its solids
    /// (planned-solid indices).
    read_parts: Vec<(u64, bool, M4, Vec<usize>)>,
    /// The walk stopped at [`MAX_BODIES`]: some solids were left out without a trace in the tree.
    bodies_cut: bool,
    /// Read closed-shell `SHELL_BASED_SURFACE_MODEL` entities as closed surface bodies (`true`)
    /// rather than legacy solids (`false`, for designs saved before #35269).
    pub(super) closed_surface_models: bool,
}

impl Reader {
    fn new(ex: Arc<Exchange>, workers: usize) -> Self {
        Self {
            ex,
            units: HashMap::new(),
            angle_notes: HashMap::new(),
            warnings: BTreeMap::new(),
            reps: HashMap::new(),
            rep_links: HashMap::new(),
            pd_reps: HashMap::new(),
            children: HashMap::new(),
            pd_properties: HashMap::new(),
            placements: HashMap::new(),
            colors: HashMap::new(),
            color_names: HashMap::new(),
            opacity: HashMap::new(),
            styled_items: HashMap::new(),
            invisible_targets: HashSet::new(),
            invisible: HashSet::new(),
            layer_targets: Vec::new(),
            layers: HashMap::new(),
            part_materials: HashMap::new(),
            aspect_materials: HashMap::new(),
            rep_owner: HashMap::new(),
            walk_owner: None,
            unreadable: HashMap::new(),
            shown_exactly: HashMap::new(),
            alternatives: Vec::new(),
            in_use: HashMap::new(),
            shape_of: HashMap::new(),
            within: Arc::from([]),
            shown_within: HashMap::new(),
            set_aside: HashSet::new(),
            states: Vec::new(),
            state_at: HashMap::new(),
            unplaced: HashSet::new(),
            state_of: HashMap::new(),
            walk_spare: false,
            spare_visits: 0,
            again: HashMap::new(),
            once: HashSet::new(),
            shown: HashMap::new(),
            uses: HashMap::new(),
            oriented: HashMap::new(),
            used_items: HashSet::new(),
            node_items: HashSet::new(),
            node_placed: HashMap::new(),
            visits: 0,
            unmeshed_checked: HashSet::new(),
            split_edges: 0,
            modelling_checked: HashSet::new(),
            check_parts: true,
            check_jobs: Vec::new(),
            check_of: HashMap::new(),
            check_outcomes: Vec::new(),
            bodies: Vec::new(),
            instances: Vec::new(),
            plan: Vec::new(),
            batches: Vec::new(),
            converted: 0,
            made: Vec::new(),
            workers,
            watch: None,
            solid_items: 0,
            cancelled: false,
            stated: Vec::new(),
            read_parts: Vec::new(),
            bodies_cut: false,
            closed_surface_models: true,
        }
    }

    /// Report progress; true once the import is cancelled (the walk then unwinds).
    fn stop(&mut self) -> bool {
        if self.cancelled {
            return true;
        }
        if let Some(w) = &self.watch {
            if w.cancelled() {
                self.cancelled = true;
                return true;
            }
            w.progress("converting", self.converted.min(self.solid_items), self.solid_items);
        }
        false
    }

    /// `item`'s part is not in the design: the kernel refuses its B-rep, for `why`.
    fn refused(&mut self, item: u64, why: &str) {
        let label = self.label(item);
        self.note(IssueKind::Refused, Some(item), 0, format!("{label}: not imported: {why}"));
    }

    /// A warning about the file as a whole.
    fn warn(&mut self, msg: impl Into<String>) {
        self.note(IssueKind::File, None, 0, msg);
    }

    /// A warning of `kind` about `item`'s part (`faces`: the faces it concerns), counted when it
    /// comes again.
    fn note(&mut self, kind: IssueKind, item: Option<u64>, faces: usize, msg: impl Into<String>) {
        self.warnings.entry(msg.into()).or_insert(Noted { kind, item, faces, times: 0 }).times += 1;
    }

    /// The part's own name in the file (empty: it has none).
    fn part_name(&self, item: u64) -> String {
        self.ex.get(item).and_then(|e| e.params().first()).and_then(Param::as_str).unwrap_or("").trim().to_string()
    }

    /// Indexes what the read needs from the file's entities, in id order, and counts its solid
    /// items for progress.
    fn index(&mut self) {
        let ex = self.ex.clone();
        let ex = &*ex;
        let mut pds: HashMap<u64, u64> = HashMap::new(); // PDS → definition
        let mut property_defs: BTreeMap<u64, (String, String, u64)> = BTreeMap::new(); // property → (name, description, definition)
        let mut property_reps: HashMap<u64, u64> = HashMap::new(); // property → representation
        let mut sdrs: Vec<(u64, u64)> = Vec::new(); // (PDS, rep)
        let mut cdsrs: Vec<(u64, u64)> = Vec::new(); // (relationship, PDS)
        let mut nauos: Vec<(u64, u64, u64)> = Vec::new(); // (id, parent, child)
        // Item → how many shape representations list it, and the one representation the item
        // comes from, to tell items the file converts exactly once (see `once`).
        let mut item_reps: HashMap<u64, usize> = HashMap::new();
        let mut item_rep: HashMap<u64, u64> = HashMap::new();
        // True as soon as the file can walk a product definition twice: every occurrence of a
        // component makes the reader convert the component's items again.
        let mut repeated = false;
        let mut solid_items = 0;
        let mut faced: Vec<u64> = Vec::new(); // tessellated solids and shells
        let mut outside_coloured: HashSet<u64> = HashSet::new(); // items with an outside colour
        // The entity map is ordered by id: one walk visits each entity once, in id order.
        for (&id, e) in &ex.entities {
            if solidcore_step::topology::is_solid_item(e.name()) || (tessellated::is_item(e) && !tessellated::is_piece(e)) {
                solid_items += 1;
            }
            if tessellated::is_faced(e) {
                faced.push(id);
            }
            if let Some(r) = representation(e) {
                for item in &r.0 {
                    *item_reps.entry(*item).or_default() += 1;
                    item_rep.entry(*item).or_insert(id);
                }
                self.reps.insert(id, r);
            }
            let p = e.params();
            let rf = |i: usize| p.get(i).and_then(Param::as_ref_id);
            match e.name() {
                "PRODUCT_DEFINITION_SHAPE" | "SHAPE_ASPECT" | "PROPERTY_DEFINITION" => {
                    if let Some(d) = rf(2) {
                        pds.insert(id, d);
                    }
                    if e.name() == "PROPERTY_DEFINITION" {
                        let name = p.first().and_then(Param::as_str).unwrap_or("").trim().to_string();
                        let description = p.get(1).and_then(Param::as_str).unwrap_or("").trim().to_string();
                        if let Some(d) = rf(2) {
                            property_defs.insert(id, (name, description, d));
                        }
                    }
                }
                "PROPERTY_DEFINITION_REPRESENTATION" => {
                    if let (Some(property), Some(representation)) = (rf(0), rf(1)) {
                        property_reps.insert(property, representation);
                    }
                }
                "SHAPE_DEFINITION_REPRESENTATION" => {
                    if let (Some(d), Some(r)) = (rf(0), rf(1)) {
                        sdrs.push((d, r));
                    }
                }
                "CONTEXT_DEPENDENT_SHAPE_REPRESENTATION" => {
                    repeated = true;
                    if let (Some(r), Some(d)) = (rf(0), rf(1)) {
                        cdsrs.push((r, d));
                    }
                }
                "NEXT_ASSEMBLY_USAGE_OCCURRENCE" | "ASSEMBLY_COMPONENT_USAGE" | "SPECIFIED_HIGHER_USAGE_OCCURRENCE" => {
                    repeated = true;
                    if let (Some(a), Some(b)) = (rf(3), rf(4)) {
                        nauos.push((id, a, b));
                    }
                }
                "SHAPE_REPRESENTATION_RELATIONSHIP" | "REPRESENTATION_RELATIONSHIP" if !e.is_complex() => {
                    if let (Some(a), Some(b)) = (rf(2), rf(3)) {
                        self.rep_links.entry(a).or_default().push(b);
                        self.rep_links.entry(b).or_default().push(a);
                    }
                }
                "STYLED_ITEM" | "OVER_RIDING_STYLED_ITEM" => {
                    if let Some(item) = rf(2) {
                        self.styled_items.insert(id, item);
                    }
                    if let Some(item) = rf(2)
                        && let Some((c, name, side)) =
                            [Side::Outside, Side::Any].into_iter().find_map(|side| self.find_colour(p.get(1), side).map(|(c, name)| (c, name, side)))
                    {
                        if !self.colors.contains_key(&item) {
                            if let Some(name) = name {
                                self.color_names.insert(item, name);
                            }
                            if side == Side::Outside {
                                outside_coloured.insert(item);
                            }
                        }
                        self.colors.entry(item).or_insert(c);
                        // An outside colour is not made see-through by another style's inside.
                        if (side == Side::Outside || !outside_coloured.contains(&item))
                            && let Some(t) = self.find_transparency(p.get(1), side)
                        {
                            self.opacity.entry(item).or_insert((1.0 - t).clamp(0.0, 1.0));
                        }
                    }
                }
                "INVISIBILITY" => {
                    if let Some(items) = p.first().and_then(Param::as_list) {
                        self.invisible_targets.extend(items.iter().filter_map(Param::as_ref_id));
                    }
                }
                "PRESENTATION_LAYER_ASSIGNMENT" => {
                    let name = p.first().and_then(Param::as_str).map(str::trim).unwrap_or_default();
                    if let (false, Some(items)) = (name.is_empty(), p.get(2).and_then(Param::as_list)) {
                        self.layer_targets.push((name.to_string(), items.iter().filter_map(Param::as_ref_id).collect()));
                    }
                }
                _ => {}
            }
        }
        self.solid_items = solid_items;
        self.shown_exactly = tessellated::shown_exactly(ex, &faced, item_reps.keys().copied()).into_iter().collect();
        self.alternatives = alternative::read(ex);
        for part in &self.alternatives {
            self.in_use.insert(part.definition, shapes_that(&part.shapes, |s| s.used));
            for (i, shape) in part.shapes.iter().enumerate() {
                for rep in &shape.representations {
                    *self.shape_of.entry((part.definition, *rep)).or_default() |= bit(i);
                }
            }
        }
        self.unreadable.extend(self.shown_exactly.keys().map(|item| (*item, None)));
        // An INVISIBILITY record names styled items, representations or layers; a representation
        // hides every item it lists, including the representations it is linked to, and a layer
        // (PRESENTATION_LAYER_ASSIGNMENT) every item assigned to it.
        let mut invisible = HashSet::new();
        for target in std::mem::take(&mut self.invisible_targets) {
            let mut queue = vec![self.styled_items.get(&target).copied().unwrap_or(target)];
            let mut seen = HashSet::new();
            while let Some(target) = queue.pop() {
                if !seen.insert(target) {
                    continue;
                }
                if let Some(layer) = self.ex.get(target).filter(|e| e.name() == "PRESENTATION_LAYER_ASSIGNMENT") {
                    let assigned = layer.params().get(2).and_then(Param::as_list).unwrap_or(&[]);
                    queue.extend(assigned.iter().filter_map(Param::as_ref_id).map(|i| self.styled_items.get(&i).copied().unwrap_or(i)));
                    continue;
                }
                if let Some((items, _)) = self.reps.get(&target) {
                    invisible.extend(items.iter().copied());
                    if let Some(links) = self.rep_links.get(&target) {
                        queue.extend(links.iter().copied());
                    }
                } else {
                    invisible.insert(target);
                }
            }
        }
        self.invisible = invisible;
        // A layer assigns an item, the item a styled item styles, or every item of a
        // representation and of the representations linked to it; an item on two layers is on
        // the first.
        for (name, targets) in std::mem::take(&mut self.layer_targets) {
            let mut queue: Vec<u64> = targets.iter().map(|t| self.styled_items.get(t).copied().unwrap_or(*t)).collect();
            let mut seen = HashSet::new();
            while let Some(target) = queue.pop() {
                if !seen.insert(target) {
                    continue;
                }
                if let Some((items, _)) = self.reps.get(&target) {
                    for item in items {
                        self.layers.entry(*item).or_insert_with(|| name.clone());
                    }
                    if let Some(links) = self.rep_links.get(&target) {
                        queue.extend(links.iter().copied());
                    }
                } else {
                    self.layers.entry(target).or_insert_with(|| name.clone());
                }
            }
        }
        // A property's value is the text of its representation's descriptive item; its product
        // is the definition its `PRODUCT_DEFINITION_SHAPE` (or `SHAPE_ASPECT`) names.
        for (property, (name, description, definition)) in property_defs {
            // A material property (its name and density, the CAx-IF practice) is the body's
            // physical material, read by `solidcore_step::material`, not a text property.
            if name.eq_ignore_ascii_case("material property") {
                continue;
            }
            let Some(representation) = property_reps.get(&property).copied() else { continue };
            let Some(value) = self.property_value(representation) else {
                if !name.eq_ignore_ascii_case("geometric validation property") {
                    let shown = if name.is_empty() { description } else { name };
                    self.warn(format!("property `{shown}` has no text value; skipped"));
                }
                continue;
            };
            let Some(pd) = self.product_definition_of(definition, &pds) else {
                let shown = if name.is_empty() { description } else { name };
                self.warn(format!("property `{shown}` names no product; skipped"));
                continue;
            };
            self.pd_properties.entry(pd).or_default().push((name, value));
        }
        for (d, r) in sdrs {
            if let Some(&pd) = pds.get(&d) {
                self.pd_reps.entry(pd).or_default().push(r);
            }
        }
        for (r, d) in cdsrs {
            if let Some(&nauo) = pds.get(&d) {
                self.placements.insert(nauo, r);
            }
        }
        for (id, parent, child) in nauos {
            if parent != child {
                self.children.entry(parent).or_default().push(id);
            }
        }
        // A file without component occurrences walks each product definition once, so a
        // representation reached from exactly one of them is walked once too. The walk follows
        // MAPPED_ITEM targets as the reader does: a mapping in one product can walk a
        // representation a second time from another product's node. An item that only one such
        // walk lists is converted exactly once and needs no cache entry; anything else keeps
        // every conversion, as before. A file too large to walk cheaply keeps every conversion
        // as well.
        if !repeated {
            let mut entries: HashMap<u64, usize> = HashMap::new();
            let mut seen: HashSet<u64> = HashSet::new();
            let mut queue: Vec<u64> = Vec::new();
            let mut work = 0usize;
            let mut within_budget = true;
            'pds: for reps in self.pd_reps.values() {
                seen.clear();
                queue.clear();
                queue.extend(self.rep_closure(reps));
                while let Some(r) = queue.pop() {
                    if !seen.insert(r) {
                        continue;
                    }
                    work += 1;
                    if work > MAX_CLOSURE_WORK {
                        within_budget = false;
                        break 'pds;
                    }
                    *entries.entry(r).or_default() += 1;
                    for item in self.reps.get(&r).map(|x| &x.0).into_iter().flatten() {
                        queue.extend(self.mapped_targets(*item));
                    }
                }
            }
            if within_budget {
                let mut once = HashSet::new();
                for (&item, &n) in &item_reps {
                    if n != 1 {
                        continue;
                    }
                    let Some(rep) = item_rep.get(&item) else { continue };
                    if entries.get(rep).copied() == Some(1) {
                        once.insert(item);
                    }
                }
                self.once = once;
            }
        }
    }

    /// SURFACE_STYLE_TRANSPARENT under a style list, on `side` (0 = opaque, 1 = invisible).
    fn find_transparency(&self, styles: Option<&Param>, side: Side) -> Option<f32> {
        let mut queue: Vec<u64> = styles?.as_list()?.iter().filter_map(Param::as_ref_id).collect();
        let mut seen = HashSet::new();
        while let Some(id) = queue.pop() {
            if seen.len() > 64 || !seen.insert(id) {
                continue;
            }
            let e = self.ex.get(id)?;
            if e.name() == "SURFACE_STYLE_TRANSPARENT" {
                return e.params().first().and_then(Param::as_f64).filter(|x| x.is_finite()).map(|x| x.clamp(0.0, 1.0) as f32);
            }
            if e.name() == "COLOUR_RGB" || side.leaves_out(e) {
                continue;
            }
            for r in &e.records {
                for p in &r.params {
                    match p {
                        Param::Ref(x) => queue.push(*x),
                        Param::List(v) => queue.extend(v.iter().filter_map(Param::as_ref_id)),
                        _ => {}
                    }
                }
            }
        }
        None
    }

    /// The surface colour a style list gives on `side`, with its name in the file when it has one:
    /// the first one reached (bounded search).
    fn find_colour(&self, styles: Option<&Param>, side: Side) -> Option<([f32; 3], Option<String>)> {
        let mut queue: Vec<u64> = styles?.as_list()?.iter().filter_map(Param::as_ref_id).collect();
        let mut seen = HashSet::new();
        while let Some(id) = queue.pop() {
            if seen.len() > 64 || !seen.insert(id) {
                continue;
            }
            let e = self.ex.get(id)?;
            // A curve or point style colours the edges or points of the item, not its surface, and
            // a surface style's boundary, silhouette or grid lines are curves drawn on it: their
            // colour must not become the solid's (#12291).
            if matches!(
                e.name(),
                "CURVE_STYLE"
                    | "CURVE_STYLE_RENDERING"
                    | "POINT_STYLE"
                    | "SYMBOL_STYLE"
                    | "TEXT_STYLE"
                    | "NULL_STYLE"
                    | "SURFACE_STYLE_BOUNDARY"
                    | "SURFACE_STYLE_SILHOUETTE"
                    | "SURFACE_STYLE_SEGMENTATION_CURVE"
                    | "SURFACE_STYLE_CONTROL_GRID"
                    | "SURFACE_STYLE_PARAMETER_LINE"
            ) || side.leaves_out(e)
            {
                continue;
            }
            if e.name() == "COLOUR_RGB" {
                let p = e.params();
                let c = |i: usize| p.get(i).and_then(Param::as_f64).map(|x| x.clamp(0.0, 1.0) as f32);
                let name = p.first().and_then(Param::as_str).and_then(crate::body::colour_name);
                return Some(([c(1)?, c(2)?, c(3)?], name));
            }
            if e.name() == "DRAUGHTING_PRE_DEFINED_COLOUR" {
                let named = e.params().first().and_then(Param::as_str).unwrap_or("");
                let name = crate::body::colour_name(named);
                return Some((
                    match named {
                        "red" => [1.0, 0.0, 0.0],
                        "green" => [0.0, 1.0, 0.0],
                        "blue" => [0.0, 0.0, 1.0],
                        "yellow" => [1.0, 1.0, 0.0],
                        "magenta" => [1.0, 0.0, 1.0],
                        "cyan" => [0.0, 1.0, 1.0],
                        "black" => [0.0, 0.0, 0.0],
                        _ => [1.0, 1.0, 1.0],
                    },
                    name,
                ));
            }
            fn walk(p: &Param, out: &mut Vec<u64>, depth: usize) {
                match p {
                    Param::Ref(r) => out.push(*r),
                    Param::List(v) | Param::Typed(_, v) if depth < 4 => v.iter().for_each(|x| walk(x, out, depth + 1)),
                    _ => {}
                }
            }
            for r in &e.records {
                for p in &r.params {
                    walk(p, &mut queue, 0);
                }
            }
        }
        None
    }

    fn units_of(&mut self, rep: u64) -> Units {
        let ctx = self.reps.get(&rep).and_then(|r| r.1);
        // A context's length unit that the file leaves out or cannot be read is said once, when
        // the context is first read; its lengths still read as they always have.
        if let Some(id) = ctx
            && !self.units.contains_key(&id)
            && let Some(why) = solidcore_step::units::length_unit_note(&self.ex, id)
        {
            self.note(IssueKind::File, None, 0, format!("representation context #{id}: {why}"));
        }
        self.note_angle_unit(rep, ctx);
        context_units(&self.ex, ctx, &mut self.units)
    }

    /// A context's angle unit that the file leaves out or cannot be read is said once, and only
    /// when an item of one of its representations reads an angle.
    fn note_angle_unit(&mut self, rep: u64, ctx: Option<u64>) {
        let (Some(id), Some((items, _))) = (ctx, self.reps.get(&rep)) else { return };
        let ex = &self.ex;
        let (pending, seen) = self.angle_notes.entry(id).or_insert_with(|| (solidcore_step::units::angle_unit_note(ex, id), HashSet::new()));
        if pending.is_some()
            && solidcore_step::units::reads_angle(ex, items, seen)
            && let Some(why) = pending.take()
        {
            self.warn(format!("representation context #{id}: {why}"));
        }
    }

    /// The placement an item states: an AXIS2_PLACEMENT's frame, or a
    /// CARTESIAN_TRANSFORMATION_OPERATOR_3D, uniform or not: its axes (derived as the STEP reader
    /// derives them, `solidcore_step::read::operator_axes`), scales and origin (an omitted scale 1,
    /// an omitted second or third scale the first).
    fn placement_matrix(&mut self, item: u64, u: Units) -> R<M4> {
        let reader = solidcore_step::read::Reader::new(&self.ex, u.units);
        let e = self.ex.get(item).ok_or_else(|| format!("missing entity #{item}"))?;
        if matches!(e.name(), "CARTESIAN_TRANSFORMATION_OPERATOR_3D" | "CARTESIAN_TRANSFORMATION_OPERATOR_3D_NON_UNIFORM") {
            let p = solidcore_record::step::product::operator_attributes(e);
            let o = reader.point(p.get(2).and_then(Param::as_ref_id).ok_or("transformation without origin")?)?;
            let direction = |i: usize| -> R<Option<[f64; 3]>> {
                match p.get(i) {
                    None | Some(Param::Null) => Ok(None),
                    Some(Param::Ref(id)) => reader.direction(*id).map(Some),
                    _ => Err("invalid transformation direction".into()),
                }
            };
            let scale = |i: usize, default: f64| -> R<f64> {
                match p.get(i) {
                    None | Some(Param::Null) => Ok(default),
                    Some(v) => v.as_f64().filter(|x| x.is_finite() && *x != 0.0).ok_or_else(|| "invalid transformation scale".into()),
                }
            };
            let sx = scale(3, 1.0)?;
            let (sy, sz) = (scale(5, sx)?, scale(6, sx)?);
            let [x, y, z] = solidcore_step::read::operator_axes(direction(0)?, direction(1)?, direction(4)?, "transformation axes")?;
            let col = |d: [f64; 3], s: f64| [d[0] * s, d[1] * s, d[2] * s, 0.0];
            let m = [col(x, sx), col(y, sy), col(z, sz), [o[0], o[1], o[2], 1.0]];
            if !m.iter().flatten().all(|x| x.is_finite()) {
                return Err("invalid transformation scale".into());
            }
            let det = linear_det(&m);
            if !det.is_finite() || det == 0.0 {
                return Err("singular transformation".into());
            }
            return Ok(m);
        }
        Ok(frame_matrix(&reader.frame(item)?))
    }

    /// The physical materials the file states ([`solidcore_step::material::read`]): each part's,
    /// by its product definition, and each shape aspect's, by its part and item. A body takes its
    /// part's material where the walk reads it ([`Batch::owner`]), so a solid two parts share
    /// comes in with each part's own, and a solid a mapped item places with the part that maps
    /// it.
    fn read_materials(&mut self) {
        use solidcore_step::material::{Target, read};
        for s in read(&self.ex) {
            let material = FileMaterial { name: s.name, density: s.density };
            match s.target {
                Target::Definition(pd) => {
                    self.part_materials.entry(pd).or_insert(material);
                }
                Target::Items { definition: Some(pd), items } => {
                    for item in items {
                        self.aspect_materials.entry((pd, item)).or_insert_with(|| material.clone());
                    }
                }
                Target::Items { definition: None, .. } => {}
            }
        }
    }

    /// The parts that own each representation ([`Reader::rep_owner`]), once the states to read are
    /// known: where a material, an alternative shape or a state may need it.
    fn read_owners(&mut self) {
        if self.part_materials.is_empty() && self.aspect_materials.is_empty() && self.alternatives.is_empty() && self.states.is_empty() {
            return;
        }
        let mut owned: Vec<(u64, Vec<u64>)> = self.pd_reps.iter().map(|(pd, reps)| (*pd, reps.clone())).collect();
        owned.sort();
        for (pd, reps) in owned {
            for r in self.rep_closure(&reps) {
                let owners = self.rep_owner.entry(r).or_default();
                if !owners.contains(&pd) {
                    owners.push(pd);
                }
            }
        }
    }

    /// The material the file states for planned solid `item` of `batch`: its part's shape
    /// aspect's, else its part's.
    fn material_of(&self, item: u64, batch: &Batch) -> Option<FileMaterial> {
        let pd = batch.owner?;
        self.aspect_materials.get(&(pd, item)).or_else(|| self.part_materials.get(&pd)).cloned()
    }

    /// Representations of a product (its own shape representations and those linked to them).
    fn rep_closure(&self, roots: &[u64]) -> Vec<u64> {
        let mut seen: Vec<u64> = Vec::new();
        let mut stack: Vec<u64> = roots.to_vec();
        // A link between the shapes of two states of a part, also one through a representation
        // between them, does not make them the shape of one.
        let mut within: Vec<(u64, u64)> = roots.iter().filter_map(|r| self.state_of.get(r)).map(|of| (of.part, of.state)).collect();
        let (mut in_use, mut left_out) = (Vec::new(), Vec::new());
        loop {
            while let Some(r) = stack.pop() {
                if seen.contains(&r) || seen.len() > 1024 {
                    continue;
                }
                if let Some(of) = self.state_of.get(&r).filter(|_| !roots.contains(&r)) {
                    match within.iter().find(|(part, _)| *part == of.part) {
                        Some((_, state)) if *state != of.state => continue,
                        Some(_) => {}
                        None if of.left_out => {
                            left_out.push((*of, r));
                            continue;
                        }
                        None => in_use.push(of.part),
                    }
                }
                seen.push(r);
                if let Some(l) = self.rep_links.get(&r) {
                    stack.extend(l.iter().copied());
                }
            }
            // The shape of a state left out may also be that of another part. It is so where no link
            // leads to the state in use, and then it is this part's in the one state there is.
            let free = |of: &StateOf| !in_use.contains(&of.part) && !within.iter().any(|(part, _)| *part == of.part);
            let Some(next) = left_out.iter().map(|(of, _)| *of).filter(free).min_by_key(|of| of.at) else { return seen };
            within.push((next.part, next.state));
            stack.extend(left_out.iter().filter(|(of, _)| of.state == next.state).map(|(_, r)| *r));
        }
    }

    fn mapped_item(&self, item: u64) -> Option<MappedItem> {
        let e = self.ex.get(item).filter(|e| e.name() == "MAPPED_ITEM")?;
        let map = self.ex.get(e.params().get(1)?.as_ref_id()?)?;
        Some(MappedItem {
            rep: map.params().get(1)?.as_ref_id()?,
            origin: map.params().first()?.as_ref_id()?,
            target: e.params().get(2)?.as_ref_id()?,
        })
    }

    /// Representations a MAPPED_ITEM walks (empty for any other item).
    fn mapped_targets(&self, item: u64) -> Vec<u64> {
        self.mapped_item(item).map(|map| self.rep_closure(&[map.rep])).unwrap_or_default()
    }

    fn mapped_placement(&mut self, map: &MappedItem, units: Units, world: &M4) -> R<M4> {
        let source_units = self.units_of(map.rep);
        let target = self.placement_matrix(map.target, units);
        let origin = self.placement_matrix(map.origin, source_units);
        let placement = mat_mul(world, &mat_mul(&target?, &placement_inverse(&origin?)));
        if placement.iter().flatten().any(|v| !v.is_finite()) {
            return Err("non-finite composed placement".into());
        }
        Ok(placement)
    }

    /// Shapes reached by a usable mapping, starting from product-owned representations.
    /// Count every visit as the import walk does, even if two mappings place the same
    /// shape at the same position. The scan may decline to omit a source if the
    /// remaining walk can reach a visit or body limit.
    fn mapped_shapes(&mut self, reps: impl Iterator<Item = u64>, work: &mut usize) -> Option<HashSet<u64>> {
        let mut frontier: Vec<_> = reps.map(|rep| (rep, IDENTITY)).collect();
        let mut mapped = HashSet::new();
        let mut closures = HashMap::new();
        let mut bodies = 0usize;
        let limit = MAX_CLOSURE_WORK.min(MAX_VISITS);
        for depth in 0..=MAX_ASSEMBLY_DEPTH {
            let mut next = Vec::new();
            for (rep, world) in frontier {
                let Some((items, _)) = self.reps.get(&rep) else { continue };
                *work += items.len();
                if *work > limit {
                    return None;
                }
                let mut maps = Vec::new();
                for &item in items {
                    let Some(entity) = self.ex.get(item) else { continue };
                    match entity.name() {
                        name if body_item(rep, name) => {
                            bodies += solidcore_step::topology::items(&self.ex, item).len();
                            if bodies > MAX_BODIES {
                                return None;
                            }
                        }
                        "MAPPED_ITEM" if depth < MAX_ASSEMBLY_DEPTH => maps.extend(self.mapped_item(item)),
                        _ => {}
                    }
                }
                if maps.is_empty() {
                    continue;
                }
                let units = self.units_of(rep);
                for map in maps {
                    let Ok(placement) = self.mapped_placement(&map, units, &world) else { continue };
                    // Only a regular placement covers a shape. A nested operator may
                    // still undo an ill-conditioned scale, so keep walking the map.
                    let regular = solidcore_ops::affine::inverse(&placement).is_ok();
                    let shapes = closures.entry(map.rep).or_insert_with(|| self.rep_closure(&[map.rep]));
                    *work += shapes.len();
                    if *work > limit {
                        return None;
                    }
                    for &shape in shapes.iter() {
                        if regular {
                            mapped.insert(shape);
                        }
                        next.push((shape, placement));
                    }
                }
            }
            if next.is_empty() {
                break;
            }
            frontier = next;
        }
        Some(mapped)
    }

    /// A flat file can define its parts as mapped shapes. Omit a template when all of
    /// its shapes are reached from a root that will be kept. A cycle alone cannot
    /// hide all its products. A mapping places the shape in use, so the part's
    /// alternatives need not be mapped, unless `every_shape` counts.
    fn mapped_template_products(&mut self, roots: &[u64], every_shape: bool) -> HashSet<u64> {
        let limit = MAX_CLOSURE_WORK.min(MAX_VISITS);
        if !(2..=limit).contains(&roots.len()) || !self.children.is_empty() {
            return HashSet::new();
        }
        let used: HashMap<u64, u64> = self.alternatives.iter().map(|p| (p.definition, shapes_that(&p.shapes, |s| s.used))).collect();
        let is_unused = |pd: u64, rep: u64| !every_shape && used.get(&pd).zip(self.shape_of.get(&(pd, rep))).is_some_and(|(used, of)| used & of == 0);
        let mut products = Vec::new();
        let mut work = roots.len();
        for &pd in roots {
            let Some(reps) = self.pd_reps.get(&pd).filter(|reps| !reps.is_empty()) else { continue };
            let mut shapes = self.rep_closure(reps);
            work += shapes.len();
            if work > limit {
                return HashSet::new();
            }
            shapes.retain(|rep| !is_unused(pd, *rep));
            products.push((pd, shapes));
        }
        let Some(sources) = self.mapped_shapes(products.iter().flat_map(|(_, shapes)| shapes.iter().copied()), &mut work) else {
            return HashSet::new();
        };
        let (templates, kept): (Vec<_>, Vec<_>) = products.into_iter().partition(|(_, shapes)| shapes.iter().all(|rep| sources.contains(rep)));
        if templates.is_empty() || kept.is_empty() {
            return HashSet::new();
        }
        let Some(placed) = self.mapped_shapes(kept.iter().flat_map(|(_, shapes)| shapes.iter().copied()), &mut work) else { return HashSet::new() };
        templates.into_iter().filter(|(_, shapes)| shapes.iter().all(|rep| placed.contains(rep))).map(|(pd, _)| pd).collect()
    }

    fn label(&self, item: u64) -> String {
        let name = self.part_name(item);
        if name.is_empty() { format!("solid #{item}") } else { format!("solid '{name}'") }
    }

    fn failure_label(&self, item: u64, batch: usize) -> String {
        if self.ex.get(item).is_some_and(tessellated::is_item) {
            let product = self.batches.get(batch).map_or("Import", |b| b.product.as_str());
            format!("product '{product}', tessellated item #{item}")
        } else {
            self.label(item)
        }
    }

    /// Bodies of a representation's items (following mapped items), placed by `m`.
    fn rep_bodies(&mut self, rep: u64, m: &M4, path: &[String], product: &str, instance: Option<&str>, out: &mut Vec<usize>, depth: usize) {
        if depth > MAX_ASSEMBLY_DEPTH {
            self.warn("mapped items nested too deeply");
            return;
        }
        if self.walk_spare {
            self.spare_visits += 1;
            if self.spare_visits > MAX_VISITS {
                return;
            }
        } else {
            self.visits += 1;
            if self.visits > MAX_VISITS {
                self.warn(format!("more than {MAX_VISITS} component instances: the rest are left out"));
                return;
            }
        }
        let u = self.units_of(rep);
        let mut items = self.reps.get(&rep).map(|r| r.0.clone()).unwrap_or_default().into_iter().peekable();
        while let Some(item) = items.next() {
            if self.stop() {
                return;
            }
            let Some(e) = self.ex.get(item) else { continue };
            match e.name() {
                name if body_item(rep, name) => {
                    // Only batch consecutive solids: mapped items must retain traversal and
                    // first-use unit/cache order. Bound temporary geometry independently of file size.
                    let mut batch = vec![item];
                    let capacity = MAX_BODIES.saturating_sub(self.bodies_so_far()).min(64);
                    while batch.len() < capacity && items.peek().is_some_and(|id| self.ex.get(*id).is_some_and(|e| body_item(rep, e.name()))) {
                        if let Some(next) = items.next() {
                            batch.push(next);
                        }
                    }
                    let id = self.batches.len();
                    self.batches.push(Batch {
                        m: *m,
                        path: path.to_vec(),
                        product: product.to_string(),
                        instance: instance.map(str::to_string),
                        owner: self.walk_owner,
                    });
                    let comes_in = self.comes_in(&self.within);
                    for item in batch {
                        self.used_items.insert(item);
                        if self.node_items.contains(&item) {
                            continue;
                        }
                        let mut key = [0u64; 16];
                        for (k, x) in key.iter_mut().zip(m.iter().flatten()) {
                            *k = (*x + 0.0).to_bits();
                        }
                        if let Some(slots) = self.node_placed.get(&(item, key)).cloned() {
                            // In use here where it was only another view of a part: it comes in.
                            slots.clone().for_each(|slot| self.note_within(slot));
                            if comes_in {
                                self.bring_in(slots);
                            }
                            continue;
                        }
                        if !comes_in && self.set_aside.len() >= MAX_BODIES {
                            continue;
                        }
                        if comes_in && self.bodies_so_far() >= MAX_BODIES {
                            self.bodies_cut = true;
                            self.warn(format!("more than {MAX_BODIES} bodies: the rest are left out"));
                            return;
                        }
                        // The node lists the planned solids (a surface model's closed shells
                        // beside its sheet are solids of their own, in the model's colour); each
                        // becomes a body index once converted.
                        let first = self.plan.len();
                        for piece in solidcore_step::topology::items(&self.ex, item) {
                            if piece != item {
                                if let Some(c) = self.colors.get(&item).copied() {
                                    if !self.colors.contains_key(&piece)
                                        && let Some(name) = self.color_names.get(&item).cloned()
                                    {
                                        self.color_names.insert(piece, name);
                                    }
                                    self.colors.entry(piece).or_insert(c);
                                }
                                if let Some(o) = self.opacity.get(&item).copied() {
                                    self.opacity.entry(piece).or_insert(o);
                                }
                                // A shape aspect's material for the model is its pieces' too.
                                if let Some(pd) = self.walk_owner
                                    && let Some(m) = self.aspect_materials.get(&(pd, item)).cloned()
                                {
                                    self.aspect_materials.entry((pd, piece)).or_insert(m);
                                }
                            }
                            out.push(self.plan.len());
                            self.note_within(self.plan.len());
                            if comes_in {
                                *self.uses.entry(piece).or_default() += 1;
                            } else {
                                self.set_aside.insert(self.plan.len());
                            }
                            self.plan.push(Planned { item: piece, units: u, batch: id });
                        }
                        self.node_placed.insert((item, key), first..self.plan.len());
                    }
                }
                "MAPPED_ITEM" => {
                    let Some(map) = self.mapped_item(item) else { continue };
                    match self.mapped_placement(&map, u, m) {
                        Ok(mm) => {
                            // Another part's own shape, mapped here, is read as that part's (the
                            // first by id, of several); one this part owns too stays this part's,
                            // whichever has the lower id (#25169 review, raised by CodeRabbit).
                            let (outer, outer_spare, outer_within) = (self.walk_owner, self.walk_spare, self.within.clone());
                            let own = self.rep_closure(&[map.rep]);
                            let owners = self.rep_owner.get(&map.rep).filter(|owners| !outer.is_some_and(|pd| owners.contains(&pd)));
                            let shown = match owners {
                                Some(owners) => {
                                    self.walk_owner = owners.first().copied();
                                    self.mapped_as(map.rep, own, owners)
                                }
                                None => own.into_iter().map(|rep| (rep, None, Vec::new())).collect(),
                            };
                            let owner = self.walk_owner;
                            for (r, instead, within) in shown {
                                self.walk_owner = instead.or(owner);
                                self.walk_spare = outer_spare || instead.is_some();
                                self.within = outer_within.iter().copied().chain(within).collect();
                                self.rep_bodies(r, &mm, path, product, instance, out, depth + 1);
                            }
                            (self.walk_owner, self.walk_spare, self.within) = (outer, outer_spare, outer_within);
                        }
                        Err(e) => self.warn(format!("mapped item #{item}: {e}")),
                    }
                }
                _ => {}
            }
        }
    }

    /// The shapes of the part `pd`, where the file gives it alternatives or several states.
    fn shapes(&self, pd: u64) -> &[alternative::Shape] {
        let at = self.alternatives.binary_search_by_key(&pd, |p| p.definition).ok();
        let shapes = at.and_then(|i| self.alternatives.get(i)).map(|p| p.shapes.as_slice());
        shapes.or_else(|| self.state(pd).map(|(s, _)| s.shapes.as_slice())).unwrap_or_default()
    }

    /// The state `pd` is of a part, with its place among the part's states.
    fn state(&self, pd: u64) -> Option<(&state::State, usize)> {
        let (part, at) = self.state_at.get(&pd)?;
        Some((self.states.get(*part)?.get(*at)?, *at))
    }

    /// The part in several states that `pd` is one of, where the walk comes to that state; `None`
    /// for any other part, and for a view that is no state.
    fn within_state(&self, pd: u64) -> Option<Within> {
        let (state, at) = self.state(pd).filter(|(s, _)| !s.apart)?;
        Some(Within { part: state.formation, shapes: bit(at), states: true, placed: false })
    }

    /// The states that can stand in for the state `pd` of a part, where that one has its place: those
    /// with no place of their own.
    fn other_states(&self, pd: u64) -> Vec<u64> {
        let states = self.state_at.get(&pd).filter(|_| self.within_state(pd).is_some()).and_then(|(part, _)| self.states.get(*part));
        let others = states.into_iter().flatten().filter(|s| !s.apart).map(|s| s.definition);
        others.filter(|other| *other != pd && self.unplaced.contains(other)).collect()
    }

    /// The shapes `#rep` is of the part `pd`, where the file gives that several.
    fn shapes_of(&self, pd: u64, rep: u64) -> u64 {
        self.shape_of.get(&(pd, rep)).copied().unwrap_or_default()
    }

    /// What the walk is reading in the representation `#rep` of the part `pd`, at a place of its own.
    fn within_part(&self, pd: u64, rep: u64) -> impl Iterator<Item = Within> + use<> {
        let shapes = Some(self.shapes_of(pd, rep)).filter(|shapes| *shapes != 0);
        self.within_state(pd).into_iter().chain(shapes.map(|shapes| Within { part: pd, shapes, states: false, placed: false }))
    }

    /// What a mapping of `#rep`, the own shape of the parts `owners`, places: `own` (it and those
    /// linked to it) and, only for the case that they give no body, the other shapes and states that
    /// can stand in for it, each with the part it is of, where it is one of these, and what it is
    /// within. The part's other main shapes are no stand-ins: they have places of their own.
    fn mapped_as(&self, rep: u64, own: Vec<u64>, owners: &[u64]) -> Vec<(u64, Option<u64>, Vec<Within>)> {
        // A link to a shape in use makes it one mapping of the part: the shape in use comes in.
        let of = |pd: u64| own.iter().fold(0, |bits, rep| bits | self.shapes_of(pd, *rep));
        let main = owners.iter().copied().find(|pd| of(*pd) & shapes_that(self.shapes(*pd), |s| s.used) != 0);
        let Some(part) = main.or(owners.first().copied()) else { return own.into_iter().map(|rep| (rep, None, Vec::new())).collect() };
        let mapped = if main.is_some() { of(part) } else { self.shapes_of(part, rep) };
        let in_use = self.in_use.get(&part).copied().unwrap_or_default();
        // A design from before the reader knew alternatives holds every shape there is.
        let every = shapes_that(self.shapes(part), |_| true) == in_use;
        // An alternative is mapped for itself, and not with the shapes linked to it.
        let placed = main.is_none();
        let is = if placed && !every { mapped } else { u64::MAX };
        // So is a state with no other place, and one that another state is made of.
        let mut state = self.within_state(part).filter(|_| !placed);
        let alone = state.is_some_and(|s| self.unplaced.contains(&part) || self.within.iter().any(|w| w.part == s.part));
        if let Some(state) = &mut state {
            state.placed = alone;
        }
        let within =
            |shapes: u64| state.into_iter().chain((shapes != 0).then_some(Within { part, shapes, states: false, placed })).collect::<Vec<Within>>();
        let mut seen: HashSet<u64> = own.iter().copied().collect();
        let own = own.into_iter().map(|rep| (rep, self.shapes_of(part, rep))).filter(|(_, of)| *of == 0 || of & is != 0);
        let mut out: Vec<_> = own.map(|(rep, of)| (rep, None, within(of & is))).collect();
        if placed || self.spare_visits > MAX_VISITS {
            return out;
        }
        if !every {
            // One the design holds beside the shape mapped has a place of its own too.
            let free = if mapped & in_use == 0 { u64::MAX } else { !in_use };
            let spare = free & shapes_that(self.shapes(part), |s| !s.used);
            let others = self.shapes(part).iter().flat_map(|s| &s.representations).filter(|rep| self.shapes_of(part, **rep) & spare != 0);
            out.extend(others.filter(|rep| seen.insert(**rep)).map(|rep| (*rep, Some(part), within(self.shapes_of(part, *rep) & spare))));
        }
        for other in self.other_states(part).into_iter().filter(|_| !alone) {
            let reps = self.pd_reps.get(&other).map(|reps| self.rep_closure(reps)).unwrap_or_default();
            out.extend(reps.into_iter().map(|rep| (rep, Some(other), self.within_part(other, rep).collect())));
        }
        out
    }

    /// Whether a solid read `within` these shapes comes in: each of them is in use.
    fn comes_in(&self, within: &[Within]) -> bool {
        within.iter().all(|w| w.placed || self.in_use.get(&w.part).is_none_or(|used| used & w.shapes != 0))
    }

    /// Note that the walk came to the planned solid at `slot` within the shapes it is reading.
    fn note_within(&mut self, slot: usize) {
        if !self.within.is_empty() {
            let shown = self.shown_within.entry(slot).or_default();
            if shown.len() < MAX_WITHIN && !shown.contains(&self.within) {
                shown.push(self.within.clone());
            }
        }
    }

    /// What each planned solid that is not set aside came in within.
    fn came_within(&self) -> impl Iterator<Item = (&Planned, &Arc<[Within]>)> {
        let shown = self.shown_within.iter().filter(|(slot, _)| !self.set_aside.contains(slot));
        let shown = shown.filter_map(|(slot, within)| Some((self.plan.get(*slot)?, within)));
        shown.flat_map(|(p, within)| within.iter().map(move |w| (p, w))).filter(|(_, within)| self.comes_in(within))
    }

    /// The shapes of each part that gave a body where the part has them in use, and, `placed`,
    /// where a mapping places them for themselves.
    fn shapes_in(&self, placed: bool) -> HashMap<u64, u64> {
        let read = self.read_items();
        let mut came: HashMap<u64, u64> = HashMap::new();
        for w in self.came_within().filter(|(p, _)| read.contains(&p.item)).flat_map(|(_, within)| within.iter()) {
            let used = self.in_use.get(&w.part).copied().unwrap_or_default();
            if placed || !w.placed {
                *came.entry(w.part).or_default() |= if w.placed { w.shapes } else { w.shapes & used };
            }
        }
        came
    }

    /// The items of `part` left out with its shapes that are not in use.
    fn left_out(&self, part: &alternative::Part) -> HashSet<u64> {
        let in_use = self.in_use.get(&part.definition).copied().unwrap_or_default();
        part.left_out(|i| in_use & bit(i) != 0).into_iter().collect()
    }

    /// The `planned` solids but for those of a state that is not in use: these are not missing from
    /// the part.
    fn of_states_in_use(&self, planned: &[usize]) -> Vec<usize> {
        let other = |w: &Within| w.states && !self.comes_in(&[*w]);
        let others = |slot: &usize| self.shown_within.get(slot).is_some_and(|shown| shown.iter().all(|within| within.iter().any(other)));
        planned.iter().copied().filter(|slot| !self.set_aside.contains(slot) || !others(slot)).collect()
    }

    /// Take the planned solids at `slots` out of [`Self::set_aside`].
    fn bring_in(&mut self, slots: impl IntoIterator<Item = usize>) {
        for i in slots {
            if self.set_aside.remove(&i)
                && let Some(p) = self.plan.get(i)
            {
                *self.uses.entry(p.item).or_default() += 1;
            }
        }
    }

    /// Bodies made, and planned ones still to convert (the most a failure can leave out).
    fn bodies_so_far(&self) -> usize {
        (self.bodies.len() + self.plan.len() - self.converted).saturating_sub(self.set_aside.len())
    }

    /// Convert the next batch of planned solids into bodies; false once every one is done.
    /// `single`: one solid at a time (the caller wants short steps and has no worker threads).
    fn convert_next(&mut self, single: bool) -> bool {
        self.convert_window(single, None)
    }

    /// The items a body was read from.
    fn read_items(&self) -> HashSet<u64> {
        self.bodies.iter().map(|b| b.source_item).collect()
    }

    /// Plan the tessellations whose exact body gave none, each instance of them again: the
    /// triangles are then all there is of the part. So is the next best of a part's shapes, where
    /// the one before it gave that part no body. Whether there is any; only once for each.
    fn plan_fallbacks(&mut self) -> bool {
        loop {
            let read = self.read_items();
            let lost: HashSet<u64> =
                self.shown_exactly.iter().filter(|(_, by)| !by.iter().any(|item| read.contains(item))).map(|(item, _)| *item).collect();
            // Of a shape or state not in use nothing is missing: its exact body was not read either.
            let mut again: BTreeSet<usize> =
                self.plan.iter().enumerate().filter(|(i, p)| lost.contains(&p.item) && !self.set_aside.contains(i)).map(|(i, _)| i).collect();
            let lost: HashSet<u64> = again.iter().filter_map(|i| self.plan.get(*i)).map(|p| p.item).collect();
            self.shown_exactly.retain(|item, _| !lost.contains(item));
            self.unreadable.retain(|item, _| !lost.contains(item));
            let next = self.next_shapes(&read);
            for (part, shape) in &next {
                *self.in_use.entry(*part).or_default() |= shape;
            }
            let comes_in = |slot: &usize| self.shown_within.get(slot).into_iter().flatten().any(|within| self.comes_in(within));
            let aside: Vec<usize> = if next.is_empty() { Vec::new() } else { self.set_aside.iter().copied().filter(comes_in).collect() };
            for item in aside.iter().filter_map(|i| self.plan.get(*i)).map(|p| p.item) {
                // It also shows a body of another part, which came in.
                if self.shown_exactly.remove(&item).is_some() {
                    self.unreadable.remove(&item);
                }
            }
            self.bring_in(aside.iter().copied());
            again.extend(aside);
            if self.plan_again(again) {
                return true;
            }
            if lost.is_empty() && next.is_empty() {
                return false;
            }
        }
    }

    /// The next best shape of each part that has a place where none of those in use gave a body.
    fn next_shapes(&self, read: &HashSet<u64>) -> BTreeMap<u64, u64> {
        let own = |within: &Arc<[Within]>| within.iter().filter(|w| !w.placed).map(|w| w.part).collect::<Vec<u64>>();
        let (mut wanted, mut came) = (HashSet::new(), HashSet::new());
        for (p, within) in self.came_within() {
            if read.contains(&p.item) { came.extend(own(within)) } else { wanted.extend(own(within)) }
        }
        let mut next = BTreeMap::new();
        let parts = self.alternatives.iter().map(|p| (p.definition, shapes_that(&p.shapes, |_| true)));
        // A view that is a part of its own is there for itself, not in place of a state.
        let states = self.states.iter().filter_map(|states| Some((states.first()?.formation, shapes_that(states, |s| !s.apart))));
        for (part, shapes) in parts.chain(states).filter(|(part, _)| wanted.contains(part) && !came.contains(part)) {
            let left = shapes & !self.in_use.get(&part).copied().unwrap_or_default();
            if left != 0 {
                next.insert(part, left.isolate_lowest_one());
            }
        }
        // Where the shape of one part maps another one, that one's next shape comes first: with it
        // the outer part has a body, and needs no other shape. So do a state's own shapes before
        // the next state.
        let mut outer: HashSet<u64> = HashSet::new();
        for (_, within) in self.came_within().filter(|_| next.len() > 1) {
            let waiting: Vec<u64> = own(within).into_iter().filter(|part| next.contains_key(part)).collect();
            if let Some((inner, others)) = waiting.split_last() {
                outer.extend(others.iter().filter(|part| *part != inner));
            }
        }
        if next.keys().any(|part| !outer.contains(part)) {
            next.retain(|part, _| !outer.contains(part));
        }
        next
    }

    /// Plan the solids at `slots` of the plan once more, each for the place it has there. Whether
    /// there is any.
    fn plan_again(&mut self, slots: BTreeSet<usize>) -> bool {
        // One planned a third time still stands for its first place.
        let places: BTreeSet<usize> = slots.into_iter().map(|i| self.again.get(&i).copied().unwrap_or(i)).collect();
        let first = self.plan.len();
        for i in places {
            if let Some(p) = self.plan.get(i) {
                let planned = Planned { item: p.item, units: p.units, batch: p.batch };
                self.again.insert(self.plan.len(), i);
                self.plan.push(planned);
            }
        }
        self.plan.len() > first
    }

    /// The states the file gives its parts in. `roots`: the products no assembly has as a component,
    /// of which `templates` are placed by mapped items; `components`: the others.
    fn read_states(&mut self, roots: &[u64], templates: &HashSet<u64>, components: &HashSet<u64>) {
        let roots = roots.iter().map(|pd| (*pd, templates.contains(pd)));
        let parts = roots.chain(components.iter().map(|pd| (*pd, true))).filter(|(pd, _)| !self.children.contains_key(pd)).collect();
        self.states = state::read(&self.ex, &parts);
    }

    /// Hold the walk to one state of a part ([`Self::state_of`]). `left_out`: the states that do not
    /// come in.
    fn part_states(&mut self, left_out: &HashSet<u64>) {
        self.state_of.clear();
        let mut shared = HashSet::new();
        for (at, state) in self.states.iter().flat_map(|states| states.iter().enumerate()) {
            for rep in state.shapes.iter().filter_map(|s| s.representations.first()) {
                let of = StateOf { part: state.formation, state: state.definition, at, left_out: left_out.contains(&state.definition) };
                if self.state_of.insert(*rep, of).is_some_and(|other| other.state != of.state) {
                    shared.insert(*rep);
                }
            }
        }
        // One that is the shape of two states is no boundary between them.
        self.state_of.retain(|rep, _| !shared.contains(rep));
    }

    /// Say which states come in, now that it is known which have no place of their own: `unplaced`.
    fn place_states(&mut self, unplaced: &HashSet<u64>) {
        for (part, states) in self.states.iter().enumerate() {
            for (at, state) in states.iter().enumerate() {
                self.state_at.insert(state.definition, (part, at));
                if self.in_use.contains_key(&state.definition) {
                    continue;
                }
                // Its shapes all belong together, as the file names no alternatives of it.
                self.in_use.insert(state.definition, shapes_that(&state.shapes, |_| true));
                for (i, shape) in state.shapes.iter().enumerate() {
                    for rep in &shape.representations {
                        *self.shape_of.entry((state.definition, *rep)).or_default() |= bit(i);
                    }
                }
            }
            if let Some(first) = states.first() {
                self.in_use.insert(first.formation, shapes_that(states, |s| !s.apart && !unplaced.contains(&s.definition)));
            }
        }
        self.unplaced.clone_from(unplaced);
    }

    /// The states to leave out, by their definitions, and the items of each: all but the main one of
    /// a part, or, of a part that a design holds in other states (`saved`: the product tree it kept
    /// of its import), all but those. A part a design holds in every state, as one from before the
    /// reader knew states does, is no longer in [`Self::states`]: each state stays a part.
    fn leave_out_states(&mut self, saved: Option<&[StepNode]>) -> HashMap<u64, Vec<u64>> {
        let held = saved.map(|saved| self.states_held(saved));
        let mut left_out = HashMap::new();
        let items = |s: &&state::State| (s.definition, s.shapes.iter().flat_map(|x| x.items.iter().copied()).collect());
        self.states.retain(|states| {
            let (used, others): (Vec<_>, Vec<_>) = states.iter().filter(|s| !s.apart).partition(|s| s.used);
            let none = HashSet::new();
            let held = match &held {
                Some(Some(held)) => held,
                Some(None) => return false,
                None => &none,
            };
            // An assembly has the states it places in any design.
            let holds = |s: &&state::State| s.placed || held.contains(&s.definition);
            if !others.iter().any(holds) {
                left_out.extend(others.iter().map(items));
                return true;
            }
            left_out.extend(used.iter().chain(&others).filter(|s| !holds(s)).map(items));
            !used.iter().any(holds)
        });
        left_out
    }

    /// The states the design whose product tree is `saved` holds as parts of their own; `None`
    /// where the tree does not say, because it is from before the reader knew states.
    fn states_held(&self, saved: &[StepNode]) -> Option<HashSet<u64>> {
        if saved.is_empty() || solidcraft_kernel_api::import::nodes(saved).iter().any(|n| n.items.len() != n.bodies.len()) {
            return None;
        }
        // The states that have each item, by the part's name, the ones used first: parts can share
        // an item.
        let mut having: HashMap<(u64, &str), VecDeque<u64>> = HashMap::new();
        let states: Vec<(&state::State, String)> =
            self.states.iter().flatten().filter(|s| !s.placed).map(|s| (s, self.product_name(s.definition))).collect();
        for (state, name) in &states {
            for item in state.shapes.iter().flat_map(|s| &s.items) {
                having.entry((*item, name.as_str())).or_default().push_back(state.definition);
            }
        }
        let mut held: HashSet<u64> = HashSet::new();
        for node in saved {
            for item in &node.items {
                let Some(states) = having.get_mut(&(*item, node.name.as_str())) else { continue };
                while states.front().is_some_and(|state| held.contains(state)) {
                    states.pop_front();
                }
                if let Some(state) = states.pop_front() {
                    held.insert(state);
                    break;
                }
            }
        }
        Some(held)
    }

    /// Read each part in the shapes a design holds it in: `saved` is the product tree it kept of
    /// its import. A part it holds in a shape the file only names as an alternative stays in that
    /// shape, and a design made before the reader knew alternatives, with a body for each shape,
    /// keeps them all. The `templates` are then those of that time: the parts that are roots of the
    /// saved tree are roots again.
    fn keep_shapes(&mut self, roots: &[u64], templates: &mut HashSet<u64>, saved: &[StepNode]) {
        let as_saved = self.mapped_template_products(roots, true);
        let nodes = solidcraft_kernel_api::import::nodes(saved);
        if nodes.is_empty() || nodes.iter().any(|n| n.items.len() != n.bodies.len()) {
            // Older than the items, or the tree, and so than the alternatives.
            self.use_every_shape();
            *templates = as_saved;
            return;
        }
        let mut places: HashMap<&str, VecDeque<&StepNode>> = HashMap::new();
        for node in saved {
            places.entry(node.name.as_str()).or_default().push_back(node);
        }
        // How many more roots of each name the saved tree has than there are parts to come in as one.
        let mut spare: HashMap<String, isize> = HashMap::new();
        for node in saved {
            *spare.entry(node.name.clone()).or_default() += 1;
        }
        for pd in roots.iter().filter(|pd| !templates.contains(pd)) {
            *spare.entry(self.product_name(*pd)).or_default() -= 1;
        }
        for pd in roots {
            let n = spare.entry(self.product_name(*pd)).or_default();
            if *n > 0 && !as_saved.contains(pd) && templates.remove(pd) {
                *n -= 1;
            } else if *n < 0 && as_saved.contains(pd) && templates.insert(*pd) {
                *n += 1;
            }
        }
        // The items each part has at its places in the tree, and those it has there more than once
        // though none was left out: a reader that knew the alternatives leaves out what a second
        // shape shows again.
        let mut held: HashMap<u64, (HashSet<u64>, HashSet<u64>)> = HashMap::new();
        let again = |node: &StepNode| {
            let (mut seen, out) = (HashSet::new(), node.left_out.iter().map(|l| l.item).collect::<HashSet<u64>>());
            node.items.iter().copied().filter(|item| !seen.insert(*item) && !out.contains(item)).collect::<Vec<u64>>()
        };
        // How often each item is in the tree, but for a part's own solids at its place.
        let mut mapped: HashMap<u64, usize> = HashMap::new();
        for item in nodes.iter().flat_map(|n| &n.items) {
            *mapped.entry(*item).or_default() += 1;
        }
        let mut own_items: HashMap<u64, HashSet<u64>> = HashMap::new();
        let mut todo: Vec<(u64, &StepNode)> = Vec::new();
        for pd in roots.iter().filter(|pd| !templates.contains(pd)) {
            todo.extend(places.get_mut(self.product_name(*pd).as_str()).and_then(VecDeque::pop_front).map(|node| (*pd, node)));
        }
        while let Some((pd, node)) = todo.pop() {
            if self.in_use.contains_key(&pd) {
                let (items, twice) = held.entry(pd).or_default();
                items.extend(&node.items);
                twice.extend(again(node));
            }
            let own = own_items.entry(pd).or_insert_with(|| self.own_items(pd));
            for item in node.items.iter().filter(|item| own.contains(item)) {
                mapped.entry(*item).and_modify(|n| *n = n.saturating_sub(1));
            }
            let children = self.children.get(&pd).into_iter().flatten();
            let children = children.filter_map(|nauo| self.ex.get(*nauo)?.params().get(4)?.as_ref_id());
            todo.extend(children.zip(&node.children).filter(|(child, node)| self.product_name(*child) == node.name));
        }
        // A template has no place of its own: its items are where it is mapped.
        let mapped: (HashSet<u64>, HashSet<u64>) =
            (mapped.into_iter().filter(|(_, n)| *n > 0).map(|(item, _)| item).collect(), nodes.iter().flat_map(|n| again(n)).collect());
        let instead = self.states_instead(|pd| held.get(&pd).map_or(&mapped.0, |(items, _)| items));
        self.in_use.extend(instead);
        for part in &self.alternatives {
            let here = held.get(&part.definition).filter(|(held, _)| part.shapes.iter().flat_map(|s| &s.items).any(|item| held.contains(item)));
            let (held, twice) = here.unwrap_or(&mapped);
            let out = self.left_out(part);
            let holds = |s: &alternative::Shape| {
                let own = s.used || s.items.iter().any(|item| out.contains(item));
                s.items.iter().any(|item| if own { held.contains(item) && (s.used || out.contains(item)) } else { twice.contains(item) })
            };
            if part.shapes.iter().any(|s| !s.used && holds(s)) {
                // The main shapes belong together.
                let main = part.shapes.iter().any(|s| s.used && holds(s));
                self.in_use.insert(part.definition, shapes_that(&part.shapes, |s| holds(s) || (main && s.used)));
            }
        }
    }

    /// The state each part has in a design, where that is not one with a place of its own but one that
    /// stands in for it there. `at`: the items the design has at the place of a product.
    fn states_instead<'a>(&self, at: impl Fn(u64) -> &'a HashSet<u64>) -> Vec<(u64, u64)> {
        let mut out = Vec::new();
        for states in &self.states {
            let (placed, others): (Vec<_>, Vec<_>) =
                states.iter().enumerate().filter(|(_, s)| !s.apart).partition(|(_, s)| !self.unplaced.contains(&s.definition));
            let here: Vec<&HashSet<u64>> = placed.iter().map(|(_, s)| at(s.definition)).collect();
            let has = |s: &state::State| s.shapes.iter().flat_map(|x| &x.items).any(|item| here.iter().any(|items| items.contains(item)));
            if !placed.iter().any(|(_, s)| has(s))
                && let Some((i, s)) = others.iter().find(|(_, s)| has(s))
            {
                out.push((s.formation, bit(*i)));
            }
        }
        out
    }

    /// The items of `pd`'s own representations, without those of the parts it maps.
    fn own_items(&self, pd: u64) -> HashSet<u64> {
        let reps = self.pd_reps.get(&pd).map(|reps| self.rep_closure(reps)).unwrap_or_default();
        let items = reps.iter().filter_map(|rep| self.reps.get(rep)).flat_map(|(items, _)| items);
        items.flat_map(|item| solidcore_step::topology::items(&self.ex, *item)).collect()
    }

    /// Read every shape of each part, as before the reader knew alternatives.
    fn use_every_shape(&mut self) {
        self.in_use = self.alternatives.iter().map(|p| (p.definition, shapes_that(&p.shapes, |_| true))).collect();
    }

    /// The shapes of each part the file gives alternatives or several states of, and which came in.
    /// `selected`: only one body occurrence was read, so only the part it is of is told.
    fn representations(&self, selected: bool) -> Vec<PartShape> {
        let came = self.shapes_in(true);
        let owner = self.plan.first().filter(|_| selected).and_then(|p| self.batches.get(p.batch)?.owner);
        let mut out = Vec::new();
        let shape = |definition: u64, part: &str, (i, s): (usize, &alternative::Shape), used: u64, state: Option<PartState>| PartShape {
            definition,
            part: part.to_string(),
            name: s.name.clone(),
            tessellated: s.tessellated,
            used: used & bit(i) != 0,
            items: s.items.clone(),
            state,
        };
        // The shapes that came in, of the part a selected body is of: its owner, where it has one.
        let came = |definition: u64| {
            let came = came.get(&definition).copied().unwrap_or_default();
            if selected && owner.is_some_and(|pd| pd != definition) { 0 } else { came }
        };
        for p in self.alternatives.iter().filter(|p| !self.state_at.contains_key(&p.definition)) {
            let used = came(p.definition);
            if !selected || used != 0 {
                let part = self.product_name(p.definition);
                out.extend(p.shapes.iter().enumerate().map(|s| shape(p.definition, &part, s, used, None)));
            }
        }
        for states in self.states.iter().filter(|states| !selected || states.iter().any(|s| came(s.definition) != 0)) {
            for s in states {
                let (part, used) = (self.product_name(s.definition), came(s.definition));
                let state = PartState { formation: s.formation, name: s.name.clone(), order: s.order };
                out.extend(s.shapes.iter().enumerate().map(|x| shape(s.definition, &part, x, used, Some(state.clone()))));
            }
        }
        out
    }

    /// Say where a part came in as another state than the one the file calls its main one, and where
    /// the file calls none so. A part that came in as its main state needs no note: the import
    /// lists its other states ([`Self::representations`]).
    fn note_states(&mut self) {
        let came = self.shapes_in(false);
        let name = |s: &state::State| if s.name.is_empty() { format!("#{}", s.definition) } else { format!("'{}'", s.name) };
        let mut notes = Vec::new();
        for states in &self.states {
            let bits = |of: &HashMap<u64, u64>| states.first().and_then(|s| of.get(&s.formation)).copied().unwrap_or_default();
            let (came, in_use) = (bits(&came), bits(&self.in_use));
            let states: Vec<(usize, &state::State)> = states.iter().enumerate().filter(|(_, s)| !s.apart).collect();
            // The states used come first.
            let (Some((at, best)), Some((_, first))) = (states.first(), states.iter().find(|(i, _)| came & bit(*i) != 0)) else { continue };
            let part = self.product_name(first.definition);
            let main: Vec<&state::State> = states.iter().map(|(_, s)| *s).filter(|s| !s.alternative).collect();
            if !first.used && in_use & bit(*at) == 0 {
                // The design holds this state, and keeps it.
            } else if !first.used {
                notes.push(format!("part '{part}': its state {} could not be read, so {} was imported instead", name(best), name(first)));
            } else if first.placed {
                if let [main] = main.as_slice()
                    && !main.used
                {
                    let (placed, main) = (name(first), name(main));
                    notes.push(format!("part '{part}': its assembly places the state {placed}, so its main state {main} was not imported"));
                }
            } else if first.alternative || main.iter().any(|s| !s.used) {
                let first = name(first);
                notes.push(format!("part '{part}': the file does not say which of its states is the main one; the first, {first}, was imported"));
            }
        }
        for note in notes {
            self.warn(note);
        }
    }

    /// Say where a part's exact shape came in though the file calls a mesh its main one, and where
    /// a part came in as closed exact and mesh bodies that nothing in the file says are the same
    /// shape. Such a part may be made of both, so both stay.
    fn note_shapes(&mut self) {
        let came = self.shapes_in(false);
        let mut notes = Vec::new();
        for part in &self.alternatives {
            let came = came.get(&part.definition).copied().unwrap_or_default();
            let exact = came & shapes_that(&part.shapes, |s| s.alternative && !s.tessellated) != 0;
            let mesh = !came & shapes_that(&part.shapes, |s| !s.alternative && s.tessellated) != 0;
            if exact && mesh {
                let name = self.product_name(part.definition);
                notes.push(format!(
                    "part '{name}': the file gives a mesh as its main shape and an exact shape as an alternative; the exact shape was imported"
                ));
            }
        }
        // A mesh in the place of an exact body that could not be read is not one more.
        let in_place: HashSet<u64> = self.again.keys().filter_map(|i| self.plan.get(*i)).map(|p| p.item).collect();
        let (meshes, exact): (HashSet<u64>, HashSet<u64>) =
            self.bodies.iter().filter(|b| b.closed).map(|b| b.source_item).partition(|item| self.ex.get(*item).is_some_and(tessellated::is_item));
        if meshes.iter().any(|item| !in_place.contains(item)) && !exact.is_empty() {
            let mut parts: Vec<(&u64, &Vec<u64>)> =
                self.pd_reps.iter().filter(|(pd, _)| self.ex.get(**pd).is_some_and(|e| e.name() == "PRODUCT_DEFINITION")).collect();
            parts.sort();
            let mut work = 0;
            let left_out: HashMap<u64, HashSet<u64>> = self.alternatives.iter().map(|p| (p.definition, self.left_out(p))).collect();
            for (pd, reps) in parts {
                let reps = self.rep_closure(reps);
                let items: Vec<u64> = reps.iter().filter_map(|r| self.reps.get(r)).flat_map(|(items, _)| items.iter().copied()).collect();
                work += reps.len() + items.len();
                if work > MAX_NOTE_WORK {
                    break;
                }
                // Another part's body may be of an item left out of this one.
                let mine = |item: &u64| !left_out.get(pd).is_some_and(|out| out.contains(item));
                let is_exact = |item: &u64| solidcore_step::topology::items(&self.ex, *item).iter().any(|i| exact.contains(i) && mine(i));
                if items.iter().any(|item| meshes.contains(item) && !in_place.contains(item) && mine(item)) && items.iter().any(is_exact) {
                    let name = self.product_name(*pd);
                    notes.push(format!("part '{name}' came in as an exact body and a mesh body, and both count towards its mass; if they show the same shape, delete one of them"));
                }
            }
        }
        for note in notes {
            self.warn(note);
        }
    }

    fn convert_window(&mut self, single: bool, mut queue: Option<&mut parallel::Queue>) -> bool {
        if self.converted >= self.plan.len() && !self.plan_fallbacks() {
            return false;
        }
        if self.stop() {
            return false;
        }
        let first = self.converted;
        // The next solids, across instances and parts, converted together: parts still to
        // orient are shared out between the workers. A part that comes back within the window
        // is placed once its first instance is read, from the orientation that instance found.
        let last = if single { first + 1 } else { (first + MAX_WINDOW).min(self.plan.len()) };
        self.converted = last;
        let ex = self.ex.clone();
        // Each planned solid of the window, with its job (`None`: a later instance of a part an
        // earlier job of the window reads, placed after it).
        let mut sources = Vec::new();
        let mut jobs = Vec::new();
        let mut reading = HashSet::new();
        for i in first..last {
            self.made.push(None);
            let Some(p) = self.plan.get(i).filter(|_| !self.set_aside.contains(&i)) else { continue };
            let (item, units) = (p.item, p.units);
            let placement = self.batches.get(p.batch).map_or(IDENTITY, |b| b.m);
            if reading.contains(&item) {
                sources.push((i, item, placement, None));
                continue;
            }
            if let Some(again) = self.unreadable.get(&item) {
                if let Some(msg) = again.clone() {
                    let label = self.failure_label(item, p.batch);
                    self.note(IssueKind::Refused, Some(item), 0, format!("{label}: not imported: {msg}"));
                }
                continue;
            }
            let source = match self.oriented.get(&item) {
                Some(part) => parallel::Source::Oriented(part.clone()),
                None => {
                    reading.insert(item);
                    if self.closed_surface_models { parallel::Source::Item { item, units } } else { parallel::Source::LegacyItem { item, units } }
                }
            };
            sources.push((i, item, placement, Some(jobs.len())));
            jobs.push(parallel::Job { source, placement, check_mesh: !self.unmeshed_checked.contains(&item) });
        }
        // A persistent queue can supply each result just as it is published. Without one,
        // prepare this window together so its independent parts still share the workers.
        let mut prepared: Vec<Option<_>> =
            if queue.is_none() { parallel::bodies(&ex, &jobs, self.workers).into_iter().map(Some).collect() } else { Vec::new() };
        for (i, item, placement, job) in sources {
            let made = match job {
                Some(j) => {
                    if let Some(queue) = queue.as_deref_mut() {
                        let Some(job) = jobs.get(j) else { continue };
                        queue.fill(self);
                        queue.take(&ex, job)
                    } else {
                        let Some(made) = prepared.get_mut(j).and_then(Option::take) else { continue };
                        made
                    }
                }
                // A later instance of a part read in this window: as it would be in the next
                // window, after its first instance.
                None => {
                    if let Some(again) = self.unreadable.get(&item) {
                        if let Some(msg) = again.clone() {
                            self.refused(item, &msg);
                        }
                        continue;
                    }
                    let source = match self.oriented.get(&item) {
                        Some(part) => parallel::Source::Oriented(part.clone()),
                        None => match self.plan.get(i) {
                            Some(p) if self.closed_surface_models => parallel::Source::Item { item, units: p.units },
                            Some(p) => parallel::Source::LegacyItem { item, units: p.units },
                            None => continue,
                        },
                    };
                    parallel::prepare(&ex, &parallel::Job { source, placement, check_mesh: !self.unmeshed_checked.contains(&item) })
                }
            };
            let Some(e) = ex.get(item) else { continue };
            let Some(at) = self.plan.get(i).map(|p| p.batch) else { continue };
            let Some(batch) = self.batches.get(at) else { continue };
            let (m, path, product, instance) = (batch.m, batch.path.clone(), batch.product.clone(), batch.instance.clone());
            let material = self.material_of(item, batch);
            match made {
                Ok(parallel::Made { body, missing, part, read }) => {
                    // What the read of the item found, reported once.
                    if let Some(failed) = read {
                        self.split_edges += part.split_edges;
                        let label = self.failure_label(item, at);
                        if let Some(why) = &part.refused {
                            self.note(IssueKind::ImportedAsSurfaces, Some(item), 0, format!("{label}: imported as surfaces: {why}"));
                        }
                        for f in &failed {
                            let (kind, faces, f) = match f {
                                parallel::Note::LeftOut(f) => (IssueKind::FaceLeftOut, 1, f),
                                parallel::Note::Repaired(f) => (IssueKind::Repaired, 0, f),
                            };
                            self.note(kind, Some(item), faces, format!("{label}: {f}"));
                        }
                        // A declared surface is open by definition; the note is for a solid or a
                        // closed shell whose faces do not close. A closed shell in a
                        // SHELL_BASED_SURFACE_MODEL that closes is a closed surface body, not an
                        // open body (#35269).
                        if !part.closed && part.refused.is_none() && !declared_open(&ex, item) && !part.body.topology().open_face_shells().is_empty()
                        {
                            self.note(IssueKind::OpenBody, Some(item), 0, format!("{label}: imported as an open body (the shell is not closed)"));
                        }
                    }
                    // A solid one walk maps at several placements is planned more than once although
                    // its representation is walked once: keep it oriented for its later instances too.
                    if !self.once.contains(&item) || self.uses.get(&item).is_some_and(|n| *n > 1) {
                        self.oriented.entry(item).or_insert_with(|| part.clone());
                    }
                    let (closed, file_faces, face_origin) = (part.closed, part.file_faces, part.face_origin.clone());
                    let own = e.params().first().and_then(Param::as_str).unwrap_or("").trim().to_string();
                    let name = if own.is_empty() { product.clone() } else { own };
                    let common_face_name = ex.common_face_name(&face_origin).map(str::to_owned);
                    // Faces the mesher gives up on (or that the budget cut short) are reported.
                    if self.unmeshed_checked.insert(item) && missing > 0 {
                        self.note(
                            IssueKind::FacesNotShown,
                            Some(item),
                            missing,
                            format!("solid '{name}': {missing} face(s) could not be meshed and are not shown"),
                        );
                    }
                    if let Some(slot) = self.made.get_mut(self.again.get(&i).copied().unwrap_or(i)) {
                        *slot = Some(self.bodies.len());
                    }
                    let color = self.colors.get(&item).copied();
                    let body = dress_with(&self.colors, &self.color_names, &self.opacity, body, item, &face_origin);
                    // Every instance of a part placed more than once shows its first instance's
                    // mesh, placed (the first one too: meshing its own would mesh the part twice).
                    let body = match self.shown.get(&item) {
                        Some((shared, first)) => body.with_display_of(shared.clone(), mat_mul(&m, &placement_inverse(first))),
                        None if self.uses.get(&item).is_some_and(|n| *n > 1) => {
                            let shared = Arc::new(crate::body::SharedDisplay::new(body.clone()));
                            self.shown.insert(item, (shared.clone(), m));
                            body.with_display_of(shared, IDENTITY)
                        }
                        None => body,
                    };
                    // A part SMLib refuses cannot be modelled on: found now, not at the first
                    // operation. So is a part SMLib takes but whose check fails (or cannot run):
                    // every operation that checks its result (booleans, sweeps, blends) refuses it
                    // until then. Both are of the body placed, as an operation sends it, at the
                    // first instance of each class of its placements ([`check_class`]: one for
                    // every rigid motion, one for each other placement, whose mapping can change
                    // the check's verdict). The refusal is said now; the check, the long part,
                    // runs once the parts are read ([`checks`]), and its warning counts every
                    // instance of the class.
                    let class = (item, check_class(&m));
                    if let Some(job) = self.check_of.get(&class).and_then(|j| self.check_jobs.get_mut(*j)) {
                        job.times += 1;
                    } else if self.modelling_checked.insert(class) {
                        let what = if class.1.is_some() {
                            format!("solid '{name}' as its placement scales, shears or mirrors it")
                        } else {
                            format!("solid '{name}'")
                        };
                        if let Some(why) = too_large_to_measure(&body) {
                            self.note(IssueKind::File, Some(item), 0, format!("{what}: {why}"));
                        }
                        if let Some(refused) = body.smlib_refusal() {
                            let at = refused.face.map(|f| format!(" (face {})", f + 1)).unwrap_or_default();
                            let msg = format!("{what}: needs repair before it can be modelled: {}{at}", refused.why);
                            self.note(IssueKind::NeedsRepair, Some(item), usize::from(refused.face.is_some()), msg);
                        } else if self.check_parts && part.refused.is_none() && !body.is_mesh() {
                            self.check_of.insert(class, self.check_jobs.len());
                            let (part_name, label) = (self.part_name(item), self.label(item));
                            self.check_jobs.push(checks::Job {
                                item,
                                part: part_name,
                                what,
                                body: body.clone(),
                                times: 1,
                                label,
                                m,
                                source: part.clone(),
                            });
                        }
                    }
                    self.instances.push((item, m));
                    self.bodies.push(ImportedBody {
                        name,
                        common_face_name,
                        body,
                        color,
                        path: path.clone(),
                        instance: instance.clone(),
                        closed,
                        file_faces,
                        source_item: item,
                        face_origin,
                        refused: part.refused.clone(),
                        hidden: self.invisible.contains(&item),
                        layer: self.layers.get(&item).cloned(),
                        material,
                    });
                }
                Err(parallel::Failure { read, msg }) => {
                    let label = self.failure_label(item, at);
                    let kind = if read { IssueKind::NotImported } else { IssueKind::Refused };
                    self.note(kind, Some(item), 0, format!("{label}: not imported: {msg}"));
                    // Later instances don't read the item again.
                    if !self.oriented.contains_key(&item) {
                        self.unreadable.insert(item, (!read || tessellated::is_item(e)).then_some(msg));
                    }
                }
            }
        }
        true
    }

    /// The warnings (worded as `warnings`, in their order) by kind and part, and how many of the
    /// file's parts came in as closed solids.
    fn report(&self, warnings: &[String], single_root: bool) -> ImportReport {
        let converted = self.plan.iter().enumerate().filter(|(i, _)| !self.set_aside.contains(i)).map(|(_, p)| p.item);
        let parts = converted.filter(|i| !self.shown_exactly.contains_key(i)).collect::<HashSet<_>>().len();
        let solids = self.bodies.iter().filter(|b| b.closed && b.refused.is_none()).map(|b| b.source_item).collect::<HashSet<_>>().len();
        // The products holding each part, at every place the file puts it (each once, in order).
        let mut paths: HashMap<u64, Vec<&[String]>> = HashMap::new();
        for p in &self.plan {
            if let Some(batch) = self.batches.get(p.batch) {
                let at = paths.entry(p.item).or_default();
                if !at.contains(&batch.path.as_slice()) {
                    at.push(&batch.path);
                }
            }
        }
        let issues = self
            .warnings
            .values()
            .zip(warnings)
            .map(|(n, detail)| ImportIssue {
                kind: n.kind,
                item: n.item,
                part: n.item.map(|i| self.part_name(i)).unwrap_or_default(),
                paths: n
                    .item
                    .and_then(|i| paths.get(&i))
                    .map(|p| p.iter().filter(|p| !p.is_empty()).map(|p| p.to_vec()).collect())
                    .unwrap_or_default(),
                faces: n.faces,
                times: n.times,
                detail: detail.clone(),
            })
            .collect();
        ImportReport { parts, solids, issues, single_root, split_edges: self.split_edges, checks: ImportChecks::default() }
    }

    /// Planned-solid indices (a node's `bodies` after the walk) as body indices and the STEP
    /// item of each, and the planned solids that failed, at their place among `planned`.
    fn remap(&self, planned: &[usize]) -> (Vec<usize>, Vec<u64>, Vec<LeftOut>) {
        let (mut bodies, mut items, mut left_out) = (Vec::new(), Vec::new(), Vec::new());
        for (at, i) in planned.iter().enumerate() {
            let Some(p) = self.plan.get(*i) else { continue };
            match self.made.get(*i).copied().flatten() {
                Some(b) => {
                    bodies.push(b);
                    items.push(self.bodies.get(b).map_or(p.item, |b| b.source_item));
                }
                None => left_out.push(LeftOut { at, item: p.item }),
            }
        }
        (bodies, items, left_out)
    }

    fn remap_node(&self, n: &mut StepNode) {
        (n.bodies, n.items, n.left_out) = self.remap(&self.of_states_in_use(&n.bodies));
        for c in &mut n.children {
            self.remap_node(c);
        }
    }

    /// The usage's name, or a meaningful usage ID when the name is a placeholder.
    fn occurrence_name(&self, nauo: u64) -> Option<String> {
        let p = self.ex.get(nauo)?.params();
        let label = |index| p.get(index).and_then(Param::as_str).map(str::trim).filter(|n| !placeholder_occurrence(n));
        label(1).or_else(|| label(0).filter(|id| !generated_usage_id(id))).map(str::to_string)
    }

    fn product_name(&self, pd: u64) -> String {
        self.given_product_name(pd).unwrap_or_else(|| "Import".into())
    }

    /// The name (else the id) the file gives the product of definition `pd`; `None` when it
    /// gives neither. A bare number (the `'0'` Onshape gives every product) gives way to the
    /// name of the product's shape representation, where the file names it: Onshape writes each
    /// part's and sub-assembly's own name there. Any other name, a placeholder such as
    /// `(unnamed)` included, is the product's as the file gives it.
    fn given_product_name(&self, pd: u64) -> Option<String> {
        let pdf = self.ex.get(self.ex.get(pd)?.params().get(2)?.as_ref_id()?)?;
        let prod = self.ex.get(pdf.params().get(2)?.as_ref_id()?)?;
        let p = prod.params();
        let given = p
            .get(1)
            .and_then(Param::as_str)
            .filter(|s| !s.trim().is_empty())
            .or_else(|| p.first().and_then(Param::as_str))
            .map(str::trim)
            .filter(|n| !n.is_empty());
        match given {
            Some(n) if bare_number(n) => self.shape_name(pd).or_else(|| Some(n.to_string())),
            given => given.map(str::to_string),
        }
    }

    /// The name of the first of `pd`'s shape representations that has a usable one.
    fn shape_name(&self, pd: u64) -> Option<String> {
        self.pd_reps.get(&pd)?.iter().find_map(|rep| {
            let name = representation_params(self.ex.get(*rep)?)?.first()?.as_str()?.trim();
            usable_identifier(name).then(|| name.to_string())
        })
    }

    /// The text of the first descriptive item in representation `rep` (`None`: no text item).
    fn property_value(&self, rep: u64) -> Option<String> {
        let (items, _) = self.reps.get(&rep)?;
        for item in items {
            let Some(e) = self.ex.get(*item) else { continue };
            let p = e.params();
            let text = match e.name() {
                "DESCRIPTIVE_REPRESENTATION_ITEM" => p
                    .get(1)
                    .and_then(Param::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .or_else(|| p.first().and_then(Param::as_str).map(str::trim).filter(|s| !s.is_empty())),
                "REPRESENTATION_ITEM" => p.first().and_then(Param::as_str).map(str::trim).filter(|s| !s.is_empty()),
                _ => None,
            };
            if let Some(text) = text {
                return Some(text.to_string());
            }
        }
        None
    }

    /// The product definition `definition` names, through a `PRODUCT_DEFINITION_SHAPE` or a
    /// `SHAPE_ASPECT` (`None`: it names none).
    fn product_definition_of(&self, definition: u64, pds: &HashMap<u64, u64>) -> Option<u64> {
        let mut d = definition;
        for _ in 0..3 {
            let e = self.ex.get(d)?;
            match e.name() {
                "PRODUCT_DEFINITION" => return Some(d),
                "PRODUCT_DEFINITION_SHAPE" | "SHAPE_ASPECT" => d = *pds.get(&d)?,
                _ => return None,
            }
        }
        None
    }

    /// The product definition's own fields: its id and description, its formation's id and
    /// description, and its product's id and description.
    fn product_fields(&self, pd: u64) -> ProductFields {
        let mut fields = ProductFields::default();
        let Some(pd_e) = self.ex.get(pd) else { return fields };
        let p = pd_e.params();
        fields.pd_description = text_param(p.get(1));
        let Some(pdf) = p.get(2).and_then(Param::as_ref_id).and_then(|id| self.ex.get(id)) else { return fields };
        let pp = pdf.params();
        fields.formation_id = text_param(pp.first());
        fields.formation_description = text_param(pp.get(1));
        let Some(prod) = pp.get(2).and_then(Param::as_ref_id).and_then(|id| self.ex.get(id)) else { return fields };
        let pr = prod.params();
        fields.product_id = text_param(pr.first());
        fields.product_description = text_param(pr.get(2));
        fields
    }

    /// The metadata the file gives product definition `pd`: its own fields and its properties,
    /// mapped to SolidCraft's names, with the file's placeholders and bad values left out.
    fn product_metadata(&mut self, pd: u64) -> StepMetadata {
        let fields = self.product_fields(pd);
        let mut props: BTreeMap<String, String> = BTreeMap::new();
        let mut seen: HashSet<String> = HashSet::new();
        for (name, value) in self.pd_properties.get(&pd).cloned().unwrap_or_default() {
            let key = normalize_property_name(&name);
            if !seen.insert(key.to_ascii_lowercase()) {
                self.warn(format!("property `{name}` is given more than once; the first is kept"));
                continue;
            }
            let is_field = matches!(key.as_str(), "part_number" | "description" | "revision" | "material" | "finish");
            if !is_field && METADATA_KNOWN.iter().any(|k| k.eq_ignore_ascii_case(&key)) {
                self.warn(format!("property `{name}` is a SolidCraft property name; skipped"));
                continue;
            }
            props.insert(key, value);
        }
        let part_number = [
            (fields.product_id.as_str(), false),
            (props.get("part_number").map(String::as_str).unwrap_or(""), true),
            (props.get("drawing_number").map(String::as_str).unwrap_or(""), true),
        ]
        .into_iter()
        .find(|(v, explicit)| !placeholder_identifier(v) && (*explicit || !generic_name(v)) && metadata_text_ok(v))
        .map(|(v, _)| v.to_string());
        let description = [
            fields.pd_description.as_str(),
            fields.product_description.as_str(),
            fields.formation_description.as_str(),
            props.get("description").map(String::as_str).unwrap_or(""),
        ]
        .into_iter()
        .find(|v| usable(v) && metadata_text_ok(v))
        .map(str::to_string);
        let revision = props.get("revision").filter(|v| usable_identifier(v) && metadata_text_ok(v)).cloned().or_else(|| {
            let id = fields.formation_id.trim();
            (usable_identifier(id) && metadata_text_ok(id)).then(|| id.to_string())
        });
        let material = props.get("material").filter(|v| !v.trim().is_empty()).cloned();
        let finish = props.get("finish").filter(|v| !v.trim().is_empty()).cloned();
        let mut meta = StepMetadata {
            part_number: self.keep_text("part number", part_number),
            description: self.keep_text("description", description),
            revision: self.keep_text("revision", revision),
            material: self.keep_text("material", material),
            finish: self.keep_text("finish", finish),
            properties: BTreeMap::new(),
        };
        for (name, value) in props {
            if matches!(name.as_str(), "part_number" | "description" | "revision" | "material" | "finish") {
                continue;
            }
            if !metadata_name_ok(&name) {
                let shown: String = name.chars().take(64).collect();
                self.warn(format!("property name `{shown}` is not usable; skipped"));
                continue;
            }
            if !metadata_text_ok(&value) {
                self.warn(format!("property `{name}` is longer than {METADATA_MAX_TEXT_BYTES} bytes or has a control character; skipped"));
                continue;
            }
            if meta.properties.len() >= METADATA_MAX_KEYS {
                self.warn(format!("more than {METADATA_MAX_KEYS} free properties; the rest are skipped"));
                break;
            }
            meta.properties.insert(name, value);
        }
        meta
    }

    /// `value` as a metadata text, or empty with a warning when it is too long or has a control
    /// character.
    fn keep_text(&mut self, what: &str, value: Option<String>) -> String {
        match value {
            Some(v) if metadata_text_ok(&v) => v,
            Some(_) => {
                self.warn(format!("{what} is longer than {METADATA_MAX_TEXT_BYTES} bytes or has a control character; skipped"));
                String::new()
            }
            None => String::new(),
        }
    }

    /// The figures the file states for its parts (its geometric validation properties) checked
    /// against the bodies read, each part at the first place the walk read it: a warning about
    /// the file for each part that measures otherwise, or whose figures could not be checked
    /// ([`solidcore_step::validation::check`]). Bodies the file hides are not counted. Only the
    /// bodies a figure covers are measured, each taken back into its part's coordinates by the
    /// inverse of the place's world placement (so a placement that scales is undone too). A
    /// file cut short at [`MAX_BODIES`] is not checked: its parts may be missing bodies unsaid.
    fn check_stated(&mut self) {
        use solidcore_step::validation::{Measured, Part, PartItem, check, covered};
        if self.stated.is_empty() {
            return;
        }
        if self.bodies_cut {
            self.warn("the volume, area and centre the file states for its parts were not checked: not all of its bodies were read");
            return;
        }
        let mut worlds: HashMap<u64, M4> = HashMap::new();
        let parts: Vec<Part> = self
            .read_parts
            .iter()
            .map(|(pd, assembly, world, planned)| (pd, assembly, world, planned.len(), self.of_states_in_use(planned)))
            .filter(|(.., count, planned)| *count == 0 || !planned.is_empty())
            .map(|(pd, assembly, world, _, planned)| {
                worlds.entry(*pd).or_insert(*world);
                let (bodies, items, left_out) = self.remap(&planned);
                let shown = bodies
                    .iter()
                    .zip(items)
                    .filter(|(b, _)| !self.bodies.get(**b).is_some_and(|b| b.hidden))
                    .map(|(b, item)| PartItem { item, body: Some(*b) });
                let aside = |l: &LeftOut| planned.get(l.at).is_some_and(|i| self.set_aside.contains(i));
                let left_out = left_out.iter().filter(|l| !self.shown_exactly.contains_key(&l.item) && !aside(l));
                let items = shown.chain(left_out.map(|l| PartItem { item: l.item, body: None })).collect();
                Part { definition: *pd, name: self.given_product_name(*pd).unwrap_or_default(), assembly: *assembly, items }
            })
            .collect();
        // Each covered body in its part's coordinates (its part's first place is the one checked).
        let mut world_of: HashMap<usize, M4> = HashMap::new();
        for part in &parts {
            let Some(world) = worlds.get(&part.definition) else { continue };
            for k in part.items.iter().filter_map(|i| i.body) {
                world_of.entry(k).or_insert(*world);
            }
        }
        let wanted = covered(&self.stated, &parts);
        let back: Vec<(usize, Option<Body>)> = wanted
            .iter()
            .filter_map(|k| Some((*k, self.bodies.get(*k)?)))
            .map(|(k, b)| {
                let world = world_of.get(&k).copied().unwrap_or(IDENTITY);
                let own = if world == IDENTITY { Some(b.body.clone()) } else { crate::transform_matrix(&b.body, placement_inverse(&world)).ok() };
                (k, own)
            })
            .collect();
        let shown: Vec<(usize, &Body)> = back.iter().filter_map(|(k, b)| Some((*k, b.as_ref()?))).collect();
        let masses = crate::measure_mass_many(&shown.iter().map(|(_, b)| *b).collect::<Vec<_>>());
        let measured: BTreeMap<usize, Measured> = shown
            .iter()
            .zip(masses)
            .filter_map(|((k, b), m)| {
                let m = m.ok()?;
                let closed = self.bodies.get(*k).is_some_and(|i| i.closed);
                Some((
                    *k,
                    Measured {
                        volume: m.volume,
                        area: m.area,
                        shells: b.shell_count(),
                        centroid: [m.centroid.x, m.centroid.y, m.centroid.z],
                        closed,
                    },
                ))
            })
            .collect();
        let notes = check(&self.ex, &self.stated, &parts, &measured);
        for note in notes {
            self.warn(note);
        }
    }

    /// Placement of a child occurrence in its parent.
    fn occurrence_matrix(&mut self, nauo: u64, child_reps: &[u64]) -> M4 {
        let Some(&rel) = self.placements.get(&nauo) else { return IDENTITY };
        let ex = self.ex.clone();
        let r = (|| -> R<M4> {
            let e = ex.get(rel).ok_or("missing placement")?;
            let rr = e.record("REPRESENTATION_RELATIONSHIP").ok_or("placement without representations")?;
            let (r1, r2) =
                (rr.get(2).and_then(Param::as_ref_id).ok_or("bad placement")?, rr.get(3).and_then(Param::as_ref_id).ok_or("bad placement")?);
            let op = e
                .record("REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION")
                .and_then(|x| x.first())
                .and_then(Param::as_ref_id)
                .ok_or("placement without transformation")?;
            let ope = ex.get(op).ok_or("missing transformation")?;
            let (u1, u2) = (self.units_of(r1), self.units_of(r2));
            if ope.name() == "ITEM_DEFINED_TRANSFORMATION" {
                let p = ope.params();
                let (mut i1, mut i2) = (
                    p.get(2).and_then(Param::as_ref_id).ok_or("bad transformation")?,
                    p.get(3).and_then(Param::as_ref_id).ok_or("bad transformation")?,
                );
                // item_1 normally goes with rep_1 and item_2 with rep_2, but some writers
                // cross them (rep_1 the component, item_1 the assembly's placement). Where an
                // item is listed says whose it is: swap only when the lists say so plainly
                // (both items listed in the assembly is the usual order). An item listed on
                // both sides says nothing: HOOPS Exchange (Onshape's exports) lists one
                // identity placement in every representation, the component's origin and the
                // assembly's own, so only the other item tells the order.
                let (side1, side2) = (self.rep_closure(&[r1]), self.rep_closure(&[r2]));
                let lists = |side: &[u64], item: u64| side.iter().any(|r| self.reps.get(r).is_some_and(|rep| rep.0.contains(&item)));
                if items_crossed([lists(&side1, i1), lists(&side2, i1)], [lists(&side1, i2), lists(&side2, i2)]) {
                    std::mem::swap(&mut i1, &mut i2);
                }
                let m1 = self.placement_matrix(i1, u1)?;
                let m2 = self.placement_matrix(i2, u2)?;
                // rep_1 is normally the component: map its item onto the assembly's item.
                let child_is_1 = child_reps.contains(&r1) || !child_reps.contains(&r2);
                Ok(if child_is_1 { mat_mul(&m2, &placement_inverse(&m1)) } else { mat_mul(&m1, &placement_inverse(&m2)) })
            } else {
                self.placement_matrix(op, u2)
            }
        })();
        match r {
            Ok(m) => m,
            Err(e) => {
                self.warn(format!("component placement #{rel}: {e} (placed at the origin)"));
                IDENTITY
            }
        }
    }

    /// The product definitions that no product in `roots` reaches through the assembly usages, in id order, and
    /// whether some of them are components of one another in a loop (the rest hang off a missing or looping parent).
    fn products_no_root_reaches(&self, roots: &[u64]) -> (Vec<u64>, bool) {
        let child_of = |nauo: &u64| self.ex.get(*nauo).and_then(|e| e.params().get(4)).and_then(Param::as_ref_id);
        let mut reached: HashSet<u64> = roots.iter().copied().collect();
        let mut todo: Vec<u64> = roots.to_vec();
        while let Some(pd) = todo.pop() {
            for child in self.children.get(&pd).into_iter().flatten().filter_map(child_of) {
                if reached.insert(child) {
                    todo.push(child);
                }
            }
        }
        let mut left: Vec<u64> =
            self.ex.entities.iter().filter(|(id, e)| e.name() == "PRODUCT_DEFINITION" && !reached.contains(id)).map(|(id, _)| *id).collect();
        left.sort();
        // Peel the definitions with no component left among them: whatever cannot be peeled lies in or under a loop.
        let inside: HashSet<u64> = left.iter().copied().collect();
        let mut open: HashMap<u64, usize> = left.iter().map(|&pd| (pd, 0)).collect();
        let mut parents: HashMap<u64, Vec<u64>> = HashMap::new();
        for &pd in &left {
            for child in self.children.get(&pd).into_iter().flatten().filter_map(child_of).filter(|c| inside.contains(c)) {
                *open.entry(pd).or_default() += 1;
                parents.entry(child).or_default().push(pd);
            }
        }
        let mut ready: Vec<u64> = open.iter().filter(|(_, n)| **n == 0).map(|(pd, _)| *pd).collect();
        let mut peeled = 0usize;
        while let Some(pd) = ready.pop() {
            peeled += 1;
            for parent in parents.get(&pd).into_iter().flatten() {
                if let Some(n) = open.get_mut(parent) {
                    *n -= 1;
                    if *n == 0 {
                        ready.push(*parent);
                    }
                }
            }
        }
        (left, peeled < inside.len())
    }

    fn node(&mut self, pd: u64, local: M4, world: M4, path: &[String], instance: Option<&str>, depth: usize, stack: &mut Vec<u64>) -> StepNode {
        let name = self.product_name(pd);
        let mut node = StepNode {
            name: name.clone(),
            occurrence: instance.map(str::to_string),
            transform: local,
            metadata: StepMetadata::default(),
            bodies: Vec::new(),
            items: Vec::new(),
            left_out: Vec::new(),
            children: Vec::new(),
        };
        if self.stop() {
            return node;
        }
        if depth > MAX_ASSEMBLY_DEPTH || stack.contains(&pd) {
            self.warn("assembly nested too deeply or recursive: some components were left out");
            return node;
        }
        self.visits += 1;
        if self.visits > MAX_VISITS {
            self.warn(format!("more than {MAX_VISITS} component instances: the rest are left out"));
            return node;
        }
        node.metadata = self.product_metadata(pd);
        stack.push(pd);
        let mut path = path.to_vec();
        path.push(name.clone());
        let children = self.children.get(&pd).cloned().unwrap_or_default();
        self.node_items.clear();
        self.node_placed.clear();
        // The other states of the part are read at the place of this one, only for the case that it
        // gives no body.
        let others = self.other_states(pd);
        for state in std::iter::once(pd).chain(others) {
            let reps = self.pd_reps.get(&state).map(|reps| self.rep_closure(reps)).unwrap_or_default();
            let mut bodies = Vec::new();
            (self.walk_owner, self.walk_spare) = (Some(state), state != pd);
            for r in reps {
                self.within = self.within_part(state, r).collect();
                self.rep_bodies(r, &world, &path, &name, instance, &mut bodies, 0);
            }
            if !self.stated.is_empty() && (state == pd || !bodies.is_empty()) {
                self.read_parts.push((state, !children.is_empty(), world, bodies.clone()));
            }
            node.bodies.append(&mut bodies);
        }
        (self.walk_owner, self.walk_spare, self.within) = (None, false, Arc::from([]));
        for nauo in children {
            let Some(child) = self.ex.get(nauo).and_then(|e| e.params().get(4)).and_then(Param::as_ref_id) else { continue };
            let child_own = self.pd_reps.get(&child).cloned().unwrap_or_default();
            let child_reps = self.rep_closure(&child_own);
            let m = self.occurrence_matrix(nauo, &child_reps);
            let w = mat_mul(&world, &m);
            let instance = self.occurrence_name(nauo);
            let c = self.node(child, m, w, &path, instance.as_deref(), depth + 1, stack);
            node.children.push(c);
        }
        stack.pop();
        node
    }
}

/// The product definition's own fields, as the file gives them.
#[derive(Default)]
struct ProductFields {
    pd_description: String,
    formation_id: String,
    formation_description: String,
    product_id: String,
    product_description: String,
}

/// A parameter's trimmed text (empty when it is not a string).
fn text_param(p: Option<&Param>) -> String {
    p.and_then(Param::as_str).map(str::trim).unwrap_or("").to_string()
}

/// A property name mapped to SolidCraft's spelling for its known aliases; other names keep the
/// file's spelling.
fn normalize_property_name(name: &str) -> String {
    let n = name.trim();
    match n.to_ascii_lowercase().as_str() {
        "part_number" | "part no" | "part number" => "part_number".into(),
        "description" => "description".into(),
        "revision" | "rev" => "revision".into(),
        "material" => "material".into(),
        "finish" => "finish".into(),
        "drawing_number" | "drawing no" | "drawing number" | "numer rysunku" => "drawing_number".into(),
        _ => n.to_string(),
    }
}

/// Whether an `ITEM_DEFINED_TRANSFORMATION` lists its items the other way round from its
/// relationship's representations. Each item says whether `rep_1`'s side and `rep_2`'s side list
/// it. Only an item listed on one side alone says whose it is: it is crossed when `item_1` is
/// listed in `rep_2` alone, or `item_2` in `rep_1` alone, and the other item does not say the
/// opposite.
fn items_crossed(item_1: [bool; 2], item_2: [bool; 2]) -> bool {
    let only = |[in_1, in_2]: [bool; 2]| match (in_1, in_2) {
        (true, false) => Some(1),
        (false, true) => Some(2),
        _ => None,
    };
    let (side_1, side_2) = (only(item_1), only(item_2));
    (side_1 == Some(2) && side_2 != Some(2)) || (side_2 == Some(1) && side_1 != Some(1))
}

/// A number and nothing else: digits, with only `.`, `-`, `_` and spaces between them (`0`,
/// `12-34`).
fn bare_number(n: &str) -> bool {
    let n = n.trim();
    n.chars().any(|c| c.is_ascii_digit()) && n.chars().all(|c| c.is_ascii_digit() || matches!(c, '.' | '-' | '_' | ' '))
}

/// A name that says nothing about its product: empty, a placeholder an exporter gives, or a bare
/// number (the same rule `solidcraft_io` uses, kept here because the kernel cannot depend on it).
fn placeholder_name(n: &str) -> bool {
    let n = n.trim();
    let lower = n.to_ascii_lowercase();
    generic_name(n)
        || lower.contains("step translator")
        || lower.contains("step processor")
        || n.eq_ignore_ascii_case("none")
        || n.chars().all(|c| c.is_ascii_digit() || matches!(c, '.' | '-' | '_' | ' '))
}

fn generic_name(n: &str) -> bool {
    let n = n.trim();
    n.is_empty()
        || n.starts_with('(')
        || n.eq_ignore_ascii_case("import")
        || n.eq_ignore_ascii_case("unnamed")
        || ["body", "solid", "shell"].iter().any(|prefix| {
            n.get(..prefix.len()).is_some_and(|s| s.eq_ignore_ascii_case(prefix))
                && n.get(prefix.len()..)
                    .is_some_and(|s| s.chars().all(|c| c.is_ascii_digit() || c.is_ascii_whitespace() || matches!(c, '_' | '-' | '(' | ')')))
        })
}

/// An occurrence name that says nothing about the occurrence: a [`placeholder_name`], or a label a
/// writer makes from the place of the occurrence in its own document (`=>[0:1:1:9]`, which board
/// tools' exports give inner occurrences).
fn placeholder_occurrence(n: &str) -> bool {
    placeholder_name(n) || writer_label(n) || n.trim().eq_ignore_ascii_case("next assembly relationship")
}

/// Some STEP writers number their usage IDs `NAUO1`, `NAUO2`, and so on.
fn generated_usage_id(id: &str) -> bool {
    id.strip_prefix("NAUO").is_some_and(|suffix| !suffix.is_empty() && suffix.bytes().all(|b| b.is_ascii_digit()))
}

/// `=>[` and `]` around numbers joined by `:`.
fn writer_label(n: &str) -> bool {
    n.trim()
        .strip_prefix("=>[")
        .and_then(|s| s.strip_suffix(']'))
        .is_some_and(|tag| tag.split(':').all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit())))
}

fn usable(text: &str) -> bool {
    !placeholder_name(text)
}

/// A name that says nothing about its product as an identifier: empty, or an explicit placeholder
/// an exporter gives. Unlike [`placeholder_name`], a bare number is a valid identifier (a part
/// number or a revision), so it is kept.
fn placeholder_identifier(n: &str) -> bool {
    let n = n.trim();
    let lower = n.to_ascii_lowercase();
    n.is_empty()
        || lower.contains("step translator")
        || lower.contains("step processor")
        || ["none", "unknown", "any"].iter().any(|v| n.eq_ignore_ascii_case(v))
}

fn usable_identifier(text: &str) -> bool {
    !generic_name(text) && !placeholder_identifier(text)
}

/// A metadata text: at most [`METADATA_MAX_TEXT_BYTES`], with line breaks and tabs but no other
/// control character.
fn metadata_text_ok(text: &str) -> bool {
    text.len() <= METADATA_MAX_TEXT_BYTES && !text.chars().any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
}

/// A free property's name: 1 to [`METADATA_MAX_NAME_BYTES`] bytes, no control character.
fn metadata_name_ok(name: &str) -> bool {
    !name.is_empty() && name.len() <= METADATA_MAX_NAME_BYTES && !name.chars().any(char::is_control)
}

/// Faces whose boundary runs the wrong way round their normal, as a strict reader sees them:
/// each face's normal is its surface's own parametric normal (∂S/∂u × ∂S/∂v, ISO 10303-42),
/// reversed when `same_sense` is false, and the outer loop must run counter-clockwise seen from
/// that side. These are the faces the STEP reader turns over ([`solidcore_step::topology`]),
/// numbered as the solid's body numbers them. Returns one message per bad face; an error when
/// the file does not parse or has no solid the reader can read.
pub fn step_orientation_errors(text: &str) -> std::result::Result<Vec<String>, String> {
    let ex = p21::parse(text)?;
    let read = solidcore_step::topology::read_solids_with(&ex, &solidcraft_smlib::pcurves::SmlibImportTrims);
    if read.solids.is_empty() {
        return Err(read.failures.first().map_or_else(|| "the file has no solids".into(), |f| format!("solid #{}: {}", f.item, f.message)));
    }
    let mut out = Vec::new();
    for solid in &read.solids {
        let name = if solid.name.trim().is_empty() { format!("solid #{}", solid.item) } else { solid.name.trim().to_string() };
        out.extend(solid.turned.iter().map(|f| format!("{name}: face {f} runs clockwise around its normal")));
    }
    Ok(out)
}

/// Check a STEP file's structure: it parses, no entity id is defined twice, every reference
/// names a defined entity, nothing but root entities (relationships, definitions,
/// presentation) is left unreferenced, and ids are dense (`#1`…`#n`). Returns the entity count.
pub fn step_validate(text: &str) -> std::result::Result<usize, String> {
    let ex = p21::parse(text)?;
    if let Some(d) = ex.duplicates.first() {
        return Err(format!("{} duplicate entity ids (first #{d})", ex.duplicates.len()));
    }
    fn refs(p: &Param, out: &mut Vec<u64>) {
        match p {
            Param::Ref(r) => out.push(*r),
            Param::List(v) | Param::Typed(_, v) => v.iter().for_each(|x| refs(x, out)),
            _ => {}
        }
    }
    let mut ids: Vec<&u64> = ex.entities.keys().collect();
    ids.sort();
    for id in &ids {
        let mut out = Vec::new();
        if let Some(e) = ex.get(**id) {
            e.records.iter().flat_map(|r| &r.params).for_each(|p| refs(p, &mut out));
        }
        if let Some(r) = out.iter().find(|r| ex.get(**r).is_none()) {
            return Err(format!("#{id} refers to undefined #{r}"));
        }
    }
    // Unreferenced entities must be roots of the exchange (relationships, definitions,
    // presentation); anything else is dead data.
    let mut used = std::collections::HashSet::new();
    for e in ex.entities.values() {
        let mut out = Vec::new();
        e.records.iter().flat_map(|r| &r.params).for_each(|p| refs(p, &mut out));
        used.extend(out);
    }
    const ROOTS: &[&str] = &[
        "SHAPE_DEFINITION_REPRESENTATION",
        "APPLICATION_PROTOCOL_DEFINITION",
        "PRODUCT_RELATED_PRODUCT_CATEGORY",
        "PRODUCT_CATEGORY_RELATIONSHIP",
        "SHAPE_REPRESENTATION_RELATIONSHIP",
        "REPRESENTATION_RELATIONSHIP",
        "CONTEXT_DEPENDENT_SHAPE_REPRESENTATION",
        "MECHANICAL_DESIGN_GEOMETRIC_PRESENTATION_REPRESENTATION",
        "DRAUGHTING_MODEL",
        "PROPERTY_DEFINITION_REPRESENTATION",
        "PRESENTATION_LAYER_ASSIGNMENT",
    ];
    for id in &ids {
        if used.contains(*id) {
            continue;
        }
        let Some(e) = ex.get(**id) else { continue };
        if !e.records.iter().any(|r| ROOTS.contains(&r.name.as_str()) || r.name.starts_with("APPLIED_")) {
            return Err(format!("#{id} ({}) is not referenced by anything", e.name()));
        }
    }
    let n = ex.entities.len();
    if ids.last().is_some_and(|m| **m != n as u64) || ids.first().is_some_and(|m| **m != 1) {
        return Err(format!("entity ids are not dense: {n} entities, #{}…#{}", ids.first().map_or(0, |x| **x), ids.last().map_or(0, |x| **x)));
    }
    Ok(n)
}

/// The hash and length of the STEP text, and the selected body occurrence.
type ImportKey = (u64, usize, Option<usize>);

/// A recent import: held weakly, so it lives only as long as someone uses it (the command that
/// read the file, until the timeline has evaluated it), and strongly only when it is small.
struct Recent {
    key: ImportKey,
    /// Read healing the parts its check fails ([`crate::heals_tolerance_defects`]): a read of the
    /// same text with the preference the other way is a different import.
    heal: bool,
    import: std::sync::Weak<StepImport>,
    /// Keeps a small import alive (never read).
    _small: Option<Arc<StepImport>>,
}

/// Recent imports, so a file read for a command and then evaluated in the timeline is only
/// read once.
static RECENT: std::sync::Mutex<Vec<Recent>> = std::sync::Mutex::new(Vec::new());

/// Files up to this size stay cached after their last user is gone (a few cheap re-reads
/// saved); a larger import is freed with the design that holds it.
const KEEP_SMALL_BYTES: usize = 1 << 20;

/// [`step_import`] through a small cache of recent results (keyed by the text). Keep the result
/// while the same text is still to be read elsewhere (in the timeline): that read reuses it.
///
/// It returns once the parts are read: SMLib's check of them runs on after it, on worker
/// threads, and what it finds is in `ImportReport::current` once every check has ended
/// (`ImportReport::checks`). [`step_import`] waits for them instead.
pub fn step_import_shared(text: &str) -> Result<std::sync::Arc<StepImport>> {
    step_import_shared_with_workers(text, parallel::workers())
}

/// [`step_import_shared`] reading only the body occurrence `body_index` names, when one is given.
/// The index addresses the structure walk's body slots in file order: an unreadable body keeps its
/// slot, and each placement of a repeated part has its own. The file is parsed and walked once and
/// only the selected occurrence is converted. A selected read is cached apart from a whole one.
pub fn step_import_selection_shared(text: &str, body_index: Option<usize>) -> Result<std::sync::Arc<StepImport>> {
    step_import_selection_shared_mode(text, body_index, true)
}

/// [`step_import_selection_shared`] choosing whether closed-shell `SHELL_BASED_SURFACE_MODEL`
/// entities stay closed surface bodies (`closed_surface_models == true`) or keep the legacy solid
/// reading (`false`, for designs saved before #35269).
pub fn step_import_selection_shared_mode(text: &str, body_index: Option<usize>, closed_surface_models: bool) -> Result<std::sync::Arc<StepImport>> {
    step_import_selection_with_workers(text, parallel::workers(), body_index, ReadMode { closed_surface_models, ..ReadMode::default() })
}

/// The STEP text a design keeps, read as the design was made from it: `saved` is the product tree
/// it kept of its import. Each part comes in with the shapes and in the state the design holds it
/// in, whatever a new import would choose: later steps of the design work on their faces. A design
/// made before the reader knew alternative shapes has a body for each shape of a part, and one made
/// before it knew states has each state as a part; both keep them all. Any other read is [`step_import_selection_shared_mode`]'s. `workers`: at most so many threads
/// (`None`: as many as there are).
pub fn step_import_of_design(
    text: &str,
    workers: Option<usize>,
    body_index: Option<usize>,
    closed_surface_models: bool,
    saved: &[StepNode],
) -> Result<std::sync::Arc<StepImport>> {
    let workers = workers.unwrap_or_else(parallel::workers);
    let mode = ReadMode { closed_surface_models, saved: None };
    let imp = step_import_selection_with_workers(text, workers, body_index, mode)?;
    // A body the design selected is read whichever shape or state it is of.
    if body_index.is_some() || !imp.chose_other_shapes_than(saved) {
        return Ok(imp);
    }
    step_import_selection_with_workers(text, workers, None, ReadMode { saved: Some(saved), ..mode })
}

/// What a read takes for bodies, where designs hold what an earlier reader took.
#[derive(Clone, Copy)]
struct ReadMode<'a> {
    /// [`Reader::closed_surface_models`].
    closed_surface_models: bool,
    /// The product tree of a design that holds other shapes of the file's parts than a new import
    /// reads ([`Reader::keep_shapes`]).
    saved: Option<&'a [StepNode]>,
}

impl Default for ReadMode<'_> {
    fn default() -> Self {
        Self { closed_surface_models: true, saved: None }
    }
}

/// [`step_import_shared`] with at most `workers` inner worker threads for solid conversion and
/// background checks, used when a caller decodes multiple independent imports in parallel so
/// nested parallelism stays bounded while preserving background check semantics on native targets.
pub fn step_import_shared_with_workers(text: &str, workers: usize) -> Result<std::sync::Arc<StepImport>> {
    step_import_shared_with_workers_mode(text, workers, true)
}

/// [`step_import_shared_with_workers`] choosing whether closed-shell `SHELL_BASED_SURFACE_MODEL`
/// entities stay closed surface bodies (`closed_surface_models == true`) or keep the legacy solid
/// reading (`false`, for designs saved before #35269).
pub fn step_import_shared_with_workers_mode(text: &str, workers: usize, closed_surface_models: bool) -> Result<std::sync::Arc<StepImport>> {
    step_import_selection_with_workers(text, workers, None, ReadMode { closed_surface_models, ..ReadMode::default() })
}

/// A cache-hit import refreshed to the time stamp of the file being read now: the geometry is
/// the same file, only the header date moved, so the import reports the current file's stamp
/// rather than the one it was first read from. Clones the import only when the stamp changed
/// (the bodies share their storage, so the clone is shallow).
fn with_file_time_stamp(imp: Arc<StepImport>, text: &str) -> Arc<StepImport> {
    let Some(time_stamp) = solidcraft_geom::step_text::file_name_timestamp(text.as_bytes()) else {
        return imp;
    };
    if imp.time_stamp == time_stamp {
        return imp;
    }
    match Arc::try_unwrap(imp) {
        Ok(mut imp) => {
            imp.time_stamp = time_stamp;
            Arc::new(imp)
        }
        Err(shared) => {
            let mut imp = (*shared).clone();
            imp.time_stamp = time_stamp;
            Arc::new(imp)
        }
    }
}

/// The STEP text with the header's volatile timestamps pinned to a fixed sentinel, for cache
/// keys only: the parser always sees the original text. Borrows the input when nothing needs
/// pinning (a header already pinned, or no header at all).
fn pinned_text(text: &str) -> std::borrow::Cow<'_, str> {
    match solidcraft_geom::step_text::normalize_header_timestamps(text.as_bytes()) {
        std::borrow::Cow::Borrowed(_) => std::borrow::Cow::Borrowed(text),
        std::borrow::Cow::Owned(bytes) => match String::from_utf8(bytes) {
            Ok(pinned) => std::borrow::Cow::Owned(pinned),
            Err(_) => std::borrow::Cow::Borrowed(text),
        },
    }
}

fn step_import_selection_with_workers(text: &str, workers: usize, body_index: Option<usize>, mode: ReadMode) -> Result<std::sync::Arc<StepImport>> {
    let pinned = pinned_text(text);
    let (key, heal) = (text_key_mode(pinned.as_ref(), body_index, mode), crate::heals_tolerance_defects());
    if let Some(imp) = recent(key, heal) {
        return Ok(with_file_time_stamp(imp, text));
    }
    let _span = solidcraft_profile::span("import", "step.import");
    // The same bytes read under the same settings by this build before, checked: taken as kept
    // ([`store`]), not read again.
    let stored = store::find(pinned.as_ref(), body_index, heal, mode);
    // The pinned copy is for the keys alone: let go of it before the file is read.
    drop(pinned);
    if let Some((store, stored_key)) = &stored
        && let Some(imp) = store::load(store.as_ref(), stored_key)
    {
        let imp = with_file_time_stamp(Arc::new(imp), text);
        remember(key, heal, &imp, text.len() <= KEEP_SMALL_BYTES);
        return Ok(imp);
    }
    LiveReading::with_selection_mode_options(text, workers.max(1), cfg!(target_arch = "wasm32"), body_index, Some(key), stored, mode)?.finish_shared()
}

/// The import the recent imports still hold for `key`, read healing its parts or not (`heal`).
fn recent(key: ImportKey, heal: bool) -> Option<Arc<StepImport>> {
    RECENT.lock().ok()?.iter().filter(|r| r.key == key && r.heal == heal).find_map(|r| r.import.upgrade())
}

/// The cache key of a STEP text and selection: a whole read and a selected one are apart.
fn text_key(text: &str, body_index: Option<usize>) -> ImportKey {
    text_key_mode(text, body_index, ReadMode::default())
}

/// The cache key of a STEP text, selection, and mode: a whole read, a selected one, a legacy
/// solid read, and one in the shapes a design holds are kept apart.
fn text_key_mode(text: &str, body_index: Option<usize>, mode: ReadMode) -> ImportKey {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut h);
    if !mode.closed_surface_models {
        "legacy-closed-surface-solid".hash(&mut h);
    }
    if let Some(saved) = mode.saved {
        ("shapes-as-saved", outline(saved)).hash(&mut h);
    }
    (h.finish(), text.len(), body_index)
}

/// Keep `imp`, read healing its parts or not (`heal`), in the recent imports. The four-entry
/// limit applies only to the strong references that retain small imports after their callers let
/// go. Weak lookups for active imports must stay until their external owners release them,
/// however many there are (#18814).
fn remember_in(cache: &mut Vec<Recent>, key: ImportKey, heal: bool, imp: &Arc<StepImport>, small: bool) {
    cache.retain(|r| (r.key, r.heal) != (key, heal) && r.import.strong_count() > 0);
    cache.push(Recent { key, heal, import: Arc::downgrade(imp), _small: small.then(|| imp.clone()) });
    let mut small_kept = 0;
    for recent in cache.iter_mut().rev() {
        if recent._small.is_some() {
            small_kept += 1;
            if small_kept > 4 {
                recent._small = None;
            }
        }
    }
    // Removing our last strong reference drops an otherwise unowned import. Externally held
    // imports retain their weak entry, including the fifth and later imports of an assembly.
    cache.retain(|r| r.import.strong_count() > 0);
}

fn remember(key: ImportKey, heal: bool, imp: &Arc<StepImport>, small: bool) {
    #[cfg(test)]
    let _others = recent_for_tests::wait();
    if let Ok(mut cache) = RECENT.lock() {
        remember_in(&mut cache, key, heal, imp, small);
    }
}

/// Tests that assert what the cache of recent reads holds: under `cargo test` the tests of
/// this crate run as threads of one process and share [`RECENT`], which lets go of the oldest
/// small import when a fifth comes. While a test holds [`recent_for_tests::hold`], reads on other threads wait to
/// be remembered, so nothing the test remembered is pushed out; its own reads (remembered on its
/// own thread) go on. Under nextest each test is its own process.
#[cfg(test)]
pub(crate) mod recent_for_tests {
    use std::sync::{PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard};

    static GATE: RwLock<()> = RwLock::new(());

    std::thread_local! {
        static HOLDER: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }

    /// Held by a test: reads on other threads are remembered once it is dropped.
    pub(crate) struct Held {
        _gate: RwLockWriteGuard<'static, ()>,
    }

    impl Drop for Held {
        fn drop(&mut self) {
            HOLDER.with(|h| h.set(false));
        }
    }

    /// Hold the cache for this thread's reads alone.
    pub(crate) fn hold() -> Held {
        let gate = GATE.write().unwrap_or_else(PoisonError::into_inner);
        HOLDER.with(|h| h.set(true));
        Held { _gate: gate }
    }

    /// For [`super::remember`]: waits while another thread holds the cache.
    pub(super) fn wait() -> Option<RwLockReadGuard<'static, ()>> {
        if HOLDER.with(|h| h.get()) {
            return None;
        }
        Some(GATE.read().unwrap_or_else(PoisonError::into_inner))
    }
}

/// Let go of every recent import ([`step_import_shared`]'s cache), so the next read of a text
/// does not find it there: for tests of what a read finds elsewhere.
#[doc(hidden)]
pub fn forget_recent_step_imports() {
    if let Ok(mut cache) = RECENT.lock() {
        cache.clear();
    }
}

/// Imports the cache still holds alive, and how many STEP bytes they came from (tests and
/// diagnostics: a closed design must not leave its import behind).
pub fn step_cache_alive() -> (usize, usize) {
    RECENT.lock().map(|c| c.iter().filter(|r| r.import.strong_count() > 0).fold((0, 0), |(n, b), r| (n + 1, b + r.key.1))).unwrap_or((0, 0))
}

/// Read a STEP file: its solids (as bodies, placed by the assembly structure) and the tree, with
/// SMLib's check of its parts done (a part the check fails is a `NeedsRepair` warning, after the
/// read's own warnings).
pub fn step_import(text: &str) -> Result<StepImport> {
    step_import_with_workers(text, parallel::workers())
}

fn step_import_with_workers(text: &str, workers: usize) -> Result<StepImport> {
    let _span = solidcraft_profile::span("import", "step.import");
    let heal = crate::heals_tolerance_defects();
    let stored = store::find(text, None, heal, ReadMode::default());
    if let Some((store, stored_key)) = &stored
        && let Some(imp) = store::load(store.as_ref(), stored_key)
    {
        return settled(imp);
    }
    LiveReading::with_selection_mode(text, workers, workers <= 1, None, None, stored)?.finish()
}

/// [`step_import`] without SMLib's check of the parts, so without the heal of those it fails:
/// the bodies as read, for a caller that only meshes them and models on none (an IFC item read
/// as the exact shape it is). A part SMLib refuses outright still says so.
pub fn step_import_unchecked(text: &str) -> Result<StepImport> {
    let _span = solidcraft_profile::span("import", "step.import");
    let workers = parallel::workers();
    let mut reading = LiveReading::with_selection_mode(text, workers, workers <= 1, None, None, None)?;
    reading.rd.check_parts = false;
    reading.finish()
}

/// A STEP file being read a piece at a time, for a caller that can't wait for the whole read
/// in one go (the web app, which has one thread and must keep drawing): [`StepReading::new`]
/// parses the file and walks its structure, each [`StepReading::step`] converts the next few
/// solids into bodies, and [`StepReading::finish_shared`] gives the import, cached as
/// [`step_import_shared`] would, so a command reading the same text next finds it read.
/// When the same STEP text is already cached in memory or in the persistent import store,
/// [`StepReading::new`] and [`StepReading::new_selection`] reuse it immediately.
pub struct StepReading {
    state: ReadingState,
}

enum ReadingState {
    Cached(Arc<StepImport>),
    Live(Box<LiveReading>),
}

struct LiveReading {
    rd: Reader,
    tree: Vec<StepNode>,
    /// Whether the file had one root product before a body was selected.
    source_single_root: bool,
    /// The one body occurrence this reading converts, when a selection was asked for.
    body_index: Option<usize>,
    /// The key [`Self::finish_shared`] remembers the import under; none for a read that is not
    /// cached ([`step_import`]).
    key: Option<ImportKey>,
    small: bool,
    /// One solid per step (no worker threads to share a batch between).
    single: bool,
    /// Heal the parts the checks fail ([`crate::heals_tolerance_defects`] when the read began).
    heal: bool,
    /// The parts' checks wait for this thread to run them after the read
    /// ([`ImportChecks::defer_on_this_thread`], the browser's page): not in the steps either.
    defer: bool,
    /// Installed import store and key to populate once checks end.
    stored: Option<(Arc<dyn ImportStore>, String)>,
}

impl StepReading {
    /// Parse `text` and walk it (or reuse a cached import); the solids are converted by [`Self::step`].
    pub fn new(text: &str) -> Result<StepReading> {
        Self::new_selection(text, None)
    }

    #[cfg(test)]
    fn with_workers(text: &str, workers: usize) -> Result<LiveReading> {
        LiveReading::with_selection_mode(text, workers, workers <= 1, None, Some(text_key(pinned_text(text).as_ref(), None)), None)
    }

    /// As [`Self::new`], converting only the body occurrence `body_index` names when one is given
    /// (see [`step_import_selection_shared`]).
    pub fn new_selection(text: &str, body_index: Option<usize>) -> Result<StepReading> {
        if crate::watch::cancelled() {
            return Err(crate::watch::cancelled_error("STEP import"));
        }
        let pinned = pinned_text(text);
        let (key, heal) = (text_key(pinned.as_ref(), body_index), crate::heals_tolerance_defects());
        if let Some(imp) = recent(key, heal) {
            return Ok(StepReading { state: ReadingState::Cached(with_file_time_stamp(imp, text)) });
        }
        let stored = store::find(pinned.as_ref(), body_index, heal, ReadMode::default());
        // The pinned copy is for the keys alone: let go of it before the file is read.
        drop(pinned);
        if let Some((store, stored_key)) = &stored
            && let Some(imp) = store::load(store.as_ref(), stored_key)
        {
            let imp = with_file_time_stamp(Arc::new(imp), text);
            remember(key, heal, &imp, text.len() <= KEEP_SMALL_BYTES);
            return Ok(StepReading { state: ReadingState::Cached(imp) });
        }
        let workers = parallel::workers();
        Ok(StepReading {
            state: ReadingState::Live(Box::new(LiveReading::with_selection_mode(text, workers, workers <= 1, body_index, Some(key), stored)?)),
        })
    }

    /// Convert the next solid (or batch of solids); false once all are converted (or the
    /// watch cancelled the import).
    ///
    /// With no worker threads, the steps after the last conversion check the parts in SMLib, one
    /// part a step ([`checks`]); with them, or when the checks wait for this thread to run them
    /// later ([`ImportChecks::defer_on_this_thread`]), [`Self::finish_shared`] leaves the checks
    /// running.
    pub fn step(&mut self) -> bool {
        match &mut self.state {
            ReadingState::Cached(_) => false,
            ReadingState::Live(live) => live.step(),
        }
    }

    /// Solids converted, of the solids to convert.
    pub fn progress(&self) -> (usize, usize) {
        match &self.state {
            ReadingState::Cached(imp) => {
                let n = imp.bodies.len().max(1);
                (n, n)
            }
            ReadingState::Live(live) => live.progress(),
        }
    }

    /// The import, once [`Self::step`] has converted every solid, with SMLib's check of its parts
    /// done: what the check found is in its warnings, after the read's own.
    pub fn finish(self) -> Result<StepImport> {
        match self.state {
            ReadingState::Cached(imp) => settled((*imp).clone()),
            ReadingState::Live(live) => live.finish(),
        }
    }

    /// The import, cached for the next read of the same text, with SMLib's check of its parts
    /// still running (`ImportReport::checks`; in the steps before, with no worker threads).
    pub fn finish_shared(self) -> Result<Arc<StepImport>> {
        match self.state {
            ReadingState::Cached(imp) => Ok(imp),
            ReadingState::Live(live) => live.finish_shared(),
        }
    }
}

impl LiveReading {
    fn with_selection_mode(
        text: &str,
        workers: usize,
        single: bool,
        body_index: Option<usize>,
        key: Option<ImportKey>,
        stored: Option<(Arc<dyn ImportStore>, String)>,
    ) -> Result<LiveReading> {
        Self::with_selection_mode_options(text, workers, single, body_index, key, stored, ReadMode::default())
    }

    fn with_selection_mode_options(
        text: &str,
        workers: usize,
        single: bool,
        body_index: Option<usize>,
        key: Option<ImportKey>,
        stored: Option<(Arc<dyn ImportStore>, String)>,
        mode: ReadMode,
    ) -> Result<LiveReading> {
        let _span = solidcraft_profile::span("import", "step.read_structure");
        let watch = crate::watch::current();
        let cancelled = || watch.as_ref().is_some_and(|w| w.cancelled());
        let parsed = solidcraft_profile::scope("import", "step.parse", || p21::parse(text));
        let ex = match parsed {
            Ok(ex) => Arc::new(ex),
            Err(_) if cancelled() => return Err(crate::watch::cancelled_error("STEP import")),
            Err(e) => return Err(KernelError::Invalid(e)),
        };
        let mut rd = Reader::new(ex.clone(), workers);
        rd.closed_surface_models = mode.closed_surface_models;
        rd.watch = watch.clone();
        solidcraft_profile::scope("import", "step.index", || rd.index());
        // The figures the file states for its parts are about whole parts: a read of one body
        // occurrence does not check them.
        if body_index.is_none() {
            rd.stated = solidcore_step::validation::read(&ex);
        }
        rd.read_materials();
        // Roots: product definitions that are nobody's component.
        let child_pds: HashSet<u64> =
            rd.children.values().flatten().filter_map(|n| ex.get(*n).and_then(|e| e.params().get(4)).and_then(Param::as_ref_id)).collect();
        let mut roots: Vec<u64> =
            ex.entities.iter().filter(|(id, e)| e.name() == "PRODUCT_DEFINITION" && !child_pds.contains(id)).map(|(id, _)| *id).collect();
        roots.sort();
        // A product that no top-level product reaches (its parent is missing, or it and its parent are components of
        // one another) is never walked: say its structure is left out (its solids still come in).
        let (cut_off, in_loop) = rd.products_no_root_reaches(&roots);
        if let Some(&first) = cut_off.first() {
            let n = cut_off.len();
            let looping = if in_loop { ", and some of them are components of one another" } else { "" };
            rd.warn(format!(
                "{n} product definition(s) are not reachable from any top-level product{looping} (first #{first}, \"{}\"): their assembly structure is left out and their solids come in without it",
                rd.product_name(first)
            ));
        }
        // A selected body is counted among those of every shape, as before the reader knew
        // alternatives: the numbers designs and scripts hold stay the same.
        rd.read_states(&roots, &HashSet::new(), &child_pds);
        if body_index.is_none() {
            rd.part_states(&rd.states.iter().flatten().filter(|s| !s.used).map(|s| s.definition).collect());
        }
        let mut templates = rd.mapped_template_products(&roots, body_index.is_some());
        if !rd.states.is_empty() && !templates.is_empty() {
            rd.read_states(&roots, &templates, &child_pds);
        }
        let mut left_out = HashMap::new();
        if body_index.is_some() {
            rd.use_every_shape();
            rd.place_states(&HashSet::new());
        } else {
            let in_states = !rd.states.is_empty();
            left_out = rd.leave_out_states(mode.saved);
            let unplaced = left_out.keys().copied().collect();
            // Only what comes in places a template.
            let kept: Vec<u64> = roots.iter().copied().filter(|pd| !left_out.contains_key(pd)).collect();
            if in_states {
                rd.part_states(&unplaced);
                rd.place_states(&unplaced);
                templates = rd.mapped_template_products(&kept, false);
            }
            if let Some(saved) = mode.saved {
                rd.keep_shapes(&kept, &mut templates, saved);
            }
        }
        rd.read_owners();
        let identity = IDENTITY;
        let mut tree = Vec::new();
        for pd in roots.into_iter().filter(|pd| !templates.contains(pd) && !left_out.contains_key(pd)) {
            tree.push(rd.node(pd, identity, identity, &[], None, 0, &mut Vec::new()));
        }
        // The alternatives of a template left out above stay out with it, and so does a state left out.
        let unplaced = rd.alternatives.iter().filter(|p| templates.contains(&p.definition)).flat_map(|p| rd.left_out(p));
        let unplaced: HashSet<u64> = unplaced.chain(left_out.into_values().flatten()).collect();
        // Solids outside any product structure (bare geometry files).
        let mut loose: Vec<u64> = rd
            .reps
            .iter()
            .flat_map(|(r, (items, _))| items.iter().map(move |i| (*r, *i)))
            .filter(|(_, i)| !rd.used_items.contains(i) && !unplaced.contains(i))
            .filter(|(_, i)| ex.get(*i).is_some_and(|e| solidcore_step::topology::is_solid_item(e.name()) || tessellated::is_item(e)))
            .map(|(r, _)| r)
            .collect();
        loose.sort();
        loose.dedup();
        if !loose.is_empty() {
            let mut bodies = Vec::new();
            rd.node_items = rd.used_items.clone();
            rd.visits = 0;
            rd.walk_owner = None;
            for r in loose {
                rd.rep_bodies(r, &identity, &[], "Import", None, &mut bodies, 0);
            }
            tree.push(StepNode {
                name: "Import".into(),
                occurrence: None,
                transform: identity,
                metadata: StepMetadata::default(),
                bodies,
                items: Vec::new(),
                left_out: Vec::new(),
                children: Vec::new(),
            });
        }
        // Topology outside every representation (bare geometry files, or ones whose topology no
        // representation lists): its unlisted solids, shells and faces, read in the file's one
        // representation context where it has exactly one.
        if rd.plan.is_empty() {
            let roots = solidcore_step::topology::roots(&ex);
            if !roots.is_empty() {
                let mut contexts = ex.entities.iter().filter(|(_, e)| e.has("GEOMETRIC_REPRESENTATION_CONTEXT")).map(|(id, _)| *id);
                let context = match (contexts.next(), contexts.next()) {
                    (Some(c), None) => Some(c),
                    _ => None,
                };
                rd.reps.insert(UNLISTED, (roots, context));
                let mut bodies = Vec::new();
                rd.node_items = rd.used_items.clone();
                rd.visits = 0;
                rd.rep_bodies(UNLISTED, &identity, &[], "Import", None, &mut bodies, 0);
                tree.push(StepNode {
                    name: "Import".into(),
                    occurrence: None,
                    transform: identity,
                    metadata: StepMetadata::default(),
                    bodies,
                    items: Vec::new(),
                    left_out: Vec::new(),
                    children: Vec::new(),
                });
            }
        }
        let source_single_root = tree.len() == 1;
        if let Some(index) = body_index {
            if rd.cancelled || cancelled() {
                return Err(crate::watch::cancelled_error("STEP import"));
            }
            let count = rd.plan.len();
            let Some(selected) = std::mem::take(&mut rd.plan).into_iter().nth(index) else {
                return Err(KernelError::Invalid(format!("STEP body_index {index} is out of range: the file has {count} body slots")));
            };
            rd.uses.clear();
            rd.uses.insert(selected.item, 1);
            rd.plan.push(selected);
            rd.shown_within = rd.shown_within.remove(&index).map(|within| (0, within)).into_iter().collect();
            rd.solid_items = 1;
            tree.retain_mut(|node| retain_step_body(node, index));
        }
        Ok(LiveReading {
            rd,
            tree,
            source_single_root,
            body_index,
            key,
            small: text.len() <= KEEP_SMALL_BYTES,
            single,
            heal: crate::heals_tolerance_defects(),
            defer: checks::defers(),
            stored,
        })
    }

    /// Convert the next solid (or batch of solids); false once all are converted (or the
    /// watch cancelled the import).
    ///
    /// With no worker threads, the steps after the last conversion check the parts in SMLib, one
    /// part a step ([`checks`]); with them, or when the checks wait for this thread to run them
    /// later, [`Self::finish_shared`] leaves the checks running.
    fn step(&mut self) -> bool {
        let _span = solidcraft_profile::span("import", "step.convert_batch");
        if self.rd.convert_next(self.single) {
            return true;
        }
        if !self.single || self.defer || self.rd.cancelled || self.rd.watch.as_ref().is_some_and(|w| w.cancelled()) {
            return false;
        }
        let Some(job) = self.rd.check_jobs.get(self.rd.check_outcomes.len()) else { return false };
        let outcome = checks::check(job);
        self.rd.check_outcomes.push(outcome);
        true
    }

    /// Solids converted, of the solids to convert.
    fn progress(&self) -> (usize, usize) {
        (self.rd.converted, self.rd.plan.len())
    }

    /// The import, once [`Self::step`] has converted every solid, with SMLib's check of its parts
    /// done: what the check found is in its warnings, after the read's own.
    fn finish(mut self) -> Result<StepImport> {
        let stored = self.stored.take();
        let over = solidcraft_smlib::stop::current();
        let imp = self.finish_checking(over)?;
        if let Some((store, stored_key)) = stored {
            store::keep_when_checked(store, stored_key, &imp);
        }
        settled(imp)
    }

    /// The import, once [`Self::step`] has converted every solid, with SMLib's check of its parts
    /// started (under `over` too, when given): `ImportReport::checks`.
    fn finish_checking(mut self, over: Option<solidcraft_smlib::stop::Stop>) -> Result<StepImport> {
        // Explicit frame-by-frame reads keep their original step size. A desktop caller
        // finishing the whole read can start independent parts across the next window boundary.
        #[cfg(not(target_arch = "wasm32"))]
        if !self.single && self.rd.plan.len() - self.rd.converted > MAX_WINDOW {
            let parent = solidcraft_smlib::stop::current();
            parallel::with_queue(&self.rd.ex.clone(), self.rd.workers, self.rd.converted, |mut queue| {
                loop {
                    if parent.as_ref().is_some_and(|token| token.is_stopped()) {
                        self.rd.cancelled = true;
                        break;
                    }
                    if !solidcraft_profile::scope("import", "step.convert_batch", || self.rd.convert_window(false, queue.as_deref_mut())) {
                        break;
                    }
                }
            });
        }
        while self.step() {}
        let _span = solidcraft_profile::span("import", "step.finish");
        let rd = &mut self.rd;
        // Cancelled: what was read so far is dropped here, not cached.
        if rd.cancelled || rd.watch.as_ref().is_some_and(|w| w.cancelled()) {
            return Err(crate::watch::cancelled_error("STEP import"));
        }
        let mut tree = std::mem::take(&mut self.tree);
        for n in &mut tree {
            rd.remap_node(n);
        }
        rd.check_stated();
        rd.note_shapes();
        if self.body_index.is_none() {
            rd.note_states();
        }
        let representations = rd.representations(self.body_index.is_some());
        // A product whose only solid failed stays, so the tree still says where that solid was.
        tree.retain(|n| !n.bodies.is_empty() || !n.left_out.is_empty() || !n.children.is_empty());
        let ex = rd.ex.clone();
        if let Some(first) = ex.duplicates.first() {
            rd.warn(format!("{} entity ids are defined twice (first #{first}); the first definitions were used", ex.duplicates.len()));
        }
        if let Some(warning) = solidcore_record::step::protocol::declared(&ex.schemas).warning {
            rd.warn(warning);
        }
        // Curves on their own are left out: the import takes solids and surfaces only.
        let free = free_curves::find(&ex, rd.reps.values().map(|(items, _)| items.as_slice()));
        let note = free.as_ref().map(|free| format!("{} not imported: curves that belong to no face or edge can't be imported yet", free.counted()));
        if let Some(note) = &note {
            rd.warn(note.clone());
        }
        let warnings: Vec<String> = rd.warnings.iter().map(|(m, n)| if n.times > 1 { format!("{m} (×{})", n.times) } else { m.clone() }).collect();
        let single_root = if self.body_index.is_some() { self.source_single_root } else { tree.len() == 1 };
        let mut report = rd.report(&warnings, single_root);
        let jobs = std::mem::take(&mut rd.check_jobs);
        // A check the caller's token stopped stops the import, as a stopped read does.
        if self.single && rd.check_outcomes.iter().any(|o| matches!(o, checks::Outcome::Stopped)) {
            return Err(crate::watch::cancelled_error("STEP import"));
        }
        // What healing the parts the checks fail needs (nothing to copy when there is no check).
        let heals = if jobs.is_empty() || !self.heal {
            // The preference off: the parts stay as read, with what their checks found.
            checks::Heals { as_read: !self.heal, ..checks::Heals::default() }
        } else {
            checks::Heals {
                as_read: false,
                instances: std::mem::take(&mut rd.instances),
                paints: checks::Paints { colors: rd.colors.clone(), color_names: rd.color_names.clone(), opacity: rd.opacity.clone() },
                uses: rd.uses.clone(),
            }
        };
        report.checks = if self.single && !self.defer {
            let checks = checks::ImportChecks::ran(&jobs, std::mem::take(&mut rd.check_outcomes), &heals);
            // The heal runs here, under the caller's token: a heal it stopped stops the import
            // too, so no stopped run is kept for the next read of the same text (#7167).
            if checks.stopped() {
                return Err(crate::watch::cancelled_error("STEP import"));
            }
            checks
        } else {
            checks::ImportChecks::start(jobs, heals, rd.workers, over)
        };
        if rd.bodies.is_empty() {
            // Warnings are sorted by text, so a property note can precede every failed solid.
            let failures: Vec<_> = report
                .issues
                .iter()
                .filter(|issue| matches!(issue.kind, IssueKind::NotImported | IssueKind::Refused))
                .map(|issue| issue.detail.as_str())
                .collect();
            let only_curves = free.filter(|free| free.only && rd.plan.is_empty());
            let why = if let Some(free) = only_curves {
                format!("the file holds only free curves, which can't be imported yet: {}", free.counted())
            } else if failures.is_empty() {
                // The note on free curves is not why nothing was built.
                warnings.into_iter().find(|w| note.as_ref() != Some(w)).unwrap_or_else(|| "the file has no solids".into())
            } else {
                failures.join("; ")
            };
            return Err(KernelError::Failed(match self.body_index {
                Some(index) => format!("STEP body_index {index} could not be imported ({why})"),
                None => format!("STEP import: no bodies ({why})"),
            }));
        }
        let bodies = std::mem::take(&mut rd.bodies);
        Ok(StepImport {
            bodies,
            tree,
            warnings,
            report,
            representations,
            schema: ex.schemas.join(", "),
            system: ex.originating_system.clone(),
            preprocessor: ex.preprocessor.clone(),
            description: ex.description.clone(),
            author: ex.header.authors.join("; "),
            organization: ex.header.organizations.join("; "),
            authors: ex.header.authors.clone(),
            organizations: ex.header.organizations.clone(),
            file_name: ex.header.file_name.clone(),
            time_stamp: ex.header.time_stamp.clone(),
            authorization: ex.header.authorization.clone(),
        })
    }

    /// The import, cached for the next read of the same text, with SMLib's check of its parts
    /// still running (`ImportReport::checks`; in the steps before, with no worker threads).
    fn finish_shared(mut self) -> Result<Arc<StepImport>> {
        let (key, small, heal, stored) = (self.key, self.small, self.heal, self.stored.take());
        let imp = Arc::new(self.finish_checking(None)?);
        if let Some(key) = key {
            remember(key, heal, &imp, small);
        }
        if let Some((store, stored_key)) = stored {
            store::keep_when_checked(store, stored_key, &imp);
        }
        Ok(imp)
    }
}

/// Keep the path to the selected occurrence, its one remaining slot renumbered to 0.
fn retain_step_body(node: &mut StepNode, index: usize) -> bool {
    node.bodies.retain_mut(|slot| {
        if *slot != index {
            return false;
        }
        *slot = 0;
        true
    });
    node.children.retain_mut(|child| retain_step_body(child, index));
    !node.bodies.is_empty() || !node.children.is_empty()
}

#[cfg(test)]
mod conic_tests;
#[cfg(test)]
mod tests;

#[cfg(test)]
mod creo_occurrence_name_tests {
    use super::placeholder_occurrence;

    #[test]
    fn creo_boilerplate_occurrence_name_is_a_placeholder() {
        assert!(placeholder_occurrence("Next assembly relationship"));
        assert!(placeholder_occurrence("next assembly relationship"));
        assert!(!placeholder_occurrence("SPACER"));
    }
}
