//! The router's cap check after a split ([`has_cap_at`]), as `solidcraft_kernel::splitface`: the
//! rest of the module is solidcore's adapter's, re-exported under the path it always had. The
//! check runs on the kernel [`crate::which`] names for queries; solidcore's stays the one
//! implementation, and the stub build keeps its stand-in (`stub::body::splitface`).

pub use solidcraft_kernel_solidcore::splitface::*;

/// The router's own of the module's operations, in place of the adapter's.
pub use crate::{
    face_split_extended, face_split_if_on_face, split_at_facing_side, split_body, split_body_by_faces, split_body_by_sheet_where_it_cuts,
    split_faces, split_faces_where_crossed, split_faces_with_map,
};

/// Not given out: the router has no facade for it, and the app needs none.
#[allow(unused_imports, hidden_glob_reexports)]
use solidcraft_kernel_solidcore::splitface::face_split_extended_with;

use solidcraft_kernel_api::OpKind;
use solidcraft_kernel_api::record::Plane;

use crate::{Body, Which, which};

/// Whether `body` has a planar face square to `plane`'s normal at `height` along it (a prism's
/// cap there), by the body's own tolerance never over a quarter of `span`.
#[must_use]
pub fn has_cap_at(body: &Body, plane: &Plane, height: f64, span: f64) -> bool {
    match which(OpKind::Query) {
        Which::Solidcore => solidcraft_kernel_solidcore::splitface::has_cap_at(body, plane, height, span),
    }
}
