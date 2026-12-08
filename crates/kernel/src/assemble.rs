//! The router's bodies built face by face ([`solidcraft_kernel_api::assembly`]), as
//! `solidcraft_kernel::assemble`: a feature that rebuilds part of a body from its own topology (an
//! emboss on a cylinder, a raised band) takes the body's record apart into an [`Assembly`], edits
//! it, and hands it to the kernel, which finishes it into a record and makes the body.

use solidcraft_kernel_api::{Modelling, OpKind};

/// The assembly and its plain edits: kernel-api's, which every build has.
pub use solidcraft_kernel_api::assembly::{AEdge, AFace, AUse, Assembly, AssemblyError, Finished};
use solidcraft_kernel_api::record::brep::history::FaceProv;

use crate::{Body, Result, Which, which};
use solidcraft_kernel_solidcore::backend::Solidcore;

/// The body `assembly` builds, with the history over the one operand `from` whose faces are
/// `faces` (in the assembly's face order, taken-away faces skipped): each kept edge the operand
/// edge it is, each re-made one the operand edges it is a piece of, each new one where its two
/// faces meet. Its faces and edges are numbered as its record's.
///
/// # Errors
/// The kernel's refusal: an assembly it cannot finish (a face whose boundary is not on its
/// surface, an edge use with no pcurve), or a history with fewer faces than the body.
pub fn body_with_history(assembly: &Assembly, from: &Body, faces: Vec<FaceProv>) -> Result<Body> {
    match which(OpKind::Assemble) {
        Which::Solidcore => Solidcore.assemble(assembly, Some((from, faces))),
    }
}

/// The body `assembly` builds, with no history.
///
/// # Errors
/// As [`body_with_history`].
pub fn body(assembly: &Assembly) -> Result<Body> {
    match which(OpKind::Assemble) {
        Which::Solidcore => Solidcore.assemble(assembly, None),
    }
}
