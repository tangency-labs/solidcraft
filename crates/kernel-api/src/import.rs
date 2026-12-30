//! What a file import brought in, as values every kernel's import gives the same: the file's
//! product tree ([`StepNode`], with each product's [`StepMetadata`] and the solids [`LeftOut`]),
//! its warnings by kind and part ([`ImportIssue`], [`IssueKind`], gathered in an [`ImportReport`]),
//! and how far the checks that run after it are ([`ImportCheckProgress`]); the import itself
//! ([`StepImport`], its [`ImportedBody`]s and the [`ImportHeals`] of the parts healed after it)
//! over the kernel's body. Moved unchanged from solidcore's adapter (`step_in`),
//! which re-exports them; reading a file and checking its parts stay the kernel's.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

/// One product occurrence in the file's assembly tree.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StepNode {
    pub name: String,
    /// The name of the usage that places this product in its parent: the file's name for the
    /// occurrence (a board tool's reference designator, `R1`), else its id, whichever says
    /// something (the reader skips placeholders). `None` for a root, and when neither does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub occurrence: Option<String>,
    /// Placement in the parent (column-major 4×4, millimetres).
    pub transform: [[f64; 4]; 4],
    /// Product metadata the file gives this product (part number, description, revision, free
    /// properties); empty when it gives none.
    #[serde(default, skip_serializing_if = "StepMetadata::is_empty")]
    pub metadata: StepMetadata,
    /// Indices into the import's bodies (solidcore's adapter's `StepImport::bodies`) of this
    /// product's own bodies.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bodies: Vec<usize>,
    /// The STEP item (solid entity id) each of `bodies` was read from: which solid of the file
    /// a body is, whatever number a reader gives it. Empty in designs saved before it was kept.
    /// A design's tree has `u64::MAX` for a body of another shape that stands in for one of several
    /// of its part, with nothing to say for which.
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

/// Product metadata read from a STEP file: the product definition's own fields and its
/// `PROPERTY_DEFINITION`s, already checked and mapped to SolidCraft's names.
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
    /// SMLib refuses the part, or takes it but its check fails it: modelling operations on it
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
    /// A value the file states for a part (its volume, its area, …) differs from the bodies that came
    /// in: [`ImportReport::stated`] has both.
    StatedDiffers,
    /// Values the file states were not checked against the bodies that came in.
    StatedNotChecked,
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
    /// that holds it, as an imported body's `path`: where a part that was not imported would have
    /// been (empty: the file as a whole, or a solid outside any product).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub paths: Vec<Vec<String>>,
    /// Faces it concerns: one for a face left out, the count for faces not shown, else 0.
    #[serde(default)]
    pub faces: usize,
    /// How many times it came (a part not imported says so at each of its instances).
    pub times: usize,
    /// The warning as the import's `warnings` word it.
    pub detail: String,
}

/// What a value a file states to check an import with is stated for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StatedScope {
    /// A part.
    Part,
    /// An assembly: the parts it places, as a whole.
    Assembly,
    /// One placement of a part or an assembly.
    Placement,
    /// Some of a part's geometry, such as one solid or face.
    Geometry,
    /// The file does not say, or it is none of these.
    Unknown,
}

/// What a stated value is a value of.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StatedQuantity {
    /// The solids' volume (mm³).
    Volume,
    /// The solids' surface area, every shell's (mm²).
    SurfaceArea,
    /// The area of the solids' outer shells (mm²).
    OuterSurfaceArea,
    /// The surface bodies' area (mm²).
    SheetArea,
    /// The solids' centre (mm).
    Centre,
    /// The surface bodies' centre (mm).
    SheetCentre,
    /// An assembly's number of children.
    ChildCount,
    /// The centre of an assembly's children, each taken as the same small cube.
    NotionalCentre,
    /// Anything else: [`StatedCheck::name`] is the file's name for it.
    Other,
}

