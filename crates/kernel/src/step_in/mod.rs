//! STEP import (ISO 10303-21 files, AP203/AP214/AP242 geometry).
//!
//! scx reads the file: [`p21`] parses the exchange structure (`scx_p21`), and `scx_step` reads
//! its product structure and units and builds each body once ([`scx_step::import`]), checking
//! and, where asked, healing it. This module places each body where the assembly puts it, names
//! and colours it as the file says, and words what could not be read. STEP files are untrusted:
//! every count and nesting depth is capped, and what cannot be read becomes a warning rather
//! than a failure wherever the rest of the file is still usable.

mod angles;
mod checks;
mod free_curves;
pub mod frozen;
pub mod kept_json;
mod metadata;
#[cfg(test)]
use metadata::writer_label;
pub mod p21;
pub(crate) mod part;
mod read_as;
pub mod records;
mod shapes;
mod store;

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::body::Body;
use crate::{KernelError, Result};
pub use checks::HealedBody;
pub use checks::ImportCheckProgress;
pub use checks::ImportCheckStage;
pub use checks::ImportCheckWait;
pub use checks::ImportChecks;
pub use checks::ImportHeals;
use p21::{Exchange, Param};
pub use read_as::StepReadAs;
use scx_p21::product::representation_params;
use scx_p21::units::{UndefinedPrefix, UnitKind};
pub use shapes::PartShape;
pub use store::{ImportStore, finish_kept_imports, set_import_store, wait_for_kept_imports, with_import_store};

/// A body read from a STEP file.
#[derive(Clone, Debug)]
pub struct ImportedBody {
    /// Immutable STEP source item, scoped to its embedded payload.
    pub source_item: u64,
    /// Original STEP face entity of each kernel face, including seam pieces.
    pub face_origin: Vec<u64>,
    /// The number each face has when the body's shells are taken in the order the file lists them,
    /// where the body has them in another one. scx keeps the file's order, so its imports have none.
    pub face_numbers: Option<Vec<usize>>,
    /// Solid name (the brep's label), else the product name.
    pub name: String,
    /// Original face label shared by every imported face, when meaningful and unambiguous.
    /// Kept separately so callers can still choose the source solid name.
    pub common_face_name: Option<String>,
    pub body: Body,
    /// Surface colour (linear-ish RGB 0..1) from the file's presentation styles.
    pub color: Option<[f32; 3]>,
    /// Product names from the root to the part that holds the body (the last is the part's own
    /// name; empty for a solid outside any product).
    pub path: Vec<String>,
    /// The name of the assembly occurrence (instance) that holds the body: the usage's name in
    /// the file, else its id. `None` for a body of a root product or outside any product.
    pub instance: Option<String>,
    /// The body is a closed solid (false: faces were left out, or the file had a surface model).
    pub closed: bool,
    /// Faces read from the file (each body face is one of them: `face_origin`).
    pub file_faces: usize,
    /// No B-rep could be made of the whole solid, and this is why (the import's warnings say so
    /// too, naming each face left out): `body` is an open surface body of the solid's exact faces
    /// but those.
    pub refused: Option<String>,
    /// The file marks the body invisible (`INVISIBILITY`), so the design starts with it hidden.
    pub hidden: bool,
    /// The presentation layer the file puts the body on (`PRESENTATION_LAYER_ASSIGNMENT`), by
    /// its name; `None` when it is on none.
    pub layer: Option<String>,
    /// The physical material the file states for the body ([`scx_step::material::read`]): on a
    /// shape aspect of its part that lists the body, else on its part. `None` when the file
    /// states none, or for a body outside any product.
    pub material: Option<FileMaterial>,
}

/// A physical material as a STEP file states it: its name, its density, or both.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FileMaterial {
    /// The material's name.
    pub name: Option<String>,
    /// Its density (g/cm³).
    pub density: Option<f64>,
}

/// Product metadata a STEP file gives a product (part number, description, revision, material,
/// finish, free properties), mapped to SolidCraft's names: read from the parsed exchange
/// (`metadata.rs`), each product definition's own fields and its `PROPERTY_DEFINITION`s.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StepMetadata {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub part_number: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub revision: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub material: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub finish: String,
    /// Free properties, by name, including `drawing_number`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub properties: BTreeMap<String, String>,
}

impl StepMetadata {
    pub fn is_empty(&self) -> bool {
        self.part_number.is_empty()
            && self.description.is_empty()
            && self.revision.is_empty()
            && self.material.is_empty()
            && self.finish.is_empty()
            && self.properties.is_empty()
    }
}

/// One product occurrence in the file's assembly tree.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StepNode {
    pub name: String,
    /// The name of the usage that places this product in its parent: the file's name for the
    /// occurrence (a board tool's reference designator, `R1`), else its id, whichever says
    /// something ([`metadata::placeholder_occurrence`]). `None` for a root, and when neither does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub occurrence: Option<String>,
    /// Placement in the parent (column-major 4×4, millimetres).
    pub transform: [[f64; 4]; 4],
    /// Product metadata the file gives this product ([`StepMetadata`]); empty for the loose
    /// bodies no product holds.
    #[serde(default, skip_serializing_if = "StepMetadata::is_empty")]
    pub metadata: StepMetadata,
    /// Indices into [`StepImport::bodies`] of this product's own bodies.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bodies: Vec<usize>,
    /// The STEP item (solid entity id) each of `bodies` was read from: which solid of the file
    /// a body is, whatever number a reader gives it. Empty in designs saved before it was kept.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub items: Vec<u64>,
    /// This product's solids that were not imported (the reader could not read them), each at
    /// its place among the product's solids in file order: a body index is never reused for
    /// the solid after one that failed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub left_out: Vec<LeftOut>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<StepNode>,
}

/// A solid of a product that was not imported: its place among the product's solids in file
/// order (the imported ones are `bodies`, in that order, around it), and its STEP item.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LeftOut {
    pub at: usize,
    pub item: u64,
}

/// Result of [`step_import`].
#[derive(Clone, Debug)]
pub struct StepImport {
    pub bodies: Vec<ImportedBody>,
    /// Root products (an assembly tree; a plain part is a single root).
    pub tree: Vec<StepNode>,
    /// What could not be read (unsupported entities, faces left out…).
    pub warnings: Vec<String>,
    /// The same, by kind and part, with what came in of the file's parts: for a summary in words.
    pub report: ImportReport,
    /// The shapes of each part the file gives several of, with those it names as alternatives
    /// left out; empty for a file that names none, and for a design's import from before they were
    /// known.
    pub representations: Vec<PartShape>,
    /// FILE_SCHEMA (e.g. `AUTOMOTIVE_DESIGN`, `CONFIG_CONTROL_DESIGN`, `AP242_…`).
    pub schema: String,
    /// FILE_NAME originating system.
    pub system: String,
    /// FILE_NAME preprocessor version.
    pub preprocessor: String,
    /// FILE_DESCRIPTION text.
    pub description: String,
    /// FILE_NAME author(s), joined with `"; "`.
    pub author: String,
    /// FILE_NAME organization(s), joined with `"; "`.
    pub organization: String,
    /// FILE_NAME authors, as written.
    pub authors: Vec<String>,
    /// FILE_NAME organizations, as written.
    pub organizations: Vec<String>,
    /// FILE_NAME name.
    pub file_name: String,
    /// FILE_NAME time stamp.
    pub time_stamp: String,
    /// FILE_NAME authorization.
    pub authorization: String,
}

impl StepImport {
    /// The import once the check of its parts has ended (waiting for it): what it found is in
    /// `warnings` and `report.issues`, after the read's own, and no check is left running. A
    /// token that stopped a check stops the import ("STEP import cancelled").
    fn settled(mut self) -> Result<StepImport> {
        let report = self.report.settled().ok_or_else(|| crate::watch::cancelled_error("STEP import"))?;
        self.warnings.extend(report.issues.iter().skip(self.report.issues.len()).map(|i| i.detail.clone()));
        self.report = report;
        Ok(self)
    }
}

/// What an import warning is about, so a window can word a summary of them (the warning's
/// text is the detail).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IssueKind {
    /// The part could not be read from the file: it is not in the design.
    NotImported,
    /// The kernel refuses the part's B-rep, its faces' too: it is not in the design, and the
    /// warning gives the kernel's reason.
    Refused,
    /// No solid could be made of the part: it came in as surfaces of its faces.
    ImportedAsSurfaces,
    /// A face of the part could not be read or made, and is left out.
    FaceLeftOut,
    /// The part's shell is not closed: it came in as an open body.
    OpenBody,
    /// Faces of the part could not be meshed and are not shown.
    FacesNotShown,
    /// The kernel's check of the part faults it: modelling operations on it
    /// fail until it is repaired.
    NeedsRepair,
    /// Something was repaired on the way (edges split at a pole, faces turned, gaps covered).
    Repaired,
    /// The file's length unit is one the reader does not know: its sizes were taken as millimetres.
    /// In an assembly of several files, [`ImportIssue::part`] names the part's file.
    UnitAssumed,
    /// The same of an assembly file ([`ImportIssue::part`]) whose parts are files of their own: the
    /// places it puts them in were taken as millimetres, and their sizes do not depend on it.
    PositionUnitAssumed,
    /// The file as a whole: its assembly structure, its limits, its entity ids.
    File,
}

/// One import warning: what it is about and the part it concerns.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ImportIssue {
    pub kind: IssueKind,
    /// The STEP item of the part (`None`: the file as a whole).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item: Option<u64>,
    /// The part's name in the file (empty: it has none), or the name of the file the issue is about
    /// when the import is made of several.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub part: String,
    /// For each place the file puts the part, the product names from the root to the product
    /// that holds it, as [`ImportedBody::path`]: where a part that was not imported would have
    /// been (empty: the file as a whole, or a solid outside any product).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub paths: Vec<Vec<String>>,
    /// Faces it concerns: one for a face left out, the count for faces not shown, else 0.
    #[serde(default)]
    pub faces: usize,
    /// How many times it came (a part not imported says so at each of its instances).
    pub times: usize,
    /// The warning as [`StepImport::warnings`] words it.
    pub detail: String,
}

/// What an import made of the file's parts, and its warnings by kind and part.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ImportReport {
    /// Parts (distinct solid items) the file places.
    pub parts: usize,
    /// Parts that came in as closed solids.
    pub solids: usize,
    /// In the order of [`StepImport::warnings`].
    pub issues: Vec<ImportIssue>,
    /// The file has one root product (the import's own component): the first name of every
    /// [`ImportIssue::paths`] entry is that root. Otherwise each root is a product below it.
    #[serde(default)]
    pub single_root: bool,
    /// Edges the import's stitch cut where another face's vertex lay on them (closing the
    /// file's gaps), each counted once.
    #[serde(default)]
    pub split_edges: usize,
    /// The check of the parts, which may still be running after the import
    /// ([`step_import_shared`]): what it finds follows `issues` ([`Self::current`]). Not saved:
    /// a saved report holds what the checks found in `issues` ([`Self::settled`]).
    #[serde(skip)]
    pub checks: ImportChecks,
}

impl ImportReport {
    /// The report with what the checks have found so far: all of it once they have ended, none
    /// of it while they run (so it never shows a part list that depends on which thread was
    /// first).
    pub fn current(&self) -> std::borrow::Cow<'_, ImportReport> {
        match self.checks.issues() {
            Some(found) if !found.is_empty() => std::borrow::Cow::Owned(self.with_checks(&found)),
            _ => std::borrow::Cow::Borrowed(self),
        }
    }

    /// The report once the checks have ended (waiting for them), their issues after the import's
    /// own, with no checks left to run. `None` when a token stopped a check.
    pub fn settled(&self) -> Option<ImportReport> {
        self.checks.wait().map(|found| self.with_checks(&found))
    }

    /// The checks are still running.
    pub fn checking(&self) -> bool {
        self.checks.is_running()
    }

    fn with_checks(&self, found: &[ImportIssue]) -> ImportReport {
        let mut issues = self.issues.clone();
        issues.extend(found.iter().cloned());
        ImportReport {
            parts: self.parts,
            solids: self.solids,
            issues,
            single_root: self.single_root,
            split_edges: self.split_edges,
            checks: ImportChecks::default(),
        }
    }
}

/// A placement: a column-major 4×4 matrix (columns 0–2 the images of x, y and z, column 3 the
/// translation), millimetres.
type M4 = [[f64; 4]; 4];

