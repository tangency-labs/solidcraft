//! File exchange helpers ([`Exchange`]) that the application's own writers use beside a kernel's
//! import and export: the text of a STEP string, and a record written as STEP. And the STEP
//! crossing ([`StepCrossing`]) a kernel built outside this tree uses to take and give bodies when
//! it cannot read or write the record itself. The records are
//! the body format (`solidcore_record::brep::Brep`). CADIR (cadmpeg's neutral CAD model) is not
//! part of the interface: foreign formats come in through the application's readers and cross to
//! the kernel as records (RFC 0021, `docs/rfcs/0021-cadmpeg-boundary.md`).

use std::sync::{Arc, PoisonError, RwLock};

use solidcore_record::brep::Brep;

pub use solidcore_record::brep::Surface;

use crate::{Backend, BackendError};

/// Why a record could not be written as native STEP geometry.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct StepRefused(pub String);

/// The exchange helpers of one kernel ([`crate::OpKind::Exchange`]).
pub trait Exchange: Backend {
    /// `text` as a STEP string literal: quoted, with its quotes and backslashes escaped and the
    /// characters outside STEP's basic set written as its escapes.
    fn step_string(&self, text: &str) -> String;
    /// A record's solids and sheets as STEP part 21, using parameter surfaces for faces selected
    /// by `use_form`, for exchange formats that cannot represent those analytic surface kinds.
    /// Non-finite geometry is refused.
    fn step_brep_with_forms(&self, record: &Brep, name: &str, use_form: fn(&Surface) -> bool) -> Result<String, StepRefused>;
}

/// The record read from and written to STEP, for a kernel built outside this tree that cannot
/// write the record itself ([`crate::HeldKernel::import`], [`crate::HeldBody::export`]): it
/// crosses as STEP instead, as the Open CASCADE experiment does. STEP stays with the kernel we
/// ship (`docs/design/kernel-layer.md` §2), so the router installs that kernel's crossing at start
/// ([`set_step_crossing`]) and an adapter that depends on this crate alone reaches it through
/// [`step_crossing`]. The crossing is lossy where STEP is (a blend's definition, tolerances per
/// edge), and carries no history: the adapter matches ids back by [`RecordMarks`].
pub trait StepCrossing: Send + Sync + 'static {
    /// `record`, one body, written as STEP part 21.
    ///
    /// # Errors
    /// The record does not write (a surface STEP cannot hold, geometry not finite).
    fn write(&self, record: &Brep) -> Result<String, BackendError>;

    /// The one body of `step` as a record in canonical order. A file of no body, or of more than
    /// one, is refused: a body crosses alone.
    ///
    /// # Errors
    /// The file does not read, or does not hold exactly one body.
    fn read(&self, step: &str) -> Result<Brep, BackendError>;

    /// A point on each face and on each edge of `record`, by record index ([`RecordMarks`]),
    /// so a kernel that read the record's STEP can find which of its faces and edges is which.
    ///
    /// # Errors
    /// A face or an edge has no point to give (its geometry does not evaluate).
    fn marks(&self, record: &Brep) -> Result<RecordMarks, BackendError>;
}

/// A point on each face and edge of a record, by record index ([`StepCrossing::marks`]): a point
/// inside each face, clear of its edges, and each edge's point at the middle of its parameter
/// interval, clear of its vertices.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RecordMarks {
    /// Per record face index, a point inside the face.
    pub faces: Vec<[f64; 3]>,
    /// Per record edge index, the point at the middle of the edge.
    pub edges: Vec<[f64; 3]>,
}

static STEP_CROSSING: RwLock<Option<Arc<dyn StepCrossing>>> = RwLock::new(None);

/// Installs the STEP crossing for the whole program ([`StepCrossing`]); the router does this at
/// start, with the crossing of the kernel it ships. A later call replaces it.
pub fn set_step_crossing(crossing: Arc<dyn StepCrossing>) {
    *STEP_CROSSING.write().unwrap_or_else(PoisonError::into_inner) = Some(crossing);
}

/// The STEP crossing the router installed ([`set_step_crossing`]); `None` in a build without one
/// (a kernel that needs it imports nothing then, and solidcore runs the operation, counted).
#[must_use]
pub fn step_crossing() -> Option<Arc<dyn StepCrossing>> {
    STEP_CROSSING.read().unwrap_or_else(PoisonError::into_inner).clone()
}