/// What came of a stated value. None of these says that a part's shape is the file's: different
/// shapes can have the same volume, area and centre.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StatedStatus {
    /// What came in measures the same, within the limit.
    Matches,
    /// What came in measures otherwise.
    Differs,
    /// Nothing was compared: [`StatedCheck::reason`] says why.
    NotChecked,
}

/// Why a stated value was not checked.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StatedReason {
    /// It has no unit, or one whose size can't be read.
    UnitNotRead,
    /// It has no value, or one that is no number of its kind.
    ValueNotRead,
    /// The file does not say which part it is for.
    NoPart,
    /// Values of its kind are not checked yet.
    KindNotSupported,
    /// Values for an assembly, a placement or some of a part's geometry are not checked yet.
    ScopeNotSupported,
    /// The part, or one of its bodies, was not imported.
    PartNotImported,
    /// No body it could be a value of came in for the part, or the file hides them all.
    NoBody,
    /// A solid of the part came in as an open body.
    BodyOpen,
    /// A body of the part is a mesh.
    MeshBody,
    /// A solid of the part has inner shells, and the outer area alone is not measured.
    InnerShells,
    /// A body of the part could not be measured.
    NotMeasured,
    /// The file states more values than are read.
    TooMany,
}

/// A stated or measured value, in mm, mm² or mm³.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum StatedValue {
    Number(f64),
    Point([f64; 3]),
}

/// One value a file states to check an import with, and what came of it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StatedCheck {
    pub scope: StatedScope,
    /// The product names from the root to what it is stated for, at the first place the file puts it
    /// (empty: the file names none, or the paths of all entries would take too much memory).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub path: Vec<String>,
    pub quantity: StatedQuantity,
    /// The file's own name for a value of another kind (empty: a kind of [`StatedQuantity`]).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    /// The file's value (`None`: it can't be read, or is of a kind that isn't).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stated: Option<StatedValue>,
    /// The same of the bodies that came in (`None`: not checked).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub measured: Option<StatedValue>,
    /// How far the two are apart.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deviation: Option<f64>,
    /// The most they may be apart to match.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<f64>,
    pub status: StatedStatus,
    /// With [`StatedStatus::NotChecked`]: why.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<StatedReason>,
    /// How many of the file's values this is: those without a value to compare are one entry for
    /// each part, kind and reason.
    pub count: usize,
}

/// The values a file states to check an import with (its validation properties), compared with the
/// bodies that came in.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct StatedChecks {
    /// An entry for each value with a figure, and for those without one an entry for each part, kind
    /// and reason ([`StatedCheck::count`]): no value is left out, whatever came of it.
    pub rows: Vec<StatedCheck>,
    /// The parts and assemblies the file states no value for: nothing about them was checked.
    pub not_stated: usize,
}

impl StatedChecks {
    /// How many of the file's values ended as `status`.
    pub fn count(&self, status: StatedStatus) -> usize {
        self.rows.iter().filter(|r| r.status == status).fold(0, |n, r| n.saturating_add(r.count))
    }
}

/// Which of an import's two background stages is under way.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImportCheckStage {
    /// SMLib's check of the parts, one or more at a time.
    Checking,
    /// Healing the parts the checks failed.
    Healing,
}

/// How far an import's background checks are, for a window's operations panel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ImportCheckProgress {
    /// The stage under way.
    pub stage: ImportCheckStage,
    /// Parts (or, healing, items) finished of `total`.
    pub done: usize,
    pub total: usize,
    /// A token stopped the run: it is finishing, and nothing it finds is kept.
    pub cancelled: bool,
}

/// How a caller's interruptible wait for an import's check ended (`ImportChecks::wait_until`).
#[derive(Clone, Debug, PartialEq)]
pub enum ImportCheckWait {
    /// The checks ran to the end, finding these issues.
    Finished(Arc<Vec<ImportIssue>>),
    /// The check run itself was stopped (Cancel); nothing it found is kept.
    Cancelled,
    /// The caller's stop fired while the checks are still running; the run itself was left running.
    Stopped,
}

