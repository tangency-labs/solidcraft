//! Imports kept as B-rep records instead of STEP text, as values: what a file read through
//! cadmpeg's neutral model becomes ([`ImportRecords`], its [`RecordBody`]s and [`RecordMesh`]es),
//! shared between designs ([`SharedRecords`]), and the cache of its digest ([`RecordsDigest`]).
//! Moved unchanged from solidcore's adapter (`step_in::records`), which re-exports them; making
//! the bodies from the records and computing the digest (the records' serialised form, hashed)
//! stay the kernel's.
//!
//! The records are saved in the design. They come back from a file, so reading them refuses more
//! bodies than an import makes ([`MAX_BODIES`]) before any is kept.

use std::sync::{Arc, OnceLock};

use serde::{Deserialize, Serialize};
use solidcore_record::brep::Brep;

use crate::import::{ImportIssue, StepNode};
use crate::look::Paint;

/// Deepest assembly nesting an import follows.
pub const MAX_ASSEMBLY_DEPTH: usize = 32;
/// Most body instances in one import: every placed copy counts, a mesh body as much as a solid.
/// As many as a design places (the STEP reader's `MAX_VISITS`, and the document's own placement
/// limit), so an assembly a design can hold is not cut short as it is read (#32276).
pub const MAX_BODIES: usize = 100_000;
/// Most product occurrences and mapped representations an import visits (a shared sub-assembly
/// used twice at every level would otherwise grow exponentially).
pub const MAX_VISITS: usize = 100_000;

/// Hash, serialised byte length and SHA-256 digest of [`ImportRecords`], computed once by the
/// kernel ([`ImportRecords::digest_with`]).
#[derive(Clone, Debug)]
pub struct RecordsDigest {
    /// `DefaultHasher` hash of the serialised JSON string (matching `text_key` and `step_text_digest`).
    pub hash: u64,
    /// Exact UTF-8 byte length of the serialised JSON string.
    pub bytes: usize,
    /// Lowercase hex SHA-256 of the serialised JSON bytes (matching `payload_digest`).
    pub sha256: String,
}

/// An import kept as records.
#[derive(Debug, Serialize, Deserialize)]
pub struct ImportRecords {
    /// The bodies, in the file's order. Reading records refuses more than an import makes
    /// (`bounded_bodies`).
    #[serde(deserialize_with = "bounded_bodies")]
    pub bodies: Vec<RecordBody>,
    /// The file's product tree; its nodes' `bodies` index [`ImportRecords::bodies`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tree: Vec<StepNode>,
    /// What the file's reader could not bring over.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    /// The program that wrote the file, when it says.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub system: String,
    /// Records already canonicalised by SolidCraft's own kernel (such as a linked design's
    /// evaluated bodies): validated structurally and geometrically and restored directly with
    /// the kernel's `Body::from_record` without an SMLib round-trip, keeping exact face numbering.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub native: bool,
    /// The hash, byte length and SHA-256 of the serialised form, once the kernel computed them.
    #[serde(skip)]
    digest: OnceLock<RecordsDigest>,
}

/// One evaluated B-rep body packaged directly as an import record (no STEP round-trip), over the
/// kernel's body.
pub struct NativeRecordBody<'a, B> {
    pub name: String,
    pub body: &'a B,
    /// Unresolved import or repair defects associated with this body, forwarded into the packed
    /// import records so `document.inspect` and feature warnings retain them across insert,
    /// update, and cold reload.
    pub issues: Vec<ImportIssue>,
}

impl Clone for ImportRecords {
    fn clone(&self) -> Self {
        Self {
            bodies: self.bodies.clone(),
            tree: self.tree.clone(),
            warnings: self.warnings.clone(),
            system: self.system.clone(),
            native: self.native,
            digest: OnceLock::new(),
        }
    }
}

impl PartialEq for ImportRecords {
    fn eq(&self, other: &Self) -> bool {
        self.bodies == other.bodies
            && self.tree == other.tree
            && self.warnings == other.warnings
            && self.system == other.system
            && self.native == other.native
    }
}

impl ImportRecords {
    pub fn new(bodies: Vec<RecordBody>, tree: Vec<StepNode>, warnings: Vec<String>, system: String) -> Self {
        Self { bodies, tree, warnings, system, native: false, digest: OnceLock::new() }
    }

    /// Clear any cached serialised digest after mutating fields of `self`.
    pub fn invalidate_digest(&mut self) {
        self.digest.take();
    }

    /// The records' digest: the one kept, else what `compute` makes of the records, kept for the
    /// next call until [`ImportRecords::invalidate_digest`]. Computing it is the kernel's (it
    /// hashes the records' serialised form); a failed computation keeps nothing.
    pub fn digest_with<E>(&self, compute: impl FnOnce(&Self) -> Result<RecordsDigest, E>) -> Result<&RecordsDigest, E> {
        if let Some(d) = self.digest.get() {
            return Ok(d);
        }
        let computed = compute(self)?;
        Ok(self.digest.get_or_init(|| computed))
    }

