//! How far a point stands from a body's faces and on which side of them, as a kernel measures it
//! (the router's `Body::side_distances`).

use cad_values::Vec3;

/// A point's distance to a body's faces, with its side.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SideDistance {
    /// The distance (mm): positive on the side the faces' normals point to, which is outside a
    /// closed body's material, and negative on the other.
    pub signed: f64,
    /// The point of the faces nearest to it.
    pub foot: Vec3,
    /// The face the foot is on, by its index in the body's faces.
    pub face: usize,
    /// The faces end beside the point: its foot is on a free edge, and the point lies further to
    /// the side of the face there than asked for, so nothing of the body lies opposite it.
    pub beside: bool,
}
