//! The closest points of two faces, from an application's numbers: each face's projection is a
//! closure over `[x, y, z]`. The settling is the kernel's
//! ([`solidcore::geom::closest_pair::settle`]); ops converts the numbers and passes them on.

use solidcore::geom::closest_pair;
use solidcore::Vec3;

/// `v` as the kernel's vector.
fn vec3([x, y, z]: [f64; 3]) -> Vec3 {
    Vec3::new(x, y, z)
}

/// The closest points `(distance, p on a, q on b)` reached from `start`, going back and forth
/// between the faces' projections until they stop moving (within `1e-12 · scale`)
/// ([`closest_pair::settle`]). `None` when a projection fails or the distance is not finite.
#[must_use]
pub fn settle(
    mut project_a: impl FnMut([f64; 3]) -> Option<[f64; 3]>,
    mut project_b: impl FnMut([f64; 3]) -> Option<[f64; 3]>,
    start: [f64; 3],
    scale: f64,
) -> Option<(f64, [f64; 3], [f64; 3])> {
    let (d, p, q) = closest_pair::settle(
        |x| project_a([x.x, x.y, x.z]).map(vec3),
        |x| project_b([x.x, x.y, x.z]).map(vec3),
        vec3(start),
        scale,
    )?;
    Some((d, [p.x, p.y, p.z], [q.x, q.y, q.z]))
}