/// Whether the file declares `item` a surface: a surface model read as its open shells (a model
/// with closed shells beside open ones is read as one item per shell, and its open part is the
/// model item), an open shell, or a face on its own. Such an item is open by definition, so its
/// open body is no defect. A solid, a closed shell, and a model of closed shells only are
/// declared closed, and an open body made of one is.
fn declared_open(ex: &Exchange, item: u64) -> bool {
    let open_shell = |id: u64| ex.get(id).is_some_and(|e| matches!(e.name(), "OPEN_SHELL" | "ORIENTED_OPEN_SHELL"));
    let Some(e) = ex.get(item) else { return false };
    match e.name() {
        "SHELL_BASED_SURFACE_MODEL" => {
            e.params().get(1).and_then(Param::as_list).is_some_and(|shells| shells.iter().filter_map(Param::as_ref_id).any(open_shell))
        }
        "OPEN_SHELL" | "ORIENTED_OPEN_SHELL" | "ADVANCED_FACE" | "FACE_SURFACE" | "FACE" | "ORIENTED_FACE" => true,
        _ => false,
    }
}

/// The product definitions that no top-level product reaches through the assembly usages (their
/// parent is missing, or they and their parents are components of one another), in id order, and
/// whether some of them are components of one another in a loop.
fn products_no_root_reaches(ex: &Exchange, layers: &HashSet<u64>) -> (Vec<u64>, bool) {
    let definitions: Vec<u64> = {
        let mut ids: Vec<u64> = ex.instances().filter(|(id, e)| e.name() == "PRODUCT_DEFINITION" && !layers.contains(id)).map(|(id, _)| id).collect();
        ids.sort_unstable();
        ids
    };
    let mut children: HashMap<u64, Vec<u64>> = HashMap::new();
    let mut used: HashSet<u64> = HashSet::new();
    for (_, e) in ex.instances().filter(|(_, e)| e.name() == "NEXT_ASSEMBLY_USAGE_OCCURRENCE") {
        let at = |k: usize| e.params().get(k).and_then(Param::as_ref_id);
        if let Some(child) = at(4) {
            used.insert(child);
            if let Some(parent) = at(3) {
                children.entry(parent).or_default().push(child);
            }
        }
    }
    let mut todo: Vec<u64> = definitions.iter().copied().filter(|d| !used.contains(d)).collect();
    let mut reached: HashSet<u64> = todo.iter().copied().collect();
    while let Some(pd) = todo.pop() {
        todo.extend(children.get(&pd).into_iter().flatten().copied().filter(|c| reached.insert(*c)));
    }
    let left: Vec<u64> = definitions.into_iter().filter(|d| !reached.contains(d)).collect();
    // Peel the definitions with no component left among them: whatever cannot be peeled lies in
    // or over a loop.
    let mut open: HashMap<u64, usize> = left.iter().map(|&pd| (pd, 0)).collect();
    let mut parents: HashMap<u64, Vec<u64>> = HashMap::new();
    for &pd in &left {
        for child in children.get(&pd).into_iter().flatten().filter(|c| left.binary_search(c).is_ok()) {
            *open.entry(pd).or_default() += 1;
            parents.entry(*child).or_default().push(pd);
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
    let looping = peeled < left.len();
    (left, looping)
}

/// The name of the product a product definition is of: its formation's product's name.
fn product_name(ex: &Exchange, definition: u64) -> String {
    let next = |id: u64| ex.get(id).and_then(|e| e.params().get(2)).and_then(Param::as_ref_id);
    let product = next(definition).and_then(next).and_then(|p| ex.get(p));
    let text = |k: usize| product.and_then(|p| p.params().get(k)).and_then(Param::as_str).map(str::trim).filter(|s| !s.is_empty());
    text(1).or_else(|| text(0)).unwrap_or("Import").to_string()
}

/// Whether SolidCraft wrote the file (#35269): its FILE_NAME preprocessor version is ours, or it
/// is an IGES file of ours restated ([`crate::iges_in`]), whose own system is the originating one.
fn own_file(ex: &Exchange) -> bool {
    ex.header.file_name().is_some_and(|f| match f.preprocessor_version.trim() {
        crate::step_out::PREPROCESSOR => true,
        crate::iges_in::PREPROCESSOR => f.originating_system.trim() == crate::step_out::PREPROCESSOR,
        _ => false,
    })
}

/// Whether `item` is a closed surface of a file SolidCraft wrote ([`own_file`]): a
/// `SHELL_BASED_SURFACE_MODEL` of closed shells only. In another system's file such a model stays
/// the solid it encloses.
fn own_closed_surface(ex: &Exchange, item: u64) -> bool {
    let closed_shell = |id: u64| ex.get(id).is_some_and(|e| e.name() == "CLOSED_SHELL");
    own_file(ex)
        && ex.get(item).filter(|e| e.name() == "SHELL_BASED_SURFACE_MODEL").is_some_and(|e| {
            e.params().get(1).and_then(Param::as_list).is_some_and(|s| !s.is_empty() && s.iter().all(|p| p.as_ref_id().is_some_and(closed_shell)))
        })
}

/// The shell of `item` that lists no face: a solid's (its second parameter), or the item itself.
fn empty_shell(ex: &Exchange, item: u64) -> u64 {
    ex.get(item).filter(|e| e.name() == "MANIFOLD_SOLID_BREP").and_then(|e| e.params().get(1).and_then(Param::as_ref_id)).unwrap_or(item)
}

/// Deepest assembly nesting followed.
pub const MAX_ASSEMBLY_DEPTH: usize = 32;
/// Most body instances in one import.
pub const MAX_BODIES: usize = 10_000;
/// Most product occurrences visited.
pub const MAX_VISITS: usize = 100_000;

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

/// The class of placements under which a part is checked once ([`checks`]): every rigid motion
/// is one class (`None`), any other placement (a transformation operator's scale, shear or
/// mirror) its own, by the matrix's exact bits. A rigid motion moves every point of the part and
/// keeps every accuracy, so the check of the part at one is its check at any; any other
/// placement maps the accuracies too, so the check can differ: such a placement is checked as it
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

/// A warning kept by [`Reading::note`]: what it is about and how often it came.
struct Noted {
    kind: IssueKind,
    item: Option<u64>,
    faces: usize,
    times: usize,
}

/// The matrix of an affine map: its axes' images and its translation.
fn matrix_of(a: &scx_num::math::Affine) -> M4 {
    let (x, y, z, t) = (a.x_axis(), a.y_axis(), a.z_axis(), a.translation_part());
    [[x.x, x.y, x.z, 0.0], [y.x, y.y, y.z, 0.0], [z.x, z.y, z.z, 0.0], [t.x, t.y, t.z, 1.0]]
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
    if face_origin.is_empty() {
        return body;
    }
    let identities =
        face_origin.iter().map(|face| Some(crate::FaceSource::Imported { item, face: *face, payload_sha256: None, producer: None })).collect();
    body.with_face_sources(Some(std::sync::Arc::new(identities)))
}

/// Whether the file's solid `b` has no face, read or left out.
fn no_faces(b: &scx_step::Built) -> bool {
    b.faces.is_empty() && b.body.faces().next().is_none() && b.surfaces.as_ref().is_none_or(|s| s.left_out.is_empty())
}

/// One body slot of the file: a placed use of a body (or a body no product places), in the
/// order a selection counts them.
struct Slot {
    /// The body or tessellated item.
    item: u64,
    /// The product instance it is a body of (`None`: outside every product).
    instance: Option<usize>,
    /// Where it goes.
    m: M4,
    /// The shapes it is of, in a file that names alternatives ([`shapes::Shapes`]): each the part and the
    /// representation the file gives the shape by, its own part's first.
    shapes: Vec<(usize, u64)>,
}

/// The physical materials a file states ([`scx_step::material::read`]).
#[derive(Default)]
struct Materials {
    /// Product definition → the part's material.
    parts: HashMap<u64, FileMaterial>,
    /// (Product definition, item) → the material a shape aspect of that part states for the item:
    /// it wins over the part's, where that part holds the item.
    aspects: HashMap<(u64, u64), FileMaterial>,
}

impl Materials {
    fn read(ex: &Exchange) -> Materials {
        use scx_step::material::Target;
        let mut out = Materials::default();
        for s in scx_step::material::read(ex) {
            let material = FileMaterial { name: s.name, density: s.density };
            match s.target {
                Target::Definition(pd) => {
                    out.parts.entry(pd).or_insert(material);
                }
                Target::Items { definition: Some(pd), items } => {
                    for item in items {
                        out.aspects.entry((pd, item)).or_insert_with(|| material.clone());
                    }
                }
                Target::Items { definition: None, .. } => {}
            }
        }
        out
    }

    /// A shape aspect's material for a surface model is that of each body the model is read as.
    fn pass_on(&mut self, pieces: &HashMap<u64, Vec<u64>>) {
        let of_models: Vec<((u64, u64), FileMaterial)> =
            self.aspects.iter().filter(|((_, item), _)| pieces.contains_key(item)).map(|(k, m)| (*k, m.clone())).collect();
        for ((pd, model), material) in of_models {
            for item in pieces.get(&model).into_iter().flatten() {
                self.aspects.entry((pd, *item)).or_insert_with(|| material.clone());
            }
        }
    }

    /// The material of `item` where part `pd` holds it: a solid two parts share comes in with
    /// each part's own.
    fn of(&self, pd: u64, item: u64) -> Option<FileMaterial> {
        self.aspects.get(&(pd, item)).or_else(|| self.parts.get(&pd)).cloned()
    }
}

/// What a STEP read's refusal tells the user. A file whose topology no representation lists is
/// read in its one geometric context (PF3017); where that context names no unit the read refuses
/// (`UnlistedNoUnits`), worded for the user rather than for a caller of scx.
fn step_error_message(e: &scx_step::StepError) -> String {
    match e {
        scx_step::StepError::UnlistedNoUnits { context, missing } => format!(
            "the file lists its shapes in no representation, and their geometry context #{context} names no {}, so its size cannot be read",
            missing.describe()
        ),
        other => other.one_line().to_string(),
    }
}

/// The looks of the items a file styles on their outside, where it styles any surface's inside
/// apart (`SURFACE_STYLE_USAGE`'s `.NEGATIVE.`), read as if it gave no inside; `None` where it
/// styles none apart. A body shows its outside, so an item takes this look before the one scx
/// gives it, the first of either side (#38496).
fn outside_styles(ex: &Exchange) -> Option<BTreeMap<u64, scx_step::presentation::Style>> {
    let inside = |e: &p21::Instance| e.name() == "SURFACE_STYLE_USAGE" && e.params().first().and_then(Param::as_enum) == Some("NEGATIVE");
    if !ex.instances().any(|(_, e)| inside(e)) {
        return None;
    }
    // Only what a look is read from.
    let looks = |e: &p21::Instance| e.records().iter().any(|r| r.name.contains("STYLE") || r.name.contains("COLOUR"));
    let kept = ex.instances().filter(|(_, e)| looks(e) && !inside(e)).map(|(id, e)| (id, e.clone())).collect();
    let styles = Exchange::new(ex.header.clone(), scx_p21::DataSection::new(None, kept).0);
    Some(scx_step::presentation::presentation(&styles).styles)
}

/// Whether the bodies read in each representation have an angle to read ([`angles::reads_angle`]).
fn angles_read(ex: &Exchange, bodies: &[scx_step::ImportedBody]) -> HashMap<Option<u64>, bool> {
    let mut items: HashMap<Option<u64>, Vec<u64>> = HashMap::new();
    for b in bodies {
        items.entry(b.representation).or_default().push(b.entity);
    }
    items.into_iter().map(|(r, items)| (r, angles::reads_angle(ex, &items, &mut HashSet::new()))).collect()
}

/// [`scx_step::import`] with its bodies built on up to `workers` threads, each body on a context
/// of its own ([`crate::scx::with_cx`]: the stop and work budget of the work over the caller's
/// thread), and the watch told as each body is done ("converting", done of total). scx builds
/// the bodies one after another in one call, which reads an assembly of a few thousand parts for
/// an hour with no word of progress; each body is built independently, so the result is the
/// same, in the read's order.
fn import_bodies(
    ex: &Exchange,
    opts: &scx_step::ReadOptions,
    read_as: StepReadAs,
    workers: usize,
) -> std::result::Result<Built, scx_step::StepError> {
    let mut read = scx_step::read(ex, opts)?;
    if !read_as.construction_left_out {
        // Bodies like the others then, in the one order of the file.
        let construction = std::mem::take(&mut read.construction);
        read.bodies.extend(construction);
        read.bodies.sort_by_key(|b| b.number);
    }
    let counter = crate::watch::Counter::new("converting", read.bodies.len());
    let made = crate::par::map_on_threads(&read.bodies, workers.max(1), |body| {
        // Once the work is stopped no further body is started (scx's own import does the same),
        // and none is reported done.
        if crate::watch::cancelled() || crate::stop::current().is_some_and(|s| s.is_stopped()) {
            return Err(scx_step::BuildError::Cancelled);
        }
        // On a worker thread: the span says which item of the file it builds (#22473).
        let _span = solidcraft_profile::span("import", "step.body").arg("item", format_args!("#{}", body.entity));
        let made = crate::scx::with_cx(|cx| scx_step::build_body(ex, body, opts, cx));
        counter.add();
        made
    });
    // From here on each body goes by its own item: scx gives the bodies of one surface model the
    // model's, and what is keyed by an item would keep one of them.
    let pieces = pieces(ex, &mut read.bodies);
    let mut built = Vec::new();
    let mut unbuilt = Vec::new();
    for (body, made) in read.bodies.iter().zip(made) {
        // `None`: the build panicked (caught by the thread's guard): not built.
        match made.unwrap_or(Err(scx_step::BuildError::Cancelled)) {
            Ok(mut b) => {
                b.entity = body.entity;
                read.report.raised.extend(b.raised.iter().copied());
                built.push(b);
            }
            Err(why) => unbuilt.push(scx_step::Unbuilt { entity: body.entity, why }),
        }
    }
    read.report.raised.sort_by_key(|r| r.entity);
    Ok(Built { read, built, unbuilt, pieces })
}

/// Give each body of a surface model read as several (its closed shells beside open ones, scx row
/// PF3095) an item of its own, as main's reader names them ([`shell_items`]), in the read's order.
/// Returns each such model's items.
fn pieces(ex: &Exchange, bodies: &mut [scx_step::ImportedBody]) -> HashMap<u64, Vec<u64>> {
    let mut of: HashMap<u64, Vec<usize>> = HashMap::new();
    for (i, b) in bodies.iter().enumerate() {
        of.entry(b.entity).or_default().push(i);
    }
    let mut out = HashMap::new();
    for (model, at) in of.into_iter().filter(|(_, at)| at.len() > 1) {
        let named = shell_items(ex, model);
        let mut items = Vec::with_capacity(at.len());
        for (k, i) in at.iter().enumerate() {
            let Some(b) = bodies.get_mut(*i) else { continue };
            // Main's name where the two readers part the model alike, else the piece's shell.
            let own = if named.len() == at.len() { named.get(k).copied() } else { b.shells.first().map(|s| s.entity) };
            b.entity = own.unwrap_or(model);
            items.push(b.entity);
        }
        out.insert(model, items);
    }
    out
}

/// The items of a surface model with both closed and open shells: each closed shell, then the open
/// ones, where a lone open shell goes by the model itself (which carries its name). Empty for an
/// item that is no surface model.
fn shell_items(ex: &Exchange, model: u64) -> Vec<u64> {
    let Some(e) = ex.get(model).filter(|e| e.name() == "SHELL_BASED_SURFACE_MODEL") else { return Vec::new() };
    let shells = e.params().get(1).and_then(Param::as_list).unwrap_or_default().iter().filter_map(Param::as_ref_id);
    let (mut items, open): (Vec<u64>, Vec<u64>) =
        shells.partition(|s| ex.get(*s).is_some_and(|e| matches!(e.name(), "CLOSED_SHELL" | "ORIENTED_CLOSED_SHELL")));
    if open.len() == 1 {
        items.push(model);
    } else {
        items.extend(open);
    }
    items
}

/// What [`scx_step::Import`] holds (whose fields we can read but not make): the read, the bodies
/// built and the bodies not built, each in the read's order.
struct Built {
    read: scx_step::Imported,
    built: Vec<scx_step::Built>,
    unbuilt: Vec<scx_step::Unbuilt>,
    /// The items of each surface model read as several bodies ([`pieces`]).
    pieces: HashMap<u64, Vec<u64>>,
}

/// The file read: the exchange and scx's import of it, with its looks.
struct Reading {
    ex: Arc<Exchange>,
    /// What the parse passed over.
    parse_warnings: Vec<scx_p21::Warning>,
    imp: Option<Built>,
    /// The tessellated items, by item.
    meshes: BTreeMap<u64, std::result::Result<Body, String>>,
    colors: HashMap<u64, [f32; 3]>,
    color_names: HashMap<u64, String>,
    opacity: HashMap<u64, f32>,
    layers: HashMap<u64, String>,
    invisible: HashSet<u64>,
    /// The warnings by their words, each with how often.
    warnings: BTreeMap<String, Noted>,
    /// What it reads as a version before this one did ([`StepReadAs`]).
    read_as: StepReadAs,
    /// The shapes a design holds, where a new import chooses others.
    kept: Option<shapes::Kept>,
}

impl Reading {
    fn new(text: &str, read_as: StepReadAs) -> Result<Reading> {
        let parsed = solidcraft_profile::scope("import", "step.parse", || p21::parse(text));
        let parsed = match parsed {
            Ok(p) => p,
            Err(_) if crate::watch::cancelled() => return Err(crate::watch::cancelled_error("STEP import")),
            Err(e) => return Err(KernelError::Invalid(e)),
        };
        let mut ex = parsed.exchange;
        if !read_as.main_shapes_only {
            read_as::forget_layers_and_alternatives(&mut ex);
        }
        let ex = Arc::new(ex);
        let pres = scx_step::presentation::presentation(&ex);
        let outside = outside_styles(&ex);
        let (mut colors, mut color_names, mut opacity) = (HashMap::new(), HashMap::new(), HashMap::new());
        let unit = |x: f64| if x.is_finite() { x.clamp(0.0, 1.0) as f32 } else { 1.0 };
        for (item, style) in &pres.styles {
            // The outside's style whole, its opacity too, where the file styles the two sides apart.
            let style = outside.as_ref().and_then(|o| o.get(item)).unwrap_or(style);
            colors.insert(*item, style.colour.map(unit));
            if let Some(name) = style.name.as_deref().and_then(crate::body::colour_name) {
                color_names.insert(*item, name);
            }
            if let Some(o) = style.opacity {
                opacity.insert(*item, unit(o));
            }
        }
        let mut layers = HashMap::new();
        for layer in &pres.layers {
            let name = layer.name.trim();
            if name.is_empty() {
                continue;
            }
            for item in &layer.items {
                layers.entry(*item).or_insert_with(|| name.to_string());
            }
        }
        Ok(Reading {
            ex,
            parse_warnings: parsed.warnings,
            imp: None,
            meshes: BTreeMap::new(),
            colors,
            color_names,
            opacity,
            layers,
            invisible: pres.invisible.into_iter().collect(),
            warnings: BTreeMap::new(),
            read_as,
            kept: None,
        })
    }

    /// The read options: millimetres and radians where a context names none, gaps closed, each
    /// gap proved to the file's own stated accuracy (`ProvedTo::Source`: what the file's
    /// uncertainty already covers is not searched tighter, as solidcore read a file to its
    /// uncertainty), a solid no B-rep can be made of kept as surfaces of the faces that can (as
    /// solidcore imported it), and the import's check healing a part it faults when `heal`.
    fn options(heal: bool) -> scx_step::ReadOptions {
        let opts = scx_step::ReadOptions::default()
            .assuming_units(scx_p21::units::Units::default())
            .closing_gaps()
            .keeping_refused_as_surfaces()
            .proving_to(scx_step::ProvedTo::Source);
        if heal { opts.healing() } else { opts }
    }

    /// Build every body of the file with scx on up to `workers` threads, and read its
    /// tessellated items.
    fn build(&mut self, heal: bool, workers: usize) -> Result<()> {
        let _span = solidcraft_profile::span("import", "step.convert");
        let mut opts = Self::options(heal);
        // scx reads a surface model of closed shells as the solid it encloses unless told that
        // the file's writer means the surface (PF7473): a solid of ours is written as one.
        if self.read_as.closed_surface_models && own_file(&self.ex) {
            opts = opts.reading_closed_models(scx_step::ClosedModels::Surfaces);
        }
        let ex = self.ex.clone();
        let imp = import_bodies(&ex, &opts, self.read_as, workers);
        // Stopped: the bodies stopped part way or never started are the import cancelled.
        if crate::watch::cancelled() || crate::stop::current().is_some_and(|s| s.is_stopped()) {
            return Err(crate::watch::cancelled_error("STEP import"));
        }
        let imp = imp.map_err(|e| KernelError::Invalid(format!("STEP import: {}", step_error_message(&e))))?;
        let doc = scx_brep::Document::default();
        for t in scx_step::tessellated::tessellated(&ex, &opts, &doc) {
            let made = t.mesh.map_err(|e| e.to_string()).and_then(|mesh| {
                let positions: Vec<solidcraft_values::Vec3> = mesh.positions().iter().map(|p| solidcraft_values::Vec3::new(p.x, p.y, p.z)).collect();
                let triangles: Vec<[u32; 3]> = mesh
                    .triangles()
                    .iter()
                    .map(|t| t.map(|v| u32::try_from(v.index()).map_err(|_| "too many tessellated vertices".to_string())))
                    .map(|[a, b, c]| Ok([a?, b?, c?]))
                    .collect::<std::result::Result<_, String>>()?;
                crate::mesh_body(&positions, &triangles).map_err(|e| e.to_string())
            });
            self.meshes.insert(t.entity, made);
        }
        for (model, items) in &imp.pieces {
            self.pass_looks_on(*model, items);
        }
        self.imp = Some(imp);
        Ok(())
    }

    /// Give `items`, the bodies surface model `model` is read as, the looks the file gives the
    /// model (its colour with its name, opacity, layer, and whether it is hidden), where an item
    /// has none of its own.
    fn pass_looks_on(&mut self, model: u64, items: &[u64]) {
        for item in items.iter().copied().filter(|i| *i != model) {
            if let Some(c) = self.colors.get(&model).copied()
                && !self.colors.contains_key(&item)
            {
                self.colors.insert(item, c);
                if let Some(name) = self.color_names.get(&model).cloned() {
                    self.color_names.insert(item, name);
                }
            }
            if let Some(o) = self.opacity.get(&model).copied() {
                self.opacity.entry(item).or_insert(o);
            }
            if let Some(layer) = self.layers.get(&model).cloned() {
                self.layers.entry(item).or_insert(layer);
            }
            if self.invisible.contains(&model) {
                self.invisible.insert(item);
            }
        }
    }

    fn note(&mut self, kind: IssueKind, item: Option<u64>, faces: usize, detail: String) {
        self.warnings.entry(detail).or_insert(Noted { kind, item, faces, times: 0 }).times += 1;
    }

    /// The name the file gives entity `id` (its first parameter), trimmed.
    fn own_name(&self, id: u64) -> String {
        self.ex.get(id).and_then(|e| e.params().first()).and_then(Param::as_str).unwrap_or("").trim().to_string()
    }

    /// How warnings name item `id`.
    fn label(&self, id: u64) -> String {
        match self.own_name(id) {
            n if n.is_empty() => format!("item #{id}"),
            n => format!("solid '{n}'"),
        }
    }

    /// How a warning that item `id` was not imported names it: [`Self::label`], and the part
    /// (`product`, the product that holds it) when the file names one other than the solid's own
    /// name. Writers name most solids `Body1`, so the solid's name alone does not say which part
    /// is missing, and two parts whose solids are refused alike would read as one.
    fn refused_label(&self, id: u64, product: Option<&str>) -> String {
        let label = self.label(id);
        match product.map(str::trim) {
            Some(p) if !p.is_empty() && p != self.own_name(id) => format!("{label} of part '{p}'"),
            _ => label,
        }
    }

    /// The import, every body placed, selecting the slot `body_index` when given, with the check
    /// of its parts started on up to `check` threads (under `over` too, when given:
    /// [`ImportReport::checks`]); no check when `check` is `None`.
    fn finish(mut self, body_index: Option<usize>, check: Option<usize>, over: Option<crate::stop::Stop>) -> Result<StepImport> {
        let _span = solidcraft_profile::span("import", "step.finish");
        let Some(imp) = self.imp.take() else { return Err(KernelError::Failed("STEP import: the file was not read".into())) };
        let products = &imp.read.products;
        let built: HashMap<u64, &scx_step::Built> = imp.built.iter().map(|b| (b.entity, b)).collect();
        let mut why_not: HashMap<u64, String> = HashMap::new();
        for u in &imp.unbuilt {
            why_not.insert(u.entity, build_error(&u.why));
        }
        for s in &imp.read.skipped {
            let why = match &s.why {
                scx_step::SkipReason::BodyKind(kind) => format!("{kind} bodies are not read"),
                scx_step::SkipReason::Malformed(e) => e.one_line().to_string(),
                other => format!("{other:?}"),
            };
            why_not.insert(s.entity, why);
        }
        // Each instance's place in the world; an unplaced one at the world's origin, said once.
        let mut world: Vec<M4> = Vec::with_capacity(products.instances.len());
        for (i, inst) in products.instances.iter().enumerate() {
            match inst.world.placed() {
                Some(a) => world.push(matrix_of(a)),
                None => {
                    world.push(IDENTITY);
                    let name = products.parts.get(inst.part).map(|p| p.name.clone()).unwrap_or_default();
                    self.note(
                        IssueKind::File,
                        None,
                        0,
                        format!("product '{name}' (instance {}): its placement is not known; placed at the origin", i + 1),
                    );
                }
            }
        }
        // The slots: each placed body in the tree's order, then the tessellated items and the
        // bodies no product places.
        let mut slots: Vec<Slot> = Vec::new();
        let mut placed_items: HashSet<u64> = HashSet::new();
        let mut rep_instance: HashMap<u64, (usize, M4)> = HashMap::new();
        // A root part that is only the template mapped items of another part copy is not a part
        // of its own: each of its bodies is also reached in another part through more mapped
        // items, the ones it is reached through here among them (the copies place what it
        // holds).
        let listed = read_as::listed_as(self.read_as, products);
        let bodies_of = |i: usize| listed.iter().filter(move |p| p.instance == i);
        let template = |i: usize| {
            products.instances.get(i).is_some_and(|inst| inst.parent.is_none())
                && !products.instances.iter().any(|c| c.parent == Some(i))
                && bodies_of(i).next().is_some()
                && bodies_of(i).all(|p| {
                    listed
                        .iter()
                        .any(|q| q.instance != i && q.body == p.body && q.mapped_by.len() > p.mapped_by.len() && q.mapped_by.ends_with(&p.mapped_by))
                })
        };
        let mut seen_placements: HashSet<(usize, u64, [[u64; 4]; 4])> = HashSet::new();
        for p in read_as::placed_as(self.read_as, products) {
            if template(p.instance) {
                continue;
            }
            let m = match p.world.placed() {
                Some(a) => {
                    let m = matrix_of(a);
                    // One body placed twice at the same place in one part (two mapped items
                    // alike) is one body there.
                    if !seen_placements.insert((p.instance, p.body, m.map(|c| c.map(f64::to_bits)))) {
                        continue;
                    }
                    m
                }
                None => {
                    // Said once for the instance when the instance itself is not placed.
                    if products.instances.get(p.instance).is_some_and(|inst| inst.world.placed().is_some()) {
                        let label = self.label(p.body);
                        let through = p.mapped_by.iter().map(|m| format!("#{m}")).collect::<Vec<_>>().join(", ");
                        let via = if through.is_empty() { String::new() } else { format!(" through mapped item {through}") };
                        self.note(IssueKind::File, Some(p.body), 0, format!("{label}{via}: its placement is not known; placed at the origin"));
                    }
                    IDENTITY
                }
            };
            rep_instance.entry(p.representation).or_insert((p.instance, m));
            // A surface model read as several bodies places each of them.
            let one = [p.body];
            for item in imp.pieces.get(&p.body).map_or(&one[..], Vec::as_slice).iter().copied() {
                placed_items.insert(item);
                slots.push(Slot { item, instance: Some(p.instance), m, shapes: Vec::new() });
            }
        }
        // The bodies and meshes that only an alternative shape of a part has: no bodies of the
        // import. (A read as an earlier version's finds none marked.)
        let mut alternatives: HashSet<u64> = HashSet::new();
        for p in &products.alternatives {
            let one = [p.body];
            alternatives.extend(imp.pieces.get(&p.body).map_or(&one[..], Vec::as_slice).iter().filter(|i| !placed_items.contains(*i)));
        }
        let of_alternative = |shape: usize| products.shapes.get(shape).is_some_and(|s| s.alternative);
        let main_meshes: HashSet<u64> = products.meshes.iter().filter(|m| !of_alternative(m.shape)).map(|m| m.mesh).collect();
        alternatives.extend(products.meshes.iter().filter(|m| of_alternative(m.shape) && !main_meshes.contains(&m.mesh)).map(|m| m.mesh));
        let mut tess_reps: Vec<(u64, u64)> = scx_step::tessellated::tessellated(&self.ex, &Self::options(false), &scx_brep::Document::default())
            .iter()
            // Nor is the mesh of a composite part's layer a body.
            .filter(|t| t.of.is_none())
            .map(|t| (t.entity, t.representation))
            .collect();
        let own_meshes: HashSet<u64> = tess_reps.iter().map(|(item, _)| *item).collect();
        tess_reps.retain(|(item, _)| !alternatives.contains(item));
        // A tessellated representation no placed body shares is a part's shape of its own: it
        // goes at each instance of the part whose definition gives it that representation.
        let rep_definitions: HashMap<u64, Vec<u64>> = if tess_reps.iter().any(|(_, rep)| !rep_instance.contains_key(rep)) {
            let mut out: HashMap<u64, Vec<u64>> = HashMap::new();
            if let Ok(ps) = scx_p21::product::read_assuming(&self.ex, Some(scx_p21::units::Units::default())) {
                for d in &ps.definitions {
                    for r in d.shapes.iter().filter_map(|r| ps.representations.get(*r)) {
                        out.entry(r.entity).or_default().push(d.entity);
                    }
                }
            }
            out
        } else {
            HashMap::new()
        };
        // A body of the file's unlisted topology (no representation lists it, PF3017) has no
        // representation to take a layer from: only its own.
        let mut rep_of: HashMap<u64, u64> = imp.read.bodies.iter().filter_map(|b| Some((b.entity, b.representation?))).collect();
        rep_of.extend(tess_reps.iter().copied());
        for (item, rep) in tess_reps {
            if !placed_items.insert(item) {
                continue;
            }
            if let Some(&(instance, m)) = rep_instance.get(&rep) {
                slots.push(Slot { item, instance: Some(instance), m, shapes: Vec::new() });
                continue;
            }
            let definitions = rep_definitions.get(&rep).map(Vec::as_slice).unwrap_or_default();
            let mut placed = false;
            for (i, inst) in products.instances.iter().enumerate() {
                if products.parts.get(inst.part).is_some_and(|p| definitions.contains(&p.definition)) {
                    let m = world.get(i).copied().unwrap_or(IDENTITY);
                    slots.push(Slot { item, instance: Some(i), m, shapes: Vec::new() });
                    placed = true;
                }
            }
            if !placed {
                slots.push(Slot { item, instance: None, m: IDENTITY, shapes: Vec::new() });
            }
        }
        for b in &imp.read.bodies {
            if !alternatives.contains(&b.entity) && placed_items.insert(b.entity) {
                slots.push(Slot { item: b.entity, instance: None, m: IDENTITY, shapes: Vec::new() });
            }
        }
        for s in &imp.read.skipped {
            if !alternatives.contains(&s.entity) && placed_items.insert(s.entity) {
                slots.push(Slot { item: s.entity, instance: None, m: IDENTITY, shapes: Vec::new() });
            }
        }
        // The shape each part comes in with, where the file gives several.
        let of_shapes =
            if self.read_as.main_shapes_only { shapes::Shapes::read(products, &imp.pieces, |item| own_meshes.contains(&item)) } else { None };
        if let Some(of) = &of_shapes {
            let gives = |item: u64| match self.meshes.get(&item) {
                Some(mesh) => mesh.is_ok(),
                None => built.get(&item).is_some_and(|b| !no_faces(b)),
            };
            slots = of.choose(slots, template, gives, self.kept.as_ref());
            // What the shapes left out show is no body, whichever they are.
            let shown: HashSet<u64> = slots.iter().map(|s| s.item).collect();
            alternatives.retain(|item| !shown.contains(item));
            alternatives.extend(of.items().filter(|item| !shown.contains(item)));
        } else if let Some(kept) = self.kept.as_ref().filter(|k| k.leaves_out()) {
            let name = |i: usize| products.instances.get(i).and_then(|inst| products.parts.get(inst.part)).map(part_name);
            slots.retain(|s| !s.instance.and_then(name).is_some_and(|name| kept.is_out(&name, s.item)));
        }
        let source_single_root =
            products.instances.iter().filter(|i| i.parent.is_none()).count() + usize::from(slots.iter().any(|s| s.instance.is_none())) == 1;
        if let Some(index) = body_index {
            let count = slots.len();
            let Some(selected) = slots.into_iter().nth(index) else {
                return Err(KernelError::Invalid(format!("STEP body_index {index} is out of range: the file has {count} body slots")));
            };
            slots = vec![selected];
        }
        // How many slots use each item (one placed more than once shares its display).
        let mut uses: HashMap<u64, usize> = HashMap::new();
        for s in &slots {
            *uses.entry(s.item).or_default() += 1;
        }
        // The product names from the root to each instance, and each instance's occurrence name.
        let path_of = |mut i: usize| -> Vec<String> {
            let mut names = Vec::new();
            let mut guard = 0;
            while let Some(inst) = products.instances.get(i) {
                names.push(products.parts.get(inst.part).map(part_name).unwrap_or_default());
                guard += 1;
                match inst.parent {
                    Some(p) if guard <= MAX_ASSEMBLY_DEPTH * 4 => i = p,
                    _ => break,
                }
            }
            names.reverse();
            names
        };
        let mut materials = Materials::read(&self.ex);
        materials.pass_on(&imp.pieces);
        let mut bodies: Vec<ImportedBody> = Vec::new();
        // Where each slot's body went, or why it did not.
        let mut made: Vec<Option<usize>> = Vec::with_capacity(slots.len());
        let mut parts: Vec<(u64, Arc<part::Part>)> = Vec::new();
        let mut shown: HashMap<u64, (Arc<crate::body::SharedDisplay>, M4)> = HashMap::new();
        let mut reported: HashSet<u64> = HashSet::new();
        // The check of each part, once per class of its placements ([`check_class`]).
        let mut jobs: Vec<checks::Job> = Vec::new();
        let mut job_of: HashMap<(u64, Option<[u64; 16]>), usize> = HashMap::new();
        // Each slot's part, read once per item, in the slots' order (what cannot be read is noted
        // as it was met).
        let mut slot_parts: Vec<Option<Arc<part::Part>>> = Vec::with_capacity(slots.len());
        for slot in &slots {
            if crate::watch::cancelled() {
                return Err(crate::watch::cancelled_error("STEP import"));
            }
            let item = slot.item;
            let first = reported.insert(item);
            let part = match parts.iter().find(|(i, _)| *i == item) {
                Some((_, p)) => Ok(p.clone()),
                None => match self.part(item, &built, first) {
                    Ok(p) => {
                        let p = Arc::new(p);
                        parts.push((item, p.clone()));
                        Ok(p)
                    }
                    Err(e) => Err(e),
                },
            };
            match part {
                Ok(p) => slot_parts.push(Some(p)),
                Err(why) => {
                    let why = why_not.get(&item).cloned().unwrap_or(why);
                    let product = slot.instance.map(path_of).and_then(|p| p.last().cloned());
                    let label = if self.meshes.contains_key(&item) {
                        format!("product '{}', tessellated item #{item}", product.as_deref().unwrap_or("Import"))
                    } else {
                        self.refused_label(item, product.as_deref())
                    };
                    self.note(IssueKind::NotImported, Some(item), 0, format!("{label}: not imported: {why}"));
                    slot_parts.push(None);
                }
            }
        }
        // Each slot's part placed: independent of every other slot, so on the import's threads,
        // each told to the watch as done ("placing", one count a slot).
        let placing = crate::watch::Counter::new("placing", slots.len());
        let to_place: Vec<(&Slot, Option<&Arc<part::Part>>)> = slots.iter().zip(slot_parts.iter().map(Option::as_ref)).collect();
        let placed: Vec<Option<Result<Body>>> = crate::par::map_on_threads(&to_place, part::workers(), |(slot, part)| {
            let placed = match part {
                Some(_) if crate::watch::cancelled() => None,
                Some(p) => Some(part::placed(&p.body, &slot.m)),
                None => None,
            };
            placing.add();
            placed
        })
        .into_iter()
        .map(Option::flatten)
        .collect();
        drop(to_place);
        if crate::watch::cancelled() {
            return Err(crate::watch::cancelled_error("STEP import"));
        }
        for ((slot, part), placed) in slots.iter().zip(slot_parts).zip(placed) {
            let Some(part) = part else {
                made.push(None);
                continue;
            };
            let item = slot.item;
            let path = slot.instance.map(path_of).unwrap_or_default();
            let product = path.last().cloned().unwrap_or_else(|| "Import".to_string());
            let instance =
                slot.instance.and_then(|i| products.instances.get(i)).and_then(|i| i.by.as_ref()).and_then(|u| occurrence_name(&u.name, &u.id));
            let body = match placed {
                Some(Ok(b)) => b,
                Some(Err(e)) => {
                    let label = self.refused_label(item, path.last().map(String::as_str));
                    self.note(IssueKind::Refused, Some(item), 0, format!("{label}: not imported: {e}"));
                    made.push(None);
                    continue;
                }
                // The placing stopped part way through a panic (caught by its thread's guard).
                None => {
                    let label = self.refused_label(item, path.last().map(String::as_str));
                    self.note(IssueKind::Refused, Some(item), 0, format!("{label}: not imported: its placement failed"));
                    made.push(None);
                    continue;
                }
            };
            let own = self.own_name(item);
            let name = if own.is_empty() { product.clone() } else { own };
            // A part the check faults cannot be modelled on: every operation that checks its
            // result (booleans, sweeps, blends) refuses it. The check is of the body placed, as
            // an operation takes it, at the first instance of each class of its placements; it
            // runs once the parts are read ([`checks`]), and its warning counts every instance of
            // the class. A part kept as surfaces is not checked: the import says what it is.
            if check.is_some() && part.refused.is_none() && !body.is_mesh() {
                let class = (item, check_class(&slot.m));
                match job_of.get(&class).and_then(|j| jobs.get_mut(*j)) {
                    Some(job) => job.times += 1,
                    None => {
                        let what = if class.1.is_some() {
                            format!("solid '{name}' as its placement scales, shears or mirrors it")
                        } else {
                            format!("solid '{name}'")
                        };
                        job_of.insert(class, jobs.len());
                        jobs.push(checks::Job { item, part: self.own_name(item), what, label: self.label(item), body: body.clone(), times: 1 });
                    }
                }
            }
            let common_face_name = self.ex.common_face_name(&part.face_origin).map(str::to_owned);
            let color = self.colors.get(&item).copied();
            let body = dress_with(&self.colors, &self.color_names, &self.opacity, body, item, &part.face_origin);
            // Every instance of a part placed more than once shows its first instance's mesh,
            // placed (the first one too: meshing its own would mesh the part twice).
            let body = match shown.get(&item) {
                Some((shared, first)) => body.with_display_of(shared.clone(), mat_mul(&slot.m, &placement_inverse(first))),
                None if uses.get(&item).is_some_and(|n| *n > 1) => {
                    let shared = Arc::new(crate::body::SharedDisplay::new(body.clone()));
                    shown.insert(item, (shared.clone(), slot.m));
                    body.with_display_of(shared, IDENTITY)
                }
                None => body,
            };
            made.push(Some(bodies.len()));
            bodies.push(ImportedBody {
                source_item: item,
                face_origin: part.face_origin.clone(),
                face_numbers: None,
                name,
                common_face_name,
                body,
                color,
                path,
                instance,
                closed: part.closed,
                file_faces: part.file_faces,
                refused: part.refused.clone(),
                hidden: self.invisible.contains(&item),
                // On the layer that lists it, else the one that lists its representation.
                layer: self.layers.get(&item).or_else(|| rep_of.get(&item).and_then(|r| self.layers.get(r))).cloned(),
                material: slot
                    .instance
                    .and_then(|i| products.instances.get(i))
                    .and_then(|i| products.parts.get(i.part))
                    .and_then(|p| materials.of(p.definition, item)),
            });
        }
        // Each part's metadata (its product definition's fields and properties), and what
        // reading them left out.
        let properties = metadata::Properties::index(&self.ex);
        let mut said = properties.warnings.clone();
        let metas: Vec<StepMetadata> = products.parts.iter().map(|p| properties.metadata(&self.ex, p.definition, &mut |w| said.push(w))).collect();
        for w in said {
            self.note(IssueKind::File, None, 0, w);
        }
        // The tree: each instance a node, its bodies the slots of its own.
        let mut nodes: Vec<StepNode> = products
            .instances
            .iter()
            .enumerate()
            .map(|(i, inst)| {
                let parent = inst.parent.and_then(|p| world.get(p)).copied().unwrap_or(IDENTITY);
                let own = world.get(i).copied().unwrap_or(IDENTITY);
                StepNode {
                    name: products.parts.get(inst.part).map(part_name).unwrap_or_else(|| "Import".into()),
                    occurrence: inst.by.as_ref().and_then(|u| occurrence_name(&u.name, &u.id)),
                    transform: mat_mul(&placement_inverse(&parent), &own),
                    metadata: metas.get(inst.part).cloned().unwrap_or_default(),
                    bodies: Vec::new(),
                    items: Vec::new(),
                    left_out: Vec::new(),
                    children: Vec::new(),
                }
            })
            .collect();
        let mut loose = StepNode {
            name: "Import".into(),
            occurrence: None,
            transform: IDENTITY,
            metadata: StepMetadata::default(),
            bodies: Vec::new(),
            items: Vec::new(),
            left_out: Vec::new(),
            children: Vec::new(),
        };
        for (slot, made) in slots.iter().zip(&made) {
            let node = match slot.instance.and_then(|i| nodes.get_mut(i)) {
                Some(n) => n,
                None => &mut loose,
            };
            match made {
                Some(b) => {
                    node.bodies.push(if body_index.is_some() { 0 } else { *b });
                    node.items.push(slot.item);
                }
                None => {
                    let at = node.bodies.len() + node.left_out.len();
                    node.left_out.push(LeftOut { at, item: slot.item });
                }
            }
        }
        // Children into their parents, deepest first (a child always comes after its parent).
        let parents: Vec<Option<usize>> = products.instances.iter().map(|i| i.parent).collect();
        let mut slots_of: Vec<Option<StepNode>> = nodes.into_iter().map(Some).collect();
        for i in (0..slots_of.len()).rev() {
            let Some(parent) = parents.get(i).copied().flatten() else { continue };
            if parent >= i {
                continue;
            }
            if let Some(node) = slots_of.get_mut(i).and_then(Option::take)
                && let Some(Some(p)) = slots_of.get_mut(parent)
            {
                p.children.insert(0, node);
            }
        }
        let mut tree: Vec<StepNode> = slots_of.into_iter().zip(&parents).filter(|(_, p)| p.is_none()).filter_map(|(n, _)| n).collect();
        tree.push(loose);
        tree.retain_mut(prune);
        // What the file as a whole says.
        let duplicates: Vec<u64> =
            self.parse_warnings.iter().filter_map(|w| if let scx_p21::Warning::DuplicateId { id } = w { Some(*id) } else { None }).collect();
        if let Some(first) = duplicates.first() {
            self.note(
                IssueKind::File,
                None,
                0,
                format!("{} entity ids are defined twice (first #{first}); the first definitions were used", duplicates.len()),
            );
        }
        let mut not_reached = None;
        // Whether a body read in each representation has an angle to read, and the representations
        // whose angle unit is already said.
        let angles_read = angles_read(&self.ex, &imp.read.bodies);
        let mut angles_said: HashSet<Option<u64>> = HashSet::new();
        // The plies, cores and stock materials a laminate table places, said with the table.
        let mut layer_products: HashSet<u64> = HashSet::new();
        let scans = imp
            .read
            .meshes
            .iter()
            .filter(|m| matches!(m.kind, scx_step::tessellated::MeshKind::PointCloud | scx_step::tessellated::MeshKind::Scan))
            .count();
        for w in &imp.read.report.warnings {
            match w {
                scx_step::ImportWarning::NoBodies => {}
                // Scans alone are said below.
                scx_step::ImportWarning::OnlyMeshes { meshes } if *meshes == scans => {}
                // Where the file's meshes gave bodies of their own, it isn't without shape.
                scx_step::ImportWarning::OnlyMeshes { .. } if !bodies.is_empty() => {}
                // Of scx's list of meshes, which the import doesn't use: the ones it does come from
                // `tessellated`, all of them.
                scx_step::ImportWarning::MeshesLeftOut { .. } | scx_step::ImportWarning::FacesNotCompared { .. } => {}
                // What the file holds beside its bodies (dates, people, views, curves). Many files
                // from other systems hold some of it, so it is no fault to report.
                scx_step::ImportWarning::Unused { .. } | scx_step::ImportWarning::UnusedInAll { .. } => {}
                // The layers of composite parts, in the user's words.
                scx_step::ImportWarning::PliesNotParts { bodies: layers, definitions, .. } => {
                    layer_products.extend(definitions);
                    let said = format!(
                        "the file describes a laminate: its plies, cores and stock materials are layers of a part and are not imported as bodies ({} left out)",
                        count_of(layers.len())
                    );
                    self.note(IssueKind::File, None, 0, said);
                }
                // Solids and surfaces of datums and sketches, in the user's words. In a saved import
                // they are bodies still.
                scx_step::ImportWarning::ConstructionBodies { bodies } => {
                    if self.read_as.construction_left_out {
                        let said = format!(
                            "the file has construction geometry (such as datum surfaces and sketches): its solids and surfaces are no parts and are not imported as bodies ({} left out)",
                            count_of(*bodies)
                        );
                        self.note(IssueKind::File, None, 0, said);
                    }
                }
                // Not met while the import assumes units where a file names none: the shape is then read at
                // 1 mm per unit, and that is said. In words all the same, should scx say it there too.
                scx_step::ImportWarning::LengthUnitsDiffer { bodies, named: [(_, one), (_, other)], .. } => {
                    let said = format!(
                        "a part's shape names no length unit, and the part's other shapes name two different ones ({one} mm and {other} mm), so it is not known which it is in: the size and place of {} may be wrong",
                        count_of(bodies.len())
                    );
                    self.note(IssueKind::File, None, 0, said);
                }
                // Said below, with the meshes, which it does not count.
                scx_step::ImportWarning::AlternativeBodies { .. } => {}
                // Said once, below.
                scx_step::ImportWarning::ProductsNotReached { .. } => not_reached = Some(w.to_string()),
                // Said only where an angle is read (#37899).
                scx_step::ImportWarning::UnreadableUnit { representation, kind: UnitKind::Angle, .. }
                | scx_step::ImportWarning::UnknownPrefix { representation, undefined: UndefinedPrefix { kind: UnitKind::Angle, .. } } => {
                    angles_said.insert(*representation);
                    if angles_read.get(representation).copied().unwrap_or(true) {
                        self.note(IssueKind::File, None, 0, w.to_string());
                    }
                }
                // Open shells beside closed ones: each is a body, and how the closed ones lie wasn't looked at.
                scx_step::ImportWarning::ClosedShellsApart { shells, .. } => {
                    let said = format!(
                        "a surface model of the file has open surfaces beside {shells} closed ones: each was imported as a body of its own, without a check whether one lies inside another. If one was meant as a hollow, cut it out with Combine"
                    );
                    self.note(IssueKind::File, None, 0, said);
                }
                scx_step::ImportWarning::Protocol(doubt) => self.note(IssueKind::File, None, 0, doubt.to_string()),
                scx_step::ImportWarning::SeveralUncertainties { representation } => self.note(
                    IssueKind::File,
                    None,
                    0,
                    match representation {
                        Some(r) => format!("representation #{r}: its context states several uncertainties; the largest was taken"),
                        None => "the file's geometry context states several uncertainties; the largest was taken".to_string(),
                    },
                ),
                other => self.note(IssueKind::File, None, 0, other.to_string()),
            }
        }
        let came: HashSet<(usize, u64)> = slots.iter().zip(&made).filter(|(_, b)| b.is_some()).flat_map(|(s, _)| s.shapes.iter().copied()).collect();
        let representations = of_shapes.as_ref().map(|of| of.listed(&came, body_index.is_some())).unwrap_or_default();
        for name in of_shapes.iter().flat_map(|of| of.exact_for_a_mesh(&came)) {
            let said =
                format!("part '{name}': the file gives a mesh as its main shape and an exact shape as an alternative; the exact shape was imported");
            self.note(IssueKind::File, None, 0, said);
        }
        // Nothing in the file says that a closed mesh and a solid of one part are the same shape: it
        // may be made of both, so both stay.
        let mut both: BTreeMap<usize, (bool, bool)> = BTreeMap::new();
        for (slot, b) in slots.iter().zip(&made) {
            // One in the place of a copy that could not be read is of the other part's shape alone.
            let own = |i: &usize| slot.shapes.first().is_none_or(|(part, _)| products.instances.get(*i).is_some_and(|inst| inst.part == *part));
            if let (Some(i), Some(b)) = (slot.instance.filter(own), b.and_then(|b| bodies.get(b)).filter(|b| b.closed)) {
                let (exact, mesh) = both.entry(i).or_default();
                *exact |= !b.body.is_mesh();
                *mesh |= b.body.is_mesh();
            }
        }
        let both: BTreeSet<usize> =
            both.iter().filter(|(_, b)| **b == (true, true)).filter_map(|(i, _)| products.instances.get(*i)).map(|inst| inst.part).collect();
        for name in both.iter().filter_map(|part| products.parts.get(*part)).map(part_name) {
            let said = format!(
                "part '{name}' came in as an exact body and a mesh body, and both count towards its mass; if they show the same shape, delete one of them"
            );
            self.note(IssueKind::File, None, 0, said);
        }
        if !alternatives.is_empty() {
            let left = count_of(alternatives.len());
            self.note(
                IssueKind::File,
                None,
                0,
                format!("the file gives parts alternative shapes too: each part is imported in one of its shapes only ({left} left out)"),
            );
        }
        // Curves on their own are left out: the import takes solids and surfaces only.
        let items: Vec<Vec<u64>> = self
            .ex
            .instances()
            .filter_map(|(_, e)| representation_params(e)?.get(1)?.as_list())
            .map(|items| items.iter().filter_map(Param::as_ref_id).collect())
            .collect();
        let free = free_curves::find(&self.ex, items.iter().map(Vec::as_slice));
        let free_note =
            free.as_ref().map(|free| format!("{} not imported: curves that belong to no face or edge can't be imported yet", free.counted()));
        if let Some(said) = &free_note {
            self.note(IssueKind::File, None, 0, said.clone());
        }
        // A scan's points are no solid or surface (scx reads them since d9d18e1004; nothing here shows them).
        let scan_note = (scans > 0).then(|| format!("{scans} 3D scan(s) or point cloud(s) not imported: points without faces can't be imported yet"));
        if let Some(said) = &scan_note {
            self.note(IssueKind::File, None, 0, said.clone());
        }
        // A unit the file doesn't name, for a body read in it: the same words for every such body. A
        // representation written without a context (`$`) is read in millimetres and radians, as main
        // reads it, and nothing is said.
        let ex = self.ex.clone();
        let no_context = |r: Option<u64>| {
            let context = r.and_then(|r| ex.get(r)).and_then(|e| e.params().get(2));
            context.is_some_and(|c| c.as_ref_id().is_none())
        };
        let read_in: HashSet<Option<u64>> = imp.read.bodies.iter().map(|b| b.representation).collect();
        // The contexts whose missing angle unit is said: once for each, and only where an angle is read.
        let mut contexts_said: HashSet<Option<u64>> = HashSet::new();
        for a in imp.read.report.assumed.iter().filter(|a| read_in.contains(&a.representation) && !no_context(a.representation)) {
            if a.which.length {
                self.note(
                    IssueKind::File,
                    None,
                    0,
                    format!("the file names no length unit for some of its shapes, so they are read at {} mm per unit", a.units.len),
                );
            }
            if a.which.angle && !angles_said.contains(&a.representation) && angles_read.get(&a.representation).copied().unwrap_or(false) {
                let context = a.representation.and_then(|r| representation_params(ex.get(r)?)?.get(2)?.as_ref_id());
                if contexts_said.insert(context) {
                    let whose = context.map_or_else(|| "the file".to_string(), |id| format!("representation context #{id}: it"));
                    self.note(IssueKind::File, None, 0, format!("{whose} names no plane angle unit, so angles are read as radians"));
                }
            }
        }
        // A product no top-level product reaches is never walked: say its structure is left out (its
        // solids still come in).
        let (cut_off, in_loop) = products_no_root_reaches(&self.ex, &layer_products);
        if let Some(&first) = cut_off.first() {
            let looping = if in_loop { ", and some of them are components of one another" } else { "" };
            let said = format!(
                "{} product definition(s) are not reachable from any top-level product{looping} (first #{first}, \"{}\"): their assembly structure is left out and their solids come in without it",
                cut_off.len(),
                product_name(&self.ex, first)
            );
            self.note(IssueKind::File, None, 0, said);
        } else if let Some(said) = not_reached {
            self.note(IssueKind::File, None, 0, said);
        }
        if body_index.is_none() {
            self.check_stated(products, &world, &slots, &made, &bodies);
        }
        let warnings: Vec<String> = self.warnings.iter().map(|(m, n)| if n.times > 1 { format!("{m} (×{})", n.times) } else { m.clone() }).collect();
        let single_root = if body_index.is_some() { source_single_root } else { tree.len() == 1 };
        let mut report = self.report(&warnings, single_root, &slots, &bodies, &path_of);
        report.split_edges = split_edges(&built, &slots);
        if bodies.is_empty() {
            // Warnings are sorted by text, so a property note can precede every failed solid.
            let failures: Vec<&str> = report
                .issues
                .iter()
                .filter(|issue| matches!(issue.kind, IssueKind::NotImported | IssueKind::Refused))
                .map(|issue| issue.detail.as_str())
                .collect();
            let why = if !failures.is_empty() {
                failures.join("; ")
            } else if let Some(free) = free.filter(|free| free.only) {
                format!("the file holds only free curves, which can't be imported yet: {}", free.counted())
            } else if let Some(said) = &scan_note {
                said.clone()
            } else {
                // The note on free curves is not why nothing was built.
                warnings.iter().find(|w| free_note.as_ref() != Some(w)).cloned().unwrap_or_else(|| "the file has no solids".into())
            };
            return Err(KernelError::Failed(match body_index {
                Some(index) => format!("STEP body_index {index} could not be imported ({why})"),
                None => format!("STEP import: no bodies ({why})"),
            }));
        }
        if let Some(workers) = check {
            report.checks = ImportChecks::start(jobs, workers, over);
        }
        let header = &self.ex.header;
        let file_name = header.file_name().unwrap_or_default();
        let description = header.file_description().map(|d| d.description.join(" ")).unwrap_or_default();
        Ok(StepImport {
            bodies,
            tree,
            warnings,
            report,
            representations,
            schema: header.schemas().join(", "),
            system: file_name.originating_system,
            preprocessor: file_name.preprocessor_version,
            description,
            author: file_name.author.join("; "),
            organization: file_name.organization.join("; "),
            authors: file_name.author,
            organizations: file_name.organization,
            file_name: file_name.name,
            time_stamp: file_name.time_stamp,
            authorization: file_name.authorization,
        })
    }

    /// The figures the file states for its parts (its geometric validation properties) checked
    /// against the bodies read, each part at its first instance: a warning about the file for
    /// each part that measures otherwise, or whose figures could not be checked
    /// (`scx_step::validation::check`). Bodies the file hides are not counted. Each body measured
    /// is taken back into its part's coordinates by the inverse of its instance's placement (so
    /// a placement that scales is undone too).
    fn check_stated(&mut self, products: &scx_step::ProductTree, world: &[M4], slots: &[Slot], made: &[Option<usize>], bodies: &[ImportedBody]) {
        use scx_step::validation::{Measured, PartBodies, PartItem, check, covered, read};
        let stated = read(&self.ex);
        if stated.is_empty() {
            return;
        }
        let mut parts: Vec<PartBodies> = Vec::new();
        let mut world_of: HashMap<usize, M4> = HashMap::new();
        for (i, inst) in products.instances.iter().enumerate() {
            let Some(part) = products.parts.get(inst.part) else { continue };
            let assembly = products.instances.iter().any(|c| c.parent == Some(i));
            let items: Vec<PartItem> = slots
                .iter()
                .zip(made)
                .filter(|(s, _)| s.instance == Some(i) && !self.invisible.contains(&s.item))
                .map(|(s, b)| PartItem { item: s.item, body: *b })
                .collect();
            let m = world.get(i).copied().unwrap_or(IDENTITY);
            for k in items.iter().filter_map(|it| it.body) {
                world_of.entry(k).or_insert(m);
            }
            let name = if part.name.trim().is_empty() { part.id.trim() } else { part.name.trim() };
            parts.push(PartBodies { definition: part.definition, name: name.to_string(), assembly, items });
        }
        let wanted = covered(&stated, &parts);
        // Each part taken back into its own coordinates, independently: on the import's threads.
        let own: Vec<(usize, Body)> = crate::par::map_on_threads(&wanted, part::workers(), |k| {
            let b = bodies.get(*k)?;
            let m = world_of.get(k).copied().unwrap_or(IDENTITY);
            let body = if m == IDENTITY { b.body.clone() } else { crate::transform_matrix(&b.body, placement_inverse(&m)).ok()? };
            Some((*k, body))
        })
        .into_iter()
        .flatten()
        .flatten()
        .collect();
        let masses = crate::measure_mass_many(&own.iter().map(|(_, b)| b).collect::<Vec<_>>());
        let measured: BTreeMap<usize, Measured> = own
            .iter()
            .zip(masses)
            .filter_map(|((k, b), m)| {
                let m = m.ok()?;
                let closed = bodies.get(*k).is_some_and(|i| i.closed);
                let centroid = [m.centroid.x, m.centroid.y, m.centroid.z];
                Some((*k, Measured { volume: m.volume, area: m.area, shells: b.shell_count(), centroid, closed }))
            })
            .collect();
        for note in check(&self.ex, &stated, &parts, &measured) {
            self.note(IssueKind::File, None, 0, note.to_string());
        }
    }

    /// The part of `item`: its built body (or its mesh), with what its build noted said once
    /// (`first`), or why there is none.
    fn part(&mut self, item: u64, built: &HashMap<u64, &scx_step::Built>, first: bool) -> std::result::Result<part::Part, String> {
        if let Some(mesh) = self.meshes.get(&item) {
            let body = mesh.clone()?;
            let closed = body.is_closed_mesh();
            return Ok(part::Part { body, closed, file_faces: 0, face_origin: Vec::new(), refused: None });
        }
        let b = built.get(&item).ok_or_else(|| "the body could not be built".to_string())?;
        // A solid whose shell lists no face is no body: it is not imported, naming its shell
        // (as main's reader says it). One the file gives by a rule (a disc swept along a curve) has
        // faces the file doesn't list.
        if no_faces(b) {
            return Err(format!("shell #{} has no faces", empty_shell(&self.ex, item)));
        }
        let face_origin = part::origins(&b.body, b.faces.iter().map(|&(entity, f)| (f, entity)));
        let shut = part::closed(&b.body);
        let closed = b.kind == scx_step::SolidOrSheet::Solid && shut;
        // A closed surface of ours is one still, neither a solid nor an open body.
        let closed_surface = !closed && shut && self.read_as.closed_surface_models && own_closed_surface(&self.ex, item);
        // No solid could be made of the part: it is a sheet of the faces that could be, and this
        // is why.
        // The face whose refusal it is is named, as solidcore named it.
        let refused = b.surfaces.as_ref().map(|s| {
            let why = build_error(&s.refused);
            match s.left_out.iter().find(|f| f.why == s.refused) {
                Some(f) => format!("face #{}: {why}", f.entity),
                None => why,
            }
        });
        if first {
            let label = self.label(item);
            for said in notes_said(b) {
                self.note(IssueKind::Repaired, Some(item), 0, format!("{label}: {said}"));
            }
            if let Some(s) = &refused {
                self.note(IssueKind::ImportedAsSurfaces, Some(item), 0, format!("{label}: imported as surfaces: {s}"));
            }
            for f in b.surfaces.iter().flat_map(|s| &s.left_out) {
                self.note(IssueKind::FaceLeftOut, Some(item), 1, format!("{label}: left out: face #{}: {}", f.entity, build_error(&f.why)));
            }
            // A declared surface is open by definition; the note is for a solid or a closed shell
            // whose faces do not close.
            if !closed && !closed_surface && refused.is_none() && !declared_open(&self.ex, item) {
                self.note(IssueKind::OpenBody, Some(item), 0, format!("{label}: imported as an open body (the shell is not closed)"));
            }
        }
        let body = Body::of_scx(crate::scx::ScxBody::hold(b.body.clone()));
        // The faces the file had: those of a part kept as surfaces include the faces left out.
        let file_faces = b.faces.len() + b.surfaces.as_ref().map_or(0, |s| s.left_out.len());
        Ok(part::Part { body, closed, file_faces, face_origin, refused })
    }

    /// The warnings (worded as `warnings`, in their order) by kind and part, and how many of the
    /// file's parts came in as closed solids.
    fn report(
        &self,
        warnings: &[String],
        single_root: bool,
        slots: &[Slot],
        bodies: &[ImportedBody],
        path_of: &dyn Fn(usize) -> Vec<String>,
    ) -> ImportReport {
        let parts = slots.iter().map(|s| s.item).collect::<HashSet<_>>().len();
        let solids = bodies.iter().filter(|b| b.closed && b.refused.is_none()).map(|b| b.source_item).collect::<HashSet<_>>().len();
        let mut paths: HashMap<u64, Vec<Vec<String>>> = HashMap::new();
        for s in slots {
            let path = s.instance.map(path_of).unwrap_or_default();
            let at = paths.entry(s.item).or_default();
            if !path.is_empty() && !at.contains(&path) {
                at.push(path);
            }
        }
        let issues = self
            .warnings
            .iter()
            .zip(warnings)
            .map(|((_, n), detail)| ImportIssue {
                kind: n.kind,
                item: n.item,
                part: n.item.map(|i| self.own_name(i)).unwrap_or_default(),
                paths: n.item.and_then(|i| paths.get(&i)).cloned().unwrap_or_default(),
                faces: n.faces,
                times: n.times,
                detail: detail.clone(),
            })
            .collect();
        ImportReport { parts, solids, issues, single_root, split_edges: 0, checks: ImportChecks::default() }
    }
}

/// Why a body could not be built, in words: a solid whose shell the stitch leaves open says the
/// shell is not closed, as solidcore said it.
fn build_error(why: &scx_step::BuildError) -> String {
    use scx_stitch::{SolidFault, StitchError, StitchRefusal};
    match why {
        scx_step::BuildError::Malformed(e) => e.one_line().to_string(),
        scx_step::BuildError::Stitch(StitchError::Refused(StitchRefusal::NotSolid { why: SolidFault::Open, .. })) => {
            format!("the shell is not closed ({why})")
        }
        scx_step::BuildError::Directrix { entity, cause: cause @ scx_step::DirectrixFault::Wall } => format!(
            "the pipe along curve #{entity} could not be made as near to the file's as the design asks, which happens with paths about a metre long and with very flat ellipses ({})",
            cause.name()
        ),
        scx_step::BuildError::LocalSpline { face, surface, cause, .. } => {
            format!("the locally refined spline surface #{surface} of face #{face} can't be read as an ordinary one: {cause}")
        }
        other => other.to_string(),
    }
}

/// What is said of the faces [`unsettled`] counts, after their number.
const POSSIBLY_WRONG: &str = "faces may be read as the wrong part of their surface, because the file does not say clearly which part is meant: \
     this body may be wrong, check its shape and volume";

/// How many faces scx read as written though the file leaves open, or contradicts, which part of
/// their surface is meant. Such a body is closed and sound, so no check of it finds the fault.
fn unsettled(notes: &[scx_step::Note]) -> usize {
    use scx_step::Note;
    let faces: HashSet<u64> = notes
        .iter()
        .filter_map(|n| match n {
            Note::RestUnsettled { face } | Note::FaceAndShellTurned { face } => Some(*face),
            _ => None,
        })
        .collect();
    faces.len()
}

/// What is said of the closed shells that may be hollows ([`scx_step::Note::ClosedShellWithin`]), after their number.
const MAY_BE_HOLLOWS: &str = "closed shells lie in or against another, and the file does not say whether they are hollows: each was read as solid, \
     so this body may hold the same space twice, check its shape and volume";

/// How many closed shells of `notes` were read as solids though they may be hollows.
fn may_be_hollows(notes: &[scx_step::Note]) -> usize {
    let shells: HashSet<u64> =
        notes.iter().filter_map(|n| if let scx_step::Note::ClosedShellWithin { shell, .. } = n { Some(*shell) } else { None }).collect();
    shells.len()
}

/// What the build of `b` changed in the file's data, in words, each kind once with its count.
/// Left unsaid: what reads the file as written (a surface recognized as the quadric it is, a
/// spline patch continued to its edges, a pcurve fitted within the edge's accuracy, a shell
/// whose faces all pointed in turned by its certified volume sign: a void's shell written with
/// either flag reads the same).
fn notes_said(b: &scx_step::Built) -> Vec<String> {
    use scx_step::Note;
    let (mut faces, mut edges, mut loops, mut joined, mut collapsed, mut slivers, mut coarse, mut unproven) = (0, 0, 0, 0, 0, 0, 0, 0);
    let mut healed = None;
    let (mut refined, mut rounded, mut swept) = (HashSet::new(), 0.0_f64, None);
    for n in &b.notes {
        match n {
            Note::TurnedFace { .. } => faces += 1,
            Note::TurnedEdge { .. } => edges += 1,
            Note::LoopsJoined { .. } => loops += 1,
            Note::EndsJoined { .. } => joined += 1,
            Note::EdgeCollapsed { .. } => collapsed += 1,
            Note::SliverDropped { .. } => slivers += 1,
            Note::PastRatio { .. } => coarse += 1,
            Note::Fitted { proved: false, .. } => unproven += 1,
            Note::Healed { before, after } => healed = Some((*before, *after)),
            Note::LocalRefinementLost { face, moved, .. } => {
                refined.insert(*face);
                rounded = rounded.max(*moved);
            }
            Note::DirectrixMoved { by, .. } => swept = Some(swept.map_or(*by, |most: f64| most.max(*by))),
            _ => {}
        }
    }
    // A face turned and its shell turned back: a closed face (a whole torus bounded by its
    // seams alone) whose loops say no way round; the body is as the file wrote it.
    let turned_back = b.notes.iter().any(|n| matches!(n, Note::TurnedShell { .. })) && faces == b.faces.len() && faces > 0;
    if turned_back {
        faces = 0;
    }
    let raised = |gap: scx_step::GapKind| {
        let mut seen: Vec<u64> = Vec::new();
        let mut most = 0.0_f64;
        for r in b.raised.iter().filter(|r| r.gap == gap) {
            if !seen.contains(&r.entity) {
                seen.push(r.entity);
            }
            most = most.max(r.after);
        }
        (seen.len(), most)
    };
    let mut out = Vec::new();
    let mut say = |n: usize, what: &str| {
        if n > 0 {
            out.push(format!("{n} {what}"));
        }
    };
    say(unsettled(&b.notes), POSSIBLY_WRONG);
    say(may_be_hollows(&b.notes), MAY_BE_HOLLOWS);
    say(faces, "faces turned over: their loops disagree with their same_sense");
    say(edges, "edges turned: their vertices disagree with their same_sense");
    say(loops, "faces whose loops touch at a vertex joined into one loop");
    say(joined, "edges whose two vertices are written at one point read as closed");
    say(collapsed, "edges no longer than the accuracy dropped, their vertices made one");
    say(slivers, "faces narrower than the accuracy dropped");
    say(coarse, "edges or vertices read coarser than the kernel's accuracy policy keeps");
    say(unproven, "pcurves fitted to their edges without a proof of the fit");
    let (n, most) = raised(scx_step::GapKind::EdgeToFace);
    say(n, &format!("edges lie off their faces' surfaces, by up to {most:.3e} mm: read with that as their tolerance"));
    let (n, most) = raised(scx_step::GapKind::VertexToEdge);
    say(n, &format!("vertices lie off their edges' ends, by up to {most:.3e} mm: read with that as their tolerance"));
    say(
        refined.len(),
        &format!(
            "faces on a locally refined spline read as an ordinary one of the same shape, within {rounded:.1e} mm: the local refinement was given up"
        ),
    );
    if let Some(by) = swept {
        out.push(format!("the pipe swept along its path lies within {by:.1e} mm of the one the file describes"));
    }
    if let Some((before, after)) = healed {
        out.push(format!("healed: the check found {before} fault(s), {after} after"));
    }
    out
}

/// The edges the import's stitch cut where another face's vertex lay on them
/// ([`scx_stitch::StitchReport::split`]), each counted once, over the parts placed.
fn split_edges(built: &HashMap<u64, &scx_step::Built>, slots: &[Slot]) -> usize {
    let items: HashSet<u64> = slots.iter().map(|s| s.item).collect();
    items
        .iter()
        .filter_map(|i| built.get(i).and_then(|b| b.stitch.as_ref()))
        .map(|r| {
            let mut cut = Vec::new();
            for s in &r.split {
                if !cut.contains(&s.from) {
                    cut.push(s.from);
                }
            }
            cut.len()
        })
        .sum()
}

/// A product's name: its name, else its id, else `Import`.
fn part_name(p: &scx_step::Part) -> String {
    let n = if p.name.trim().is_empty() { p.id.trim() } else { p.name.trim() };
    if n.is_empty() { "Import".into() } else { n.to_string() }
}

/// The name of an assembly occurrence: the usage's name, else its id, the first that is no
/// placeholder ([`metadata::placeholder_occurrence`]); an id a writer numbered (`NAUO1`,
/// [`generated_usage_id`]) is no name either, so the product's name shows (main's).
fn occurrence_name(name: &str, id: &str) -> Option<String> {
    let usable = |n: &&str| !metadata::placeholder_occurrence(n);
    let (name, id) = (name.trim(), id.trim());
    Some(name).filter(usable).or_else(|| Some(id).filter(usable).filter(|id| !generated_usage_id(id))).map(str::to_string)
}

/// Some STEP writers number their usage IDs `NAUO1`, `NAUO2`, and so on: `NAUO` and a nonempty
/// run of digits.
fn generated_usage_id(id: &str) -> bool {
    id.strip_prefix("NAUO").is_some_and(|suffix| !suffix.is_empty() && suffix.bytes().all(|b| b.is_ascii_digit()))
}

/// Keep a node that holds anything: a body, a solid left out, or a child that does.
fn prune(n: &mut StepNode) -> bool {
    n.children.retain_mut(prune);
    !n.bodies.is_empty() || !n.left_out.is_empty() || !n.children.is_empty()
}

/// Faces whose boundary runs the wrong way round their normal, as a strict reader sees them:
/// each face's normal is its surface's own parametric normal, reversed when `same_sense` is
/// false, and the outer loop must run counter-clockwise seen from that side. These are the faces
/// scx's STEP build turns over, numbered as the solid's faces are in the file. Returns one
/// message per bad face; an error when the file does not parse or has no solid that builds.
pub fn step_orientation_errors(text: &str) -> std::result::Result<Vec<String>, String> {
    let parsed = p21::parse(text)?;
    // As the file wrote them: a solid no B-rep can be made of is not read as surfaces here.
    let mut opts = Reading::options(false);
    opts.surfaces_of_refused = false;
    let imp = crate::scx::with_cx(|cx| scx_step::import(&parsed.exchange, &opts, cx)).map_err(|e| e.one_line().to_string())?;
    if imp.built.is_empty() {
        return Err(imp.unbuilt.first().map_or_else(|| "the file has no solids".into(), |u| format!("solid #{}: {}", u.entity, u.why)));
    }
    let mut out = Vec::new();
    for b in &imp.built {
        let name = if b.name.trim().is_empty() { format!("solid #{}", b.entity) } else { b.name.trim().to_string() };
        for n in &b.notes {
            if let scx_step::Note::TurnedFace { face } = n {
                let f = b.faces.iter().position(|(e, _)| e == face).unwrap_or(0);
                out.push(format!("{name}: face {f} runs clockwise around its normal"));
            }
        }
    }
    Ok(out)
}

/// Check a STEP file's structure: it parses, no entity id is defined twice, every reference
/// names a defined entity, nothing but root entities (relationships, definitions,
/// presentation) is left unreferenced, and ids are dense (`#1`…`#n`). Returns the entity count.
pub fn step_validate(text: &str) -> std::result::Result<usize, String> {
    let parsed = p21::parse(text)?;
    let duplicates: Vec<u64> =
        parsed.warnings.iter().filter_map(|w| if let scx_p21::Warning::DuplicateId { id } = w { Some(*id) } else { None }).collect();
    if let Some(d) = duplicates.first() {
        return Err(format!("{} duplicate entity ids (first #{d})", duplicates.len()));
    }
    let ex = &parsed.exchange;
    fn refs(p: &Param, out: &mut Vec<u64>) {
        match p {
            Param::Ref(r) => out.push(*r),
            Param::List(v) => v.iter().for_each(|x| refs(x, out)),
            Param::Typed { value, .. } => refs(value, out),
            _ => {}
        }
    }
    let mut ids: Vec<u64> = ex.instances().map(|(id, _)| id).collect();
    ids.sort_unstable();
    let mut used = HashSet::new();
    for (id, e) in ex.instances() {
        let mut out = Vec::new();
        e.records().iter().flat_map(|r| &r.params).for_each(|p| refs(p, &mut out));
        if let Some(r) = out.iter().find(|r| ex.get(**r).is_none()) {
            return Err(format!("#{id} refers to undefined #{r}"));
        }
        used.extend(out);
    }
    // Unreferenced entities must be roots of the exchange (relationships, definitions,
    // presentation); anything else is dead data.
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
        if used.contains(id) {
            continue;
        }
        let Some(e) = ex.get(*id) else { continue };
        if !e.records().iter().any(|r| ROOTS.contains(&r.name.as_str()) || r.name.starts_with("APPLIED_")) {
            return Err(format!("#{id} ({}) is not referenced by anything", e.name()));
        }
    }
    let n = ids.len();
    if ids.last().is_some_and(|m| *m != n as u64) || ids.first().is_some_and(|m| *m != 1) {
        return Err(format!("entity ids are not dense: {n} entities, #{}…#{}", ids.first().copied().unwrap_or(0), ids.last().copied().unwrap_or(0)));
    }
    Ok(n)
}

/// `n` bodies, in words.
fn count_of(n: usize) -> String {
    if n == 1 { "1 body".to_string() } else { format!("{n} bodies") }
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
pub fn step_import_shared(text: &str) -> Result<std::sync::Arc<StepImport>> {
    step_import_shared_with_workers(text, part::workers())
}

/// [`step_import_shared`] reading only the body occurrence `body_index` names, when one is given.
/// The index addresses the structure walk's body slots in file order: an unreadable body keeps its
/// slot, and each placement of a repeated part has its own. The file is parsed and walked once and
/// only the selected occurrence is converted. A selected read is cached apart from a whole one.
pub fn step_import_selection_shared(text: &str, body_index: Option<usize>) -> Result<std::sync::Arc<StepImport>> {
    step_import_selection_shared_mode(text, body_index, StepReadAs::NEW)
}

/// [`step_import_selection_shared`] read as `read_as` says: as a new import, or as the
/// version that made a saved one.
pub fn step_import_selection_shared_mode(text: &str, body_index: Option<usize>, read_as: StepReadAs) -> Result<std::sync::Arc<StepImport>> {
    step_import_selection_with_workers(text, part::workers(), body_index, ReadMode { read_as, kept: None })
}

/// [`step_import_shared`] with at most `workers` inner worker threads for solid conversion and
/// background checks, used when a caller decodes multiple independent imports in parallel so
/// nested parallelism stays bounded while preserving background check semantics on native targets.
pub fn step_import_shared_with_workers(text: &str, workers: usize) -> Result<std::sync::Arc<StepImport>> {
    step_import_shared_with_workers_mode(text, workers, StepReadAs::NEW)
}

/// [`step_import_shared_with_workers`] read as `read_as` says, as
/// [`step_import_selection_shared_mode`].
pub fn step_import_shared_with_workers_mode(text: &str, workers: usize, read_as: StepReadAs) -> Result<std::sync::Arc<StepImport>> {
    step_import_selection_with_workers(text, workers, None, ReadMode { read_as, kept: None })
}

/// The STEP text a design keeps, read as the design was made from it: as `read_as` says, and
/// `saved` is the product tree it kept of its import. Each part comes in with the shapes the design
/// holds it in, whatever a new import would choose: later steps of the design work on their faces.
/// A design from before alternative shapes were known (`main_shapes_only` is false) has a body for
/// each shape of a part, and keeps them all; so does one that kept no tree, or a tree that does not
/// say its items. One of main's has no such mark though its reader knew them: its tree tells. Any
/// other read is [`step_import_selection_shared_mode`]'s. `workers`: at most so many threads
/// (`None`: as many as there are).
pub fn step_import_of_design(
    text: &str,
    workers: Option<usize>,
    body_index: Option<usize>,
    read_as: StepReadAs,
    saved: &[StepNode],
) -> Result<std::sync::Arc<StepImport>> {
    let workers = workers.unwrap_or_else(part::workers);
    let read = |read_as, kept| step_import_selection_with_workers(text, workers, body_index, ReadMode { read_as, kept });
    // A body the design selected is read whichever shape it is of.
    if body_index.is_some() || !shapes::lists_items(saved) || !read_as::names_alternatives(text) {
        return read(read_as, None);
    }
    let known = StepReadAs { main_shapes_only: true, ..read_as };
    let imp = read(known, None);
    if read_as.main_shapes_only {
        let imp = imp?;
        if !imp.chose_other_shapes_than(saved) {
            return Ok(imp);
        }
        let kept = shapes::Kept::new(&imp.representations, saved, &[]);
        return read(known, Some(&kept));
    }
    // A file without a main shape that can be read has bodies all the same as it was read then.
    let Ok(imp) = imp else { return read(read_as, None) };
    if imp.representations.is_empty() {
        return read(read_as, None);
    }
    let bodies = |tree: &[StepNode]| shapes::nodes(tree).iter().map(|n| n.items.len()).sum::<usize>();
    if !imp.chose_other_shapes_than(saved) && bodies(saved) == bodies(&imp.tree) {
        return Ok(imp);
    }
    let then = read(read_as, None)?;
    let kept = shapes::Kept::new(&imp.representations, saved, &then.tree);
    let then = if kept.leaves_out() { read(read_as, Some(&kept))? } else { then };
    // Read as if nothing were marked, it does not say the shapes itself.
    let came: HashSet<u64> = shapes::nodes(&then.tree).iter().flat_map(|n| n.items.iter().copied()).collect();
    let mut representations = imp.representations.clone();
    representations.iter_mut().for_each(|s| s.used = s.items.iter().any(|item| came.contains(item)));
    Ok(Arc::new(StepImport { representations, ..(*then).clone() }))
}

/// What a read takes for bodies.
#[derive(Clone, Copy)]
struct ReadMode<'a> {
    read_as: StepReadAs,
    /// The shapes a design holds, where they are others than `read_as` alone reads.
    kept: Option<&'a shapes::Kept>,
}

fn step_import_selection_with_workers(text: &str, workers: usize, body_index: Option<usize>, mode: ReadMode) -> Result<std::sync::Arc<StepImport>> {
    let (key, heal) = (text_key_mode(text, body_index, mode), crate::heals_tolerance_defects());
    if let Some(imp) = recent(key, heal) {
        return Ok(imp);
    }
    let _span = solidcraft_profile::span("import", "step.import");
    // The same bytes read under the same settings by this build before, checked: taken as kept
    // ([`store`]), not read again.
    let stored = store::find(text, body_index, heal, mode);
    if let Some((store, stored_key)) = &stored
        && let Some(imp) = store::load(store.as_ref(), stored_key)
    {
        let imp = Arc::new(imp);
        remember(key, heal, &imp, text.len() <= KEEP_SMALL_BYTES);
        return Ok(imp);
    }
    let mut reading = StepReading::new_selection_as(text, body_index, mode.read_as)?;
    reading.key = key;
    reading.reading.kept = mode.kept.cloned();
    reading.workers = workers.max(1);
    let imp = reading.finish_shared()?;
    if let Some((store, stored_key)) = stored {
        store::keep_when_checked(store, stored_key, &imp);
    }
    Ok(imp)
}

/// The import the recent imports still hold for `key`, read healing its parts or not (`heal`).
fn recent(key: ImportKey, heal: bool) -> Option<Arc<StepImport>> {
    RECENT.lock().ok()?.iter().filter(|r| r.key == key && r.heal == heal).find_map(|r| r.import.upgrade())
}

/// The cache key of a STEP text and selection, read as a new import.
#[cfg(test)]
fn text_key(text: &str, body_index: Option<usize>) -> ImportKey {
    text_key_mode(text, body_index, ReadMode { read_as: StepReadAs::NEW, kept: None })
}

/// The cache key of a STEP text, selection and how it is read: a whole read, a selected one and
/// one as an earlier version read are kept apart.
fn text_key_mode(text: &str, body_index: Option<usize>, mode: ReadMode) -> ImportKey {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut h);
    // A new import's key is the text's alone, as a digest taken while it streams has it.
    if mode.read_as != StepReadAs::NEW {
        mode.read_as.hash(&mut h);
    }
    if let Some(kept) = mode.kept {
        kept.hash(&mut h);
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

/// Read a STEP file: its solids (as bodies, placed by the assembly structure) and the tree. scx
/// checks each part as it builds it, healing a part its check faults when the preference says
/// ([`crate::heals_tolerance_defects`]): what the check found is in the warnings.
pub fn step_import(text: &str) -> Result<StepImport> {
    let _span = solidcraft_profile::span("import", "step.import");
    StepReading::new(text)?.finish()
}

/// [`step_import`] without the check of the parts, and without healing them: the bodies as
/// built, for a caller that only meshes them and models on none (an IFC item read as the exact
/// shape it is).
pub fn step_import_unchecked(text: &str) -> Result<StepImport> {
    let _span = solidcraft_profile::span("import", "step.import");
    let mut reading = StepReading::new(text)?;
    reading.heal = false;
    reading.check = false;
    reading.finish()
}

/// A STEP file being read a piece at a time, for a caller that can't wait for the whole read
/// in one go (the web app, which has one thread and must keep drawing): [`StepReading::new`]
/// parses the file, [`StepReading::step`] builds its bodies, and [`StepReading::finish_shared`]
/// gives the import, cached as [`step_import_shared`] would, so a command reading the same text
/// next finds it read.
pub struct StepReading {
    reading: Reading,
    /// The bodies are built.
    built: bool,
    /// The one body occurrence this reading keeps, when a selection was asked for.
    body_index: Option<usize>,
    key: ImportKey,
    small: bool,
    /// Heal the parts the checks fault ([`crate::heals_tolerance_defects`] when the read began).
    heal: bool,
    /// Threads the bodies are built and checked on.
    workers: usize,
    /// Check the parts once they are read ([`checks`]).
    check: bool,
}

impl StepReading {
    /// Parse `text`; its bodies are built by [`Self::step`].
    pub fn new(text: &str) -> Result<StepReading> {
        Self::new_selection(text, None)
    }

    /// As [`Self::new`], keeping only the body occurrence `body_index` names when one is given
    /// (see [`step_import_selection_shared`]).
    pub fn new_selection(text: &str, body_index: Option<usize>) -> Result<StepReading> {
        Self::new_selection_as(text, body_index, StepReadAs::NEW)
    }

    /// As [`Self::new_selection`], read as `read_as` says.
    pub fn new_selection_as(text: &str, body_index: Option<usize>, read_as: StepReadAs) -> Result<StepReading> {
        let _span = solidcraft_profile::span("import", "step.read_structure");
        Ok(StepReading {
            reading: Reading::new(text, read_as)?,
            built: false,
            body_index,
            key: text_key_mode(text, body_index, ReadMode { read_as, kept: None }),
            small: text.len() <= KEEP_SMALL_BYTES,
            heal: crate::heals_tolerance_defects(),
            workers: part::workers(),
            check: true,
        })
    }

    /// Build the file's bodies; false once they are built (or the build failed, which
    /// [`Self::finish`] reports).
    pub fn step(&mut self) -> bool {
        if self.built {
            return false;
        }
        self.built = true;
        // A failure is found again, and reported, by `finish`.
        if self.reading.build(self.heal, self.workers).is_err() {
            self.reading.imp = None;
        }
        true
    }

    /// Steps done, of the steps to do.
    pub fn progress(&self) -> (usize, usize) {
        (usize::from(self.built), 1)
    }

    /// The import, its bodies built, with the check of its parts done (under the caller's token):
    /// what the check found is in its warnings, after the read's own.
    pub fn finish(self) -> Result<StepImport> {
        let over = crate::stop::current();
        self.finish_checking(over)?.settled()
    }

    /// The import, its bodies built, with the check of its parts started (under `over` too, when
    /// given): [`ImportReport::checks`].
    fn finish_checking(mut self, over: Option<crate::stop::Stop>) -> Result<StepImport> {
        if !self.built || self.reading.imp.is_none() {
            self.built = true;
            self.reading.build(self.heal, self.workers)?;
        }
        if crate::watch::cancelled() {
            return Err(crate::watch::cancelled_error("STEP import"));
        }
        let check = self.check.then_some(self.workers);
        self.reading.finish(self.body_index, check, over)
    }

    /// The import, cached for the next read of the same text, with the check of its parts still
    /// running ([`ImportReport::checks`]).
    pub fn finish_shared(self) -> Result<Arc<StepImport>> {
        let (key, small, heal) = (self.key, self.small, self.heal);
        let imp = Arc::new(self.finish_checking(None)?);
        remember(key, heal, &imp, small);
        Ok(imp)
    }
}

#[cfg(test)]
mod conic_tests;
#[cfg(test)]
mod tests;
