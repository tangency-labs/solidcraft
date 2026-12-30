//! The router's offset of faces picked by index ([`offset_faces`]), as
//! `solidcraft_kernel::surfaces`: the rest of the module is solidcore's adapter's, re-exported
//! under the path it always had. This is not the body's face offset ([`crate::offset_faces`],
//! the faces nearest some points moved along their normals with their neighbours following): it
//! offsets the faces picked by index on their own and stitches the offsets within a tolerance.
//! solidcore's version stays the one implementation, and the stub build keeps its stand-in
//! (`stub::body::surfaces`). [`emboss_slab_under`] is solidcore's too, marked here with the family
//! its result belongs to.

pub use solidcraft_kernel_solidcore::surfaces::*;

use crate::{Body, Result};
use solidcraft_kernel_api::refusals::NoCroppedSlab;
use solidcraft_kernel_api::{Plane, Region2, Vec3};
use solidcraft_kernel_solidcore::adopt;

/// The faces `picked` of `body` (indices in its face order) offset one by one, each onto its
/// surface's offset by `distance` along its normal, and stitched where their offsets meet within
/// `tolerance` (neighbours meeting smoothly stay joined; across a sharp edge they come apart). A
/// distance of zero copies the faces. Each face is the offset of the one it came from.
/// Asked first of the kernel holding the body when the route asks it for face offsets
/// ([`solidcraft_kernel_api::HeldKernel::offset_surface`], the faces named by its ids), else
/// solidcore's. Faces that share no edge and whose offsets land on each other are put side by side
/// by solidcore's; another kernel leaves them apart too, or refuses them.
///
/// # Errors
/// The kernel's refusal (a face it cannot offset, offsets it cannot stitch).
pub fn offset_faces(body: &Body, picked: &[usize], distance: f64, tolerance: f64) -> Result<Body> {
    let op = solidcraft_kernel_api::OpKind::OffsetFaces;
    let ask = |k: &dyn solidcraft_kernel_api::HeldKernel, h: &dyn solidcraft_kernel_api::HeldBody| {
        k.offset_surface(h, &adopt::face_ids(body, k.backend().0, picked)?, distance, tolerance)
    };
    if let Some(made) = crate::modelling::held_as(body, op, ask, |made| adopt::made_from(made, body)) {
        return made;
    }
    let _ = crate::which(op);
    crate::held_kernel::reran(op.name(), || solidcraft_kernel_solidcore::surfaces::offset_faces(body, picked, distance, tolerance))
}

/// The slab between offsets `lo` and `hi` of the part of face `face` of `body` under the
/// `regions` ([`solidcraft_kernel_solidcore::surfaces::emboss_slab_under`]). Its sheet is an
/// offset of the face's pieces, made inside solidcore's adapter where no routed operation marks
/// it, so it is marked with the offset family here ([`crate::result_versions::mark_family`]), as
/// the whole face's offset ([`offset_faces`]) is: an Emboss saved with the cropped slab names the
/// offset number, and a build whose offset makes another slab evaluates it again.
///
/// # Errors
/// Those of the adapter's function.
pub fn emboss_slab_under(
    body: &Body,
    face: usize,
    at: Vec3,
    plane: &Plane,
    regions: &[Region2],
    lo: f64,
    hi: f64,
) -> Result<std::result::Result<Body, NoCroppedSlab>> {
    crate::result_versions::mark_family(crate::result_versions::Family::Offset);
    crate::held_kernel::only_solidcore(&[body], solidcraft_kernel_api::OpKind::OffsetFaces.name())?;
    solidcraft_kernel_solidcore::surfaces::emboss_slab_under(body, face, at, plane, regions, lo, hi)
}