/// A kernel's check of an import's parts, which may still run after the import: what an
/// [`ImportReport`] reads of it. Copies share the one run.
pub trait ImportCheckRun: Clone + Default {
    /// What the checks found, `None` while they run (an empty list when there is no run).
    fn issues(&self) -> Option<Arc<Vec<ImportIssue>>>;
    /// [`Self::issues`], waiting for the checks to end; `None` when a token stopped them.
    fn wait(&self) -> Option<Arc<Vec<ImportIssue>>>;
    /// The checks are still running.
    fn is_running(&self) -> bool;
}

/// What an import made of the file's parts, and its warnings by kind and part. `C` is the
/// kernel's check of the parts ([`ImportCheckRun`]).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ImportReport<C> {
    /// Parts (distinct solid items) the file places.
    pub parts: usize,
    /// Parts that came in as closed solids.
    pub solids: usize,
    /// In the order of the import's `warnings`.
    pub issues: Vec<ImportIssue>,
    /// The file has one root product (the import's own component): the first name of every
    /// [`ImportIssue::paths`] entry is that root. Otherwise each root is a product below it.
    #[serde(default)]
    pub single_root: bool,
    /// Edges that more than two faces of a surface model use, each counted once: the first two
    /// uses keep it and every further use has a copy of its own, so the model is one open body.
    #[serde(default)]
    pub split_edges: usize,
    /// What came of the values the file states for its parts (`None`: a reader that does not check
    /// them, a read of one body, or a report saved before they were kept).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stated: Option<StatedChecks>,
    /// The kernel's check of the parts, which may still be running after the import: what it
    /// finds follows `issues` ([`Self::current`]). Not saved: a saved report holds what the
    /// checks found in `issues` ([`Self::settled`]).
    #[serde(skip)]
    pub checks: C,
}

impl<C: ImportCheckRun> ImportReport<C> {
    /// The report with what the checks have found so far: all of it once they have ended, none
    /// of it while they run (so it never shows a part list that depends on which thread was
    /// first).
    pub fn current(&self) -> std::borrow::Cow<'_, ImportReport<C>> {
        match self.checks.issues() {
            Some(found) if !found.is_empty() => std::borrow::Cow::Owned(self.with_checks(&found)),
            _ => std::borrow::Cow::Borrowed(self),
        }
    }

    /// The report once the checks have ended (waiting for them), their issues after the import's
    /// own, with no checks left to run. `None` when a token stopped a check.
    pub fn settled(&self) -> Option<ImportReport<C>> {
        self.checks.wait().map(|found| self.with_checks(&found))
    }

    /// The checks are still running.
    pub fn checking(&self) -> bool {
        self.checks.is_running()
    }

    /// Whether the report has nothing to keep once its checks have ended: no issue, and no word on
    /// the values the file states. Values that all match are no issue and are still kept, so that
    /// they can be told from values that were not looked at.
    pub fn is_blank(&self) -> bool {
        self.issues.is_empty() && self.stated.is_none()
    }

    fn with_checks(&self, found: &[ImportIssue]) -> ImportReport<C> {
        let mut issues = self.issues.clone();
        issues.extend(found.iter().cloned());
        ImportReport {
            parts: self.parts,
            solids: self.solids,
            issues,
            single_root: self.single_root,
            split_edges: self.split_edges,
            stated: self.stated.clone(),
            checks: C::default(),
        }
    }
}

/// One record of a STEP work instruction. References are file-local entity numbers,
/// never design IDs. A SET is reported in entity-number order, without implying precedence.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StepTaskRecord {
    pub id: u64,
    pub kind: String,
    pub text: BTreeMap<String, String>,
    pub references: BTreeMap<String, Vec<u64>>,
    /// Marks a link out of a loop back into its body, or a cycle without such a link.
    pub cycle: Option<String>,
    /// What could not be followed from this record.
    pub issues: Vec<String>,
}

