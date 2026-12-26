//! [`Body::side_distances`]: many points' distances to a body's faces with their sides, solidcore's
//! ([`solidcore_ops::Body::side_distances`]) in parts beside each other.

use solidcore_record::Vec3;
use solidcraft_kernel_api::SideDistance;

use crate::body::ops_failure;
use crate::{Body, KernelError, Result};

/// The fewest points a part holds and the most parts: each part copies the body and makes its
/// search structures once, so more points make longer parts before they make more of them.
const PART: usize = 256;
const PARTS: usize = 32;
/// The most threads the parts run on.
const THREADS: usize = 16;

impl Body {
    /// The distance from each of `points` to the nearest of the body's exact faces, positive on
    /// the side their normals point to ([`SideDistance`]), in order; `None` for a point that could
    /// not be measured. A point more than `aside` (mm) to the side of a free edge of an open body
    /// lies beside it ([`SideDistance::beside`]). For the many points of another body's surface
    /// ([`Body::area_samples`]): in parts on several threads, each on a copy of the body, as the
    /// kernel holds a body for a whole call; the parts depend on the points alone, never on the
    /// threads. Stops with the work over this thread.
    ///
    /// # Errors
    /// [`KernelError::Invalid`] for a coordinate that is not finite and an `aside` that is no
    /// length; [`KernelError::Stopped`] for a stop; [`KernelError::Failed`] for a mesh body and
    /// the kernel's failure.
    pub fn side_distances(&self, points: &[Vec3], aside: f64) -> Result<Vec<Option<SideDistance>>> {
        const WHAT: &str = "distances with a side";
        let form = self.ops_body_result(WHAT, || KernelError::Failed(format!("{WHAT}: a mesh body has no exact faces")))?;
        let (body, order) = &*form;
        let size = points.len().div_ceil(PARTS).max(PART);
        let parts: Vec<&[Vec3]> = points.chunks(size).collect();
        let measured = crate::par::map_on_threads(&parts, THREADS, |part| {
            let xyz: Vec<[f64; 3]> = part.iter().map(|p| [p.x, p.y, p.z]).collect();
            crate::watch::under_stop(|| {
                let (own, order) = body.copy_with_order(order)?;
                own.side_distances(&order, &xyz, aside)
            })
            .map_err(|e| ops_failure(WHAT, e))
        });
        let mut out = Vec::with_capacity(points.len());
        for part in measured {
            let part = part.ok_or_else(|| KernelError::Internal(format!("{WHAT}: a worker failed")))??;
            out.extend(
                part.into_iter().map(|d| d.map(|d| SideDistance { signed: d.signed, foot: Vec3::from(d.foot), face: d.face, beside: d.beside })),
            );
        }
        Ok(out)
    }
}