/// The ids an import gives the record's faces and edges ([`crate::Imported::faces`],
/// [`crate::Imported::edges`]), found from the record's [`RecordMarks`]: `face_at` and `edge_at`
/// name the kernel's face or edge a mark lies on (`None`: none does). Each mark must name one,
/// and no two marks of a kind the same, since the router refuses an import that maps the record
/// other than one to one; this refuses it first, saying which mark failed.
///
/// # Errors
/// [`BackendError::Exchange`]: a mark that names nothing, or two that name the same id.
pub fn ids_from_marks(
    marks: &RecordMarks,
    mut face_at: impl FnMut([f64; 3]) -> Option<u64>,
    mut edge_at: impl FnMut([f64; 3]) -> Option<u64>,
) -> Result<(Vec<u64>, Vec<u64>), BackendError> {
    fn ids(what: &str, points: &[[f64; 3]], at: &mut dyn FnMut([f64; 3]) -> Option<u64>) -> Result<Vec<u64>, BackendError> {
        let mut seen = std::collections::BTreeMap::new();
        let mut out = Vec::with_capacity(points.len());
        for (i, &p) in points.iter().enumerate() {
            let id = at(p).ok_or_else(|| BackendError::Exchange(format!("STEP crossing: record {what} {i} lies on none of the kernel's {what}s")))?;
            if let Some(other) = seen.insert(id, i) {
                return Err(BackendError::Exchange(format!("STEP crossing: record {what}s {other} and {i} both lie on the kernel's {what} {id}")));
            }
            out.push(id);
        }
        Ok(out)
    }
    Ok((ids("face", &marks.faces, &mut face_at)?, ids("edge", &marks.edges, &mut edge_at)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn marks() -> RecordMarks {
        RecordMarks { faces: vec![[0.0, 0.0, 1.0], [0.0, 0.0, -1.0]], edges: vec![[1.0, 0.0, 0.0]] }
    }

    /// Each mark names the kernel's item it lies on, in record order.
    #[test]
    fn marks_give_the_kernels_ids_in_record_order() {
        let ids = ids_from_marks(&marks(), |p| Some(if p[2] > 0.0 { 7 } else { 3 }), |_| Some(11)).unwrap();
        assert_eq!(ids, (vec![7, 3], vec![11]));
    }

    /// A mark on nothing, or two marks on one item, refuse the import, naming the marks.
    #[test]
    fn a_mark_on_nothing_or_two_on_one_item_refuse() {
        let none = ids_from_marks(&marks(), |p| Some(if p[2] > 0.0 { 7 } else { 3 }), |_| None).unwrap_err();
        assert!(none.to_string().contains("record edge 0 lies on none"), "{none}");
        let twice = ids_from_marks(&marks(), |_| Some(1), |_| Some(2)).unwrap_err();
        assert!(twice.to_string().contains("record faces 0 and 1 both lie on the kernel's face 1"), "{twice}");
    }

    /// The crossing installed is the one read back.
    #[test]
    fn the_installed_crossing_is_the_one_read_back() {
        #[derive(Debug)]
        struct Refuses;
        impl StepCrossing for Refuses {
            fn write(&self, _: &Brep) -> Result<String, BackendError> {
                Err(BackendError::Exchange("no writer".into()))
            }
            fn read(&self, _: &str) -> Result<Brep, BackendError> {
                Err(BackendError::Exchange("no reader".into()))
            }
            fn marks(&self, _: &Brep) -> Result<RecordMarks, BackendError> {
                Ok(RecordMarks::default())
            }
        }
        set_step_crossing(Arc::new(Refuses));
        let got = step_crossing().expect("installed");
        assert_eq!(got.read("").unwrap_err().to_string(), "no reader");
    }
}

/// What a body stored in its design file holds of its exact geometry (`Body::stored_geometry`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StoredGeometry {
    /// Names the shape: every copy of it, placed or not, gives the same.
    pub id: usize,
    /// Whether its record is in memory.
    pub loaded: bool,
    /// What it takes in the file, unpacked.
    pub stored_bytes: usize,
    /// How often it was decoded since the design was opened, for its display or to be loaded.
    pub decoded: u64,
}
