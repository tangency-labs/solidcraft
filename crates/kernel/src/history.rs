//! The router's body history, as `solidcraft_kernel::history`: the record's history types, the
//! faces each edge separates, and what a history needs a body for ([`BodyHistory`]). The build
//! with solidcore names solidcore's own trait, the one its operations write histories with; the
//! build without it has the same trait over its own bodies.

pub use solidcraft_kernel_api::history::edge_faces;
pub use solidcraft_kernel_api::record::brep::history::{Change, EdgeOrigin, EdgeProv, FaceOrigin, FaceProv, History, Side};
#[cfg(feature = "solidcore")]
pub use solidcraft_kernel_solidcore::history::BodyHistory;

#[cfg(not(feature = "solidcore"))]
use crate::{Body, FaceSource, KernelError, Result};

/// What a [`History`] needs a body for, as solidcore's adapter has it.
#[cfg(not(feature = "solidcore"))]
pub trait BodyHistory {
    /// The history of an operation that keeps every face and edge of its one operand in place
    /// (a rigid move, a rebuild that keeps the topology's order).
    fn identity(body: &Body) -> History;
    /// Check that this history describes `result` made from `operands`: one entry per face and
    /// edge, and every origin within its operand's faces and edges.
    ///
    /// # Errors
    /// The history does not describe them.
    fn check(&self, result: &Body, operands: &[&Body]) -> Result<()>;
    /// The result's face sources, carried from its operands' through this history. The stub
    /// build's bodies keep no face sources, so every face has none.
    fn face_sources(&self, operands: &[&Body]) -> Vec<Option<FaceSource>>;
}

#[cfg(not(feature = "solidcore"))]
impl BodyHistory for History {
    fn identity(body: &Body) -> History {
        let topology = body.topology();
        solidcraft_kernel_api::history::identity(body.face_count(), (0..topology.edge_count()).map(|edge| topology.edge_faces(edge)))
    }

    fn check(&self, result: &Body, operands: &[&Body]) -> Result<()> {
        let counts: Vec<(usize, usize)> = operands.iter().map(|b| (b.face_count(), b.edge_count())).collect();
        self.check_counts((result.face_count(), result.edge_count()), &counts).map_err(|e| KernelError::Failed(e.to_string()))
    }

    fn face_sources(&self, _operands: &[&Body]) -> Vec<Option<FaceSource>> {
        solidcraft_kernel_api::history::carried_sources(self, |_, _| None)
    }
}