    /// Product tree with `bodies` kept as record indices into [`Self::bodies`] and each node's
    /// `items` populated from `copy_of.unwrap_or(k)`. Stored in `FeatureKind::Import::components`
    /// so record-indexed features distinguish themselves from legacy dense-indexed trees saved
    /// when a record failed to rebuild.
    pub fn component_tree(&self) -> Vec<StepNode> {
        fn fill(nodes: &[StepNode], bodies: &[RecordBody]) -> Vec<StepNode> {
            nodes
                .iter()
                .map(|n| {
                    let items = n.bodies.iter().map(|&k| bodies.get(k).and_then(|r| r.copy_of).unwrap_or(k) as u64).collect();
                    StepNode {
                        name: n.name.clone(),
                        occurrence: n.occurrence.clone(),
                        transform: n.transform,
                        metadata: n.metadata.clone(),
                        bodies: n.bodies.clone(),
                        items,
                        left_out: n.left_out.clone(),
                        children: fill(&n.children, bodies),
                    }
                })
                .collect()
        }
        fill(&self.tree, &self.bodies)
    }
}

/// Shared [`ImportRecords`] whose equality short-circuits on [`Arc::ptr_eq`]: `ImportRecords`
/// holds floating-point geometry (`!Eq`), so `Arc::eq` cannot specialize on pointer identity and
/// would otherwise walk every NURBS control point and triangle on every document comparison.
/// Serialises identically to [`ImportRecords`].
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SharedRecords(pub Arc<ImportRecords>);

impl SharedRecords {
    pub fn new(records: ImportRecords) -> Self {
        Self(Arc::new(records))
    }

    pub fn as_arc(&self) -> &Arc<ImportRecords> {
        &self.0
    }

    pub fn ptr_eq(a: &Self, b: &Self) -> bool {
        Arc::ptr_eq(&a.0, &b.0)
    }
}

impl PartialEq for SharedRecords {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0) || *self.0 == *other.0
    }
}

impl std::ops::Deref for SharedRecords {
    type Target = ImportRecords;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl From<Arc<ImportRecords>> for SharedRecords {
    fn from(records: Arc<ImportRecords>) -> Self {
        Self(records)
    }
}

impl From<ImportRecords> for SharedRecords {
    fn from(records: ImportRecords) -> Self {
        Self(Arc::new(records))
    }
}

/// One body of an import kept as records.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RecordBody {
    /// The body's own name, else its product's.
    pub name: String,
    /// Product names from the root to the part that holds the body.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub path: Vec<String>,
    /// The name of the occurrence that holds it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instance: Option<String>,
    /// Surface colour, linear RGB in 0..1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<[f32; 3]>,
    /// How the file shows it beyond its colour: its opacity, the colour's name, and the faces with
    /// colours of their own, each `face` being the file's face (a value of `face_origin`), not the
    /// body's face, as a STEP import's paint is before its body is made.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paint: Option<Paint>,
    /// The file hides it: the design starts with it hidden.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
    /// Where the record goes (column-major 4 × 4, millimetres), when not where it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placement: Option<[[f64; 4]; 4]>,
    /// The record, in its own coordinates; none for a copy ([`RecordBody::copy_of`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub brep: Option<Brep>,
    /// The file's face of each of the record's faces (an index the file's reader names it by);
    /// none for a copy.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub face_origin: Vec<u64>,
    /// The body as triangles, for a part the file gives as triangles alone (an AP242 tessellated
    /// part): a mesh body, as STL and 3MF bring in, in place of a record.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mesh: Option<RecordMesh>,
    /// Another placement of an earlier body of the import (its index), as an assembly that uses
    /// one part twice places it twice: this body is that one's record, faces and sheet, placed by
    /// its own `placement`, and the same part to the design (its faces are that body's). Its own
    /// `brep`, `face_origin` and `sheet` are not used.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub copy_of: Option<usize>,
    /// No closed shell: a surface body.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub sheet: bool,
    /// Faces built with Certify geometry off, as indices in this body's face order. The next read
    /// takes their stated bounds. Empty when every face was proved. A copy ([`RecordBody::copy_of`])
    /// leaves this empty and keeps the original body's list. Older records omit it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unchecked_faces: Vec<usize>,
}

/// A mesh body's triangles: vertex positions (millimetres, in the body's own coordinates) and
/// triangles of zero-based vertex indices, in the file's winding.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RecordMesh {
    pub positions: Vec<[f64; 3]>,
    pub triangles: Vec<[u32; 3]>,
}

/// [`ImportRecords::bodies`] as read, refused at the first body past [`MAX_BODIES`], which
/// the kernel's import of them refuses in any case. A body takes a dozen bytes of text and over 500 in
/// memory, so records of millions of tiny bodies, small once compressed in a design, would
/// otherwise take tens of gigabytes before any check ran. Only this list is bounded as it is read.
/// The other lists of records cost what parsing their JSON costs.
fn bounded_bodies<'de, D: serde::Deserializer<'de>>(deserializer: D) -> std::result::Result<Vec<RecordBody>, D::Error> {
    struct Bodies;
    impl<'de> serde::de::Visitor<'de> for Bodies {
        type Value = Vec<RecordBody>;
        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            write!(f, "a list of at most {} bodies", MAX_BODIES)
        }
        fn visit_seq<A: serde::de::SeqAccess<'de>>(self, mut seq: A) -> std::result::Result<Vec<RecordBody>, A::Error> {
            let mut bodies = Vec::new();
            while let Some(body) = seq.next_element::<RecordBody>()? {
                if bodies.len() == MAX_BODIES {
                    return Err(serde::de::Error::custom(format!("an import of more than {} bodies", MAX_BODIES)));
                }
                bodies.push(body);
            }
            // The list keeps no spare room, so it takes the memory of its bodies and no more (a
            // design reader bounds the bodies it keeps by their count).
            bodies.shrink_to_fit();
            Ok(bodies)
        }
    }
    deserializer.deserialize_seq(Bodies)
}
