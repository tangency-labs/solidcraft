//! What a file import brought in, as values every kernel's import gives the same: the file's
//! product tree ([`StepNode`], with each product's [`StepMetadata`] and the solids [`LeftOut`]),
//! its warnings by kind and part ([`ImportIssue`], [`IssueKind`]), and how far the checks that run
//! after it are ([`ImportCheckProgress`]). Moved unchanged from solidcore's adapter (`step_in`),
//! which re-exports them; reading a file and checking its parts stay the kernel's.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// One product occurrence in the file's assembly tree.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StepNode {
    pub name: String,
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
    /// The part's name in the file (empty: it has none).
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
