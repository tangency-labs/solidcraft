//! The stub build's analytic surfaces of a record's faces, as `solidcraft_kernel::offset` in the
//! solidcore build: the values and the record's own face edges are kernel-api's; which surface a
//! face lies on, with its outward side, needs a kernel and is not answered.

/// The analytic surface a face lies on, with its outward side, and the record edges each face
/// uses: kernel-api's, which every build has.
pub use solidcraft_kernel_api::brep_values::{Surf, face_edges};
use solidcraft_kernel_api::record::brep::Brep;

use super::unanswered;

/// What surface face `face` of the record `b` lies on: `None` in the stub build, as for a
/// free-form face, since the outward side of a face needs a kernel's reading of its form.
pub fn surf_of(_b: &Brep, _face: usize) -> Option<Surf> {
    unanswered("offset::surf_of", None)
}
