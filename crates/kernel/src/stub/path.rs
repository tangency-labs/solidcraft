//! The stub build's sweep path searches, as the solidcore build's `solidcraft_kernel::path_nearest`
//! and `path_plane_normal`: both read the path as a kernel's sweep does, so neither is answered.

use solidcraft_kernel_api::Vec3;

use super::unanswered;
use crate::PathSeg;

/// Which segment of `path` holds the point nearest `q`, and how far along it: `None` in the stub
/// build, as for a path with no segments, since the search is the kernel's sweep's own.
pub fn path_nearest(_path: &[PathSeg], _q: Vec3) -> Option<(usize, f64)> {
    unanswered("path_nearest", None)
}

/// The unit normal of a plane the whole path lies in: `None` in the stub build, as for a path that
/// leaves every plane, since the kernel decides it.
pub fn path_plane_normal(_path: &[PathSeg], _tol: f64) -> Option<Vec3> {
    unanswered("path_plane_normal", None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn neither_path_search_is_answered() {
        let path = [PathSeg::Line { a: Vec3::new(0.0, 0.0, 0.0), b: Vec3::new(1.0, 0.0, 0.0) }];
        assert_eq!(path_nearest(&path, Vec3::new(0.5, 0.0, 0.0)), None);
        assert_eq!(path_plane_normal(&path, 1e-6), None);
    }
}
