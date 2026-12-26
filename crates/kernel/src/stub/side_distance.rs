//! The stub build's `Body::side_distances`: refused, as every measure of a body's faces.

use solidcraft_kernel_api::SideDistance;
use solidcraft_kernel_api::record::Vec3;

use super::body::{Body, refused};
use crate::Result;

impl Body {
    /// The distance from each of `points` to the body's faces, with its side.
    ///
    /// # Errors
    /// Always, in the stub build.
    pub fn side_distances(&self, _points: &[Vec3], _aside: f64) -> Result<Vec<Option<SideDistance>>> {
        refused("distances with a side")
    }
}
