//! Where lines meet, from an application's numbers: the parameters at which two lines come
//! closest and the parameter at which a line crosses a plane. The answers are the kernel's
//! ([`solidcore::geom::line_query`]); ops converts the numbers and passes them on.

use solidcore::geom::line_query;
use solidcore::Vec3;

/// `v` as the kernel's vector.
fn vec3([x, y, z]: [f64; 3]) -> Vec3 {
    Vec3::new(x, y, z)
}

/// The parameters `(t, s)` of the closest points of the lines `p + t·u` and `q + s·v`
/// ([`line_query::closest_params`]). `None` for a direction of no length, lines that run
/// parallel, or a crossing that fails.
#[must_use]
pub fn closest_params(p: [f64; 3], u: [f64; 3], q: [f64; 3], v: [f64; 3]) -> Option<(f64, f64)> {
    line_query::closest_params(vec3(p), vec3(u), vec3(q), vec3(v))
}

/// The parameter `t` at which the line `p + t·u` crosses the plane through `o` with normal `n`
/// ([`line_query::plane_crossing`]). `None` for a direction or normal of no length, or a line
/// that runs along the plane.
#[must_use]
pub fn plane_crossing(p: [f64; 3], u: [f64; 3], o: [f64; 3], n: [f64; 3]) -> Option<f64> {
    line_query::plane_crossing(vec3(p), vec3(u), vec3(o), vec3(n))
}
