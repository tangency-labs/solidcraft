//! A closed solid given as its faces ([`Solid`]): each face on a plane, cylinder, cone, sphere or
//! torus, bounded by loops of edges on lines, circles and B-splines, with the vertices those edges
//! run between. Plain data, made by a fitter (Convert Mesh's Reconstruct method) and built into a
//! body by a kernel, so any kernel can build it. Lengths in millimetres, angles in radians.

/// A right-handed placement: its origin, unit axis, and unit reference direction square to the axis.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    pub origin: [f64; 3],
    pub axis: [f64; 3],
    pub ref_dir: [f64; 3],
}

/// An edge's curve, run from the edge's start to its end.
#[derive(Clone, Debug, PartialEq)]
pub enum Curve {
    /// From `origin` along the unit `dir`, `length` long.
    Line { origin: [f64; 3], dir: [f64; 3], length: f64 },
    /// Round `frame.axis` from `frame.ref_dir`.
    Circle { frame: Frame, radius: f64 },
    /// Clamped and non-rational; `knots` in full (each repeated as many times as it counts).
    BSpline { degree: usize, control: Vec<[f64; 3]>, knots: Vec<f64> },
}

/// A face's surface, placed by its frame (axis: a plane's normal, a cylinder's, cone's or torus's
/// axis).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Surface {
    Plane {
        frame: Frame,
    },
    Cylinder {
        frame: Frame,
        radius: f64,
    },
    /// Its radius where the frame's origin is, and its half angle.
    Cone {
        frame: Frame,
        radius: f64,
        half_angle: f64,
    },
    Sphere {
        frame: Frame,
        radius: f64,
    },
    Torus {
        frame: Frame,
        major: f64,
        minor: f64,
    },
}

/// An edge from one vertex to another (the same one on a closed edge) along its curve.
#[derive(Clone, Debug, PartialEq)]
pub struct Edge {
    pub start: usize,
    pub end: usize,
    pub curve: Curve,
}

/// A face: its surface, whether its normal points out of the solid (`same_sense`) or in, and its
/// boundary loops of (edge, run forward).
#[derive(Clone, Debug, PartialEq)]
pub struct Face {
    pub surface: Surface,
    pub same_sense: bool,
    pub loops: Vec<Vec<(usize, bool)>>,
}

/// One closed solid: its faces, their edges and those edges' end vertices.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Solid {
    /// The distance within which its vertices, edges and faces meet (mm).
    pub tolerance: f64,
    pub vertices: Vec<[f64; 3]>,
    pub edges: Vec<Edge>,
    pub faces: Vec<Face>,
    /// The closed hollows inside it, each given as the solid that fills it (its faces' normals
    /// point out of the hollow, into this solid's material).
    pub voids: Vec<Solid>,
}
