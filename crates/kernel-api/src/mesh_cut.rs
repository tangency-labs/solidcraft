//! A mesh body cut by a plane, as plain data: which sides to keep, the contours of the cut and
//! why one stays open. The cut itself is the kernel's (`cut_mesh`).

use crate::record::Vec3;

/// Which sides of the plane a mesh cut keeps.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MeshCutKeep {
    /// The side the plane's normal points to.
    Positive,
    /// The other side.
    Negative,
    /// Both, each as its own body.
    #[default]
    Both,
}

/// Why a contour of a mesh cut gets no cap.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MeshCutOpen {
    /// It is no loop: the mesh is open where the plane meets it.
    Chain,
    /// It ends where more than two contour ends meet.
    Branch,
    /// The triangles along it are wound against each other.
    Winding,
    /// It is a hole, and the outline round it is open.
    Hole,
    /// It touches or crosses itself or another loop, or bounds nothing.
    Unclear,
}

/// One contour of a mesh cut.
#[derive(Clone, Debug, PartialEq)]
pub struct MeshCutRim {
    /// Its points in order. A closed one does not repeat the first.
    pub points: Vec<Vec3>,
    /// The contour is a loop.
    pub closed: bool,
    /// Why it was left open where caps were asked for.
    pub open: Option<MeshCutOpen>,
}

/// A mesh body cut by a plane.
#[derive(Clone, Debug)]
pub struct MeshCut<B> {
    /// The side the normal points to, where it was kept.
    pub positive: Option<B>,
    /// The other side, where it was kept.
    pub negative: Option<B>,
    /// The contours the plane cuts, each once.
    pub rims: Vec<MeshCutRim>,
    /// How many triangles the caps added to each kept side: its last ones.
    pub cap_triangles: usize,
}