/// What a STEP import read: its bodies, product tree, warnings and the file's header. `B` is the
/// kernel's body and `C` its check of the parts ([`ImportCheckRun`]).
#[derive(Clone, Debug)]
pub struct StepImport<B, C> {
    pub bodies: Vec<ImportedBody<B>>,
    /// Root products (an assembly tree; a plain part is a single root).
    pub tree: Vec<StepNode>,
    /// What could not be read (unsupported entities, faces left out…).
    pub warnings: Vec<String>,
    /// The same, by kind and part, with what came in of the file's parts: for a summary in words.
    pub report: ImportReport<C>,
    /// The shapes of each part the file gives several of, with those it names as alternatives
    /// left out; empty for a file that names none.
    pub representations: Vec<PartShape>,
    /// Work instructions as supplied, for inspection only. Empty for other imports.
    pub step_tasks: Vec<StepTaskRecord>,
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

/// Every node of the product tree `tree`, level by level.
pub fn nodes(tree: &[StepNode]) -> Vec<&StepNode> {
    let mut out: Vec<&StepNode> = tree.iter().collect();
    let mut at = 0;
    while let Some(node) = out.get(at) {
        out.extend(&node.children);
        at += 1;
    }
    out
}

impl<B, C> StepImport<B, C> {
    /// Whether a design that kept the product tree `saved` of its import of the same file holds the
    /// parts the file gives several shapes of in other shapes than this import: a body for each
    /// shape, as before alternatives were read, or a mesh whose exact shape could not be read then.
    /// A tree from before [`StepNode::items`] does not say, and a design that kept no tree is older
    /// still, so both count as other shapes.
    pub fn chose_other_shapes_than(&self, saved: &[StepNode]) -> bool {
        if self.representations.is_empty() {
            return false;
        }
        let shown: BTreeSet<u64> = self.representations.iter().flat_map(|s| s.items.iter().copied()).collect();
        let held = |tree: &[StepNode]| -> Vec<Vec<u64>> {
            let mut held: Vec<Vec<u64>> = nodes(tree).iter().map(|n| n.items.iter().copied().filter(|item| shown.contains(item)).collect()).collect();
            held.iter_mut().for_each(|items| items.sort_unstable());
            held.retain(|items| !items.is_empty());
            held
        };
        let unlisted = saved.is_empty() || nodes(saved).iter().any(|n| n.items.len() != n.bodies.len());
        unlisted || held(saved) != held(&self.tree)
    }
}

/// One shape of a part the file gives several shapes of, such as its exact solid and a mesh of it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PartShape {
    /// The part's `PRODUCT_DEFINITION` (entity id): the same for each of its shapes.
    pub definition: u64,
    /// The part's name in the file.
    pub part: String,
    /// The shape's own name in the file (`LOD_1`); empty when it has none.
    pub name: String,
    /// It holds triangles only, no exact geometry.
    pub tessellated: bool,
    /// The part's bodies were read from it; `false`: it was left out.
    pub used: bool,
    /// The STEP items its bodies are read from.
    pub items: Vec<u64>,
}

