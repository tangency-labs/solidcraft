//! Join, cut and intersect closed meshes ([`solidcore::mesh_combine`]) under the calling thread's
//! cancellation, with portable record vectors.

use solidcore::mesh_combine as kernel;
use solidcore_record::Vec3;

pub use kernel::{CombineError, Operation, MOST_TRIANGLES};

/// The corners and triangles of a combined mesh, and the number of edges it touches itself along
/// ([`kernel::Combined::touching`]).
pub type Triangles = (Vec<Vec3>, Vec<[u32; 3]>, usize);

/// Combine two closed meshes; no triangles where nothing is left.
///
/// # Errors
/// What [`kernel::combine`] refuses.
pub fn combine(
    first: (&[Vec3], &[[u32; 3]]),
    second: (&[Vec3], &[[u32; 3]]),
    operation: Operation,
) -> Result<Triangles, CombineError> {
    let points = |ps: &[Vec3]| -> Vec<[f64; 3]> { ps.iter().map(|p| [p.x, p.y, p.z]).collect() };
    let made = kernel::combine(
        (&points(first.0), first.1),
        (&points(second.0), second.1),
        operation,
        &mut crate::cancel::is_cancelled,
    )?;
    // Stopped while the result was written: no result.
    if crate::cancel::is_cancelled() {
        return Err(CombineError::Cancelled);
    }
    let positions = made.positions.into_iter().map(Vec3::from).collect();
    Ok((positions, made.triangles, made.touching))
}
