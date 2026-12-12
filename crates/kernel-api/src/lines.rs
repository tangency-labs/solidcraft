//! Where lines meet ([`Lines`]), general to any kernel: the parameters at which two lines come
//! closest, and the parameter at which a line crosses a plane. Each answer is the kernel's solve,
//! with the kernel's own tolerance for lines that run parallel; a caller reads the answer, not
//! why there is none.

use crate::Backend;

/// A kernel's line solves.
pub trait Lines: Backend {
    /// The parameters `(t, s)` of the closest points of the lines `p + t·u` and `q + s·v`.
    /// `None` for a direction of no length, or lines that run parallel, each within the kernel's
    /// tolerance.
    fn line_line_closest(&self, p: [f64; 3], u: [f64; 3], q: [f64; 3], v: [f64; 3]) -> Option<(f64, f64)>;

    /// The parameter `t` at which the line `p + t·u` crosses the plane through `o` with normal
    /// `n` (of any length but none). `None` for a direction or normal of no length, or a line that
    /// runs along the plane, each within the kernel's tolerance.
    fn line_plane_crossing(&self, p: [f64; 3], u: [f64; 3], o: [f64; 3], n: [f64; 3]) -> Option<f64>;
}
