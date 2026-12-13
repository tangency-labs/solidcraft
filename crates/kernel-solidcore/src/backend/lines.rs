//! solidcore's line solves ([`Lines`]): `solidcore_ops::lines`, the kernel's own.

use solidcore_ops::lines;
use solidcraft_kernel_api::Lines;

use super::Solidcore;

impl Lines for Solidcore {
    fn line_line_closest(&self, p: [f64; 3], u: [f64; 3], q: [f64; 3], v: [f64; 3]) -> Option<(f64, f64)> {
        lines::closest_params(p, u, q, v)
    }

    fn line_plane_crossing(&self, p: [f64; 3], u: [f64; 3], o: [f64; 3], n: [f64; 3]) -> Option<f64> {
        lines::plane_crossing(p, u, o, n)
    }
}

#[cfg(test)]
mod tests {
    use solidcraft_kernel_api::Lines;

    use crate::backend::Solidcore;

    /// Skew lines come closest on their common perpendicular, a line crosses a plane where its
    /// distance along the normal is spent, and parallel lines or a line along a plane have none.
    #[test]
    fn lines_meet_where_the_kernel_solves_them() {
        let k = Solidcore;
        assert_eq!(k.line_line_closest([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [2.0, 3.0, 1.0], [0.0, 1.0, 0.0]), Some((2.0, -3.0)));
        assert_eq!(k.line_line_closest([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [2.0, 0.0, 0.0]), None);
        assert_eq!(k.line_plane_crossing([0.0, 0.0, 0.0], [0.0, 0.0, 2.0], [5.0, 5.0, 3.0], [0.0, 0.0, 1.0]), Some(1.5));
        assert_eq!(k.line_plane_crossing([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 3.0], [0.0, 0.0, 1.0]), None);
    }
}
