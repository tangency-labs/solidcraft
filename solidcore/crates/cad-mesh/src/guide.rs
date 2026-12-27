//! Display paths on a body's faces, as an application asks its kernel to mesh them
//! ([`DisplayGuide`]), and the mesh with the paths evaluated ([`GuidedMesh`]). Moved unchanged from
//! `solidcore-tess` (`mesher::guided`), which re-exports them.

use crate::Mesh;
use cad_values::Vec3;

/// A display station with either intrinsic surface coordinates or an exact
/// existing CAD edge identity and original parameter. No authored topology.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DisplayGuidePoint {
    /// A point in the face's interior parameters.
    Surface([f64; 2]),
    /// A shared point on an existing boundary edge.
    Edge {
        /// Index in the body's edge table.
        edge: u32,
        /// Parameter in the edge's original interval.
        parameter: f64,
    },
}
/// One continuous display path on one native face. Adjacent pieces use the same
/// edge identity/parameter at their shared end.
#[derive(Clone, Debug)]
pub struct DisplayGuide {
    /// Index in the body's face table.
    pub face: u32,
    /// Ordered stations of the continuous path.
    pub points: Vec<DisplayGuidePoint>,
}
/// A display mesh with its qualified guide polylines.
pub struct GuidedMesh {
    /// The skin mesh whose triangle sides contain the guides.
    pub mesh: Mesh,
    /// Evaluated paths in input order.
    pub guides: Vec<Vec<Vec3>>,
}