/// A body read from a STEP file. `B` is the kernel's body.
#[derive(Clone, Debug)]
pub struct ImportedBody<B> {
    /// Immutable STEP source item, scoped to its embedded payload.
    pub source_item: u64,
    /// Original STEP face entity of each kernel face, including seam pieces.
    pub face_origin: Vec<u64>,
    /// The number each kernel face has when the body's shells are taken in the order the file
    /// lists them, where the body has them in another one (a hollow of a surface model comes after
    /// every solid's outer shell). A design names an import's faces by these numbers.
    pub face_numbers: Option<Vec<usize>>,
    /// Solid name (the brep's label), else the product name.
    pub name: String,
    /// Original face label shared by every imported face, when meaningful and unambiguous.
    /// Kept separately so callers can still choose the source solid name.
    pub common_face_name: Option<String>,
    pub body: B,
    /// Surface colour (linear-ish RGB 0..1) from the file's presentation styles.
    pub color: Option<[f32; 3]>,
    /// Product names from the root to the part that holds the body (the last is the part's own
    /// name; empty for a solid outside any product).
    pub path: Vec<String>,
    /// The name of the assembly occurrence (instance) that holds the body: the usage's name in
    /// the file, else its id, as [`StepNode::occurrence`]. `None` for a body of a root product or
    /// outside any product, and when the usage's name and id are both placeholders.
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
    /// The physical material the file states for the body: on its solid's shape aspect, else on
    /// its part. `None` when it states none.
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

/// One body of an import replaced by its part healed (the kernel's heals of the parts its check
/// fails). `B` is the kernel's body.
#[derive(Clone, Debug)]
pub struct HealedBody<B> {
    /// The body's index in [`StepImport::bodies`].
    pub index: usize,
    /// The healed part, placed and dressed as the body was.
    pub body: B,
    /// The file face of each of its faces.
    pub face_origin: Vec<u64>,
    /// For each of its faces, the face of the body as read it was (the heal only removes
    /// faces): what a reference to a face of the body as read finds in it.
    pub face_source: Vec<usize>,
}

/// The bodies of an import whose parts the kernel's check healed, in the order of the import's
/// bodies. `B` is the kernel's body.
#[derive(Debug)]
pub struct ImportHeals<B> {
    bodies: Vec<HealedBody<B>>,
    digest: u64,
}

impl<B> ImportHeals<B> {
    /// The heals of `bodies`, sorted by index, with their digest; `face_count` counts a body's
    /// faces.
    pub fn new(mut bodies: Vec<HealedBody<B>>, face_count: impl Fn(&B) -> usize) -> ImportHeals<B> {
        use std::hash::{Hash, Hasher};
        bodies.sort_by_key(|b| b.index);
        let mut h = std::collections::hash_map::DefaultHasher::new();
        "import heals".hash(&mut h);
        for b in &bodies {
            (b.index, face_count(&b.body), &b.face_origin, &b.face_source).hash(&mut h);
        }
        // Never 0, which says "no heals" to a digest that folds this in.
        ImportHeals { digest: h.finish() | 1, bodies }
    }

    /// The healed body that replaces the import's body `index`, if its part was healed.
    pub fn body(&self, index: usize) -> Option<&HealedBody<B>> {
        self.bodies.binary_search_by_key(&index, |b| b.index).ok().and_then(|i| self.bodies.get(i))
    }

    /// The healed bodies, by index.
    pub fn bodies(&self) -> &[HealedBody<B>] {
        &self.bodies
    }

    /// A digest of what was healed (which bodies, and their faces' file faces). It does not hash
    /// the healed geometry: the heal of a file is the same every time (deterministic, whatever
    /// the threads), and a heal is only ever compared with heals of the same text, so equal heals
    /// of one file have equal digests.
    pub fn digest(&self) -> u64 {
        self.digest
    }

    /// `bodies` (an import's, by index) with the healed ones replaced.
    pub fn apply(&self, bodies: &mut [ImportedBody<B>])
    where
        B: Clone,
    {
        for h in &self.bodies {
            if let Some(b) = bodies.get_mut(h.index) {
                b.body = h.body.clone();
                b.face_origin.clone_from(&h.face_origin);
                b.face_numbers = b.face_numbers.take().and_then(|n| h.face_source.iter().map(|&f| n.get(f).copied()).collect());
            }
        }
    }
}

/// Where a kernel keeps the imports it converted between runs, and who computed them: the
/// application's store (the folder of its cached imports and the model cache's identity), which
/// the kernel asks for bytes by key. Plain bytes in and out, so a build with no kernel names it too.
pub trait ImportStore: Send + Sync {
    /// Who computes what this store keeps: an entry is found only by the same identity.
    fn identity(&self) -> &str;
    /// The bytes kept under `key` (64 lowercase hex digits), if any.
    fn read(&self, key: &str) -> Option<Vec<u8>>;
    /// Keep `bytes` under `key`; a failure is only an import read again next time.
    fn write(&self, key: &str, bytes: &[u8]);
}
