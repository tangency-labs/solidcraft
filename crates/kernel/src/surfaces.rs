//! The router's offset of faces picked by index ([`offset_faces`]), as
//! `solidcraft_kernel::surfaces`: the rest of the module is solidcore's adapter's, re-exported
//! under the path it always had. This is not the body's face offset ([`crate::offset_faces`],
//! the faces nearest some points moved along their normals with their neighbours following): it
//! offsets the faces picked by index on their own and stitches the offsets within a tolerance.
//! solidcore's version stays the one implementation, and the stub build keeps its stand-in
//! (`stub::body::surfaces`).

pub use solidcraft_kernel_solidcore::surfaces::*;

use crate::{Body, Result};

/// The faces `picked` of `body` (indices in its face order) offset one by one, each onto its
/// surface's offset by `distance` along its normal, and stitched where their offsets meet within
/// `tolerance` (neighbours meeting smoothly stay joined; across a sharp edge they come apart). A
/// distance of zero copies the faces. Each face is the offset of the one it came from.
///
/// # Errors
/// The kernel's refusal (a face it cannot offset, offsets it cannot stitch).
pub fn offset_faces(body: &Body, picked: &[usize], distance: f64, tolerance: f64) -> Result<Body> {
    let _ = crate::which(solidcraft_kernel_api::OpKind::OffsetFaces);
    solidcraft_kernel_solidcore::surfaces::offset_faces(body, picked, distance, tolerance)
}
