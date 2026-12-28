//! What a file import brought in, as values every kernel's import gives the same: the file's
//! product tree ([`StepNode`], with each product's [`StepMetadata`] and the solids [`LeftOut`]),
//! its warnings by kind and part ([`ImportIssue`], [`IssueKind`], gathered in an [`ImportReport`]),
//! and how far the checks that run after it are ([`ImportCheckProgress`]); the import itself
//! ([`StepImport`], its [`ImportedBody`]s and the [`ImportHeals`] of the parts healed after it)
//! over the kernel's body. Moved unchanged from solidcore's adapter (`step_in`),
//! which re-exports them; reading a file and checking its parts stay the kernel's.

use std::collections::BTreeMap;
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
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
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

/// A value a file states of a part, a placement, a shape or a material, as it writes it, and what
/// the import made of it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FileAttribute {
    /// The part it is of, by the file's name for it; empty when the file says none.
    pub part: String,
    pub on: AttributeOn,
    /// The file's name for the placement it is on ([`AttributeOn::Occurrence`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub occurrence: Option<String>,
    pub name: String,
    /// The name of this one of the attribute's several values.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub component: Option<String>,
    pub class: AttributeClass,
    /// `None`: the file gives none, or none that can be read.
    pub value: Option<AttributeValue>,
    /// A measure's unit, in words; `None` when the file gives none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
    pub fate: AttributeFate,
}

/// What a [`FileAttribute`] is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AttributeOn {
    Part,
    /// One placement of the part.
    Occurrence,
    /// Some of the part's shape, such as a face.
    Shape,
    /// A dimension, a tolerance or a datum.
    Pmi,
    /// Something else in the file.
    Other,
}

/// Whose a [`FileAttribute`] is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AttributeClass {
    /// The user's, or the file does not say.
    User,
    /// Product data: a part number, a revision, a property the file marks as such.
    Pdm,
    /// The writing system's own.
    System,
    /// A value of a material.
    Material,
}

/// A [`FileAttribute`]'s value.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AttributeValue {
    Text(String),
    Integer(i64),
    Real(f64),
    Boolean(bool),
    /// In [`FileAttribute::unit`].
    Measure(f64),
}

/// What an import made of a [`FileAttribute`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AttributeFate {
    /// It is a field of its part's metadata ([`StepNode::metadata`]): the first product of the
    /// tree with that name and metadata, by its place in [`tree_nodes`].
    Metadata(usize),
    /// It is one of the free properties there ([`StepMetadata::properties`]).
    Property(usize),
    /// It is in the material of this body (an index into [`StepImport::bodies`]).
    Material(usize),
    /// It is nowhere in the import.
    Unused(AttributeUnused),
}

/// Why a [`FileAttribute`] is nowhere in the import.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AttributeUnused {
    /// Its part is no component: the file does not place it, or it has no body.
    NoComponent,
    /// Its part has no body to give the material to.
    NoBody,
    /// Only texts are read as a part's properties.
    NotText,
    /// It is on a placement, a dimension or something else that keeps no properties.
    NotOnAPart,
    /// The file gives no value.
    NoValue,
    /// Its value is of a kind that is not read, or one of more than the reader looks at.
    NotRead,
    /// Its part has another value of that name, which is kept.
    OtherValueKept,
    /// Its name is one of the design's own metadata.
    ReservedName,
    /// Its name is empty, too long or has a control character.
    NameNotUsable,
    /// Its value is too long, has a control character or is a placeholder.
    ValueNotUsable,
    /// Its part has as many properties as one keeps.
    TooMany,
    /// It is a value of a material other than the one name and density a body keeps.
    MaterialValue,
    /// The file states the material in a form that is not read: a designation, or a product the
    /// part is made from.
    MaterialForm,
}

/// The values a file states ([`FileAttribute`]).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct FileAttributes {
    /// The first [`Self::LISTED`] of those in the metadata, of those in a material and of the rest,
    /// and the first [`Self::LISTED_EACH`] of every other fate: a part or a body whose values the
    /// design does not take is named wherever the file has it. In the file's order, and then each
    /// part's own fields. A long text is cut and ends in `…`.
    pub listed: Vec<FileAttribute>,
    /// How many there are of each fate, the listed ones too, in the order of the fates.
    pub counts: Vec<(AttributeFate, usize)>,
}

impl FileAttributes {
    /// How many are listed of those in the metadata, of those in a material, and of the rest.
    pub const LISTED: usize = 100;
    /// How many are listed of each fate past that, up to [`Self::LISTED_MOST`] of the three kinds
    /// each.
    pub const LISTED_EACH: usize = 4;
    /// The most that are listed of a kind.
    pub const LISTED_MOST: usize = 5000;
}

/// The products of an import's `tree`, each before those it holds, in the file's order.
pub fn tree_nodes(tree: &[StepNode]) -> Vec<&StepNode> {
    let mut out = Vec::new();
    let mut pending: Vec<&StepNode> = tree.iter().rev().collect();
    while let Some(node) = pending.pop() {
        out.push(node);
        pending.extend(node.children.iter().rev());
    }
    out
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

    fn with_checks(&self, found: &[ImportIssue]) -> ImportReport<C> {
        let mut issues = self.issues.clone();
        issues.extend(found.iter().cloned());
        ImportReport {
            parts: self.parts,
            solids: self.solids,
            issues,
            single_root: self.single_root,
            split_edges: self.split_edges,
            checks: C::default(),
        }
    }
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
    /// The attributes, part numbers and material values the file states, each with what the
    /// import made of it. For a read of one body, those of its part alone.
    pub attributes: FileAttributes,
}

/// A body read from a STEP file. `B` is the kernel's body.
#[derive(Clone, Debug)]
pub struct ImportedBody<B> {
    /// Immutable STEP source item, scoped to its embedded payload.
    pub source_item: u64,
    /// Original STEP face entity of each kernel face, including seam pieces.
    pub face_origin: Vec<u64>,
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
