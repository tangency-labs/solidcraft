//! Where a body reaches an extreme, for an extremum point ([`crate::Measures::extreme`]): its top
//! along a direction, or its greatest or least distance from a point or a line, then narrowed
//! along up to three further directions; and every part of it that ties there, so a caller can
//! tell one point from a tie and show the tie.

use cad_values::Vec3;
use serde::Serialize;

/// What a distance is measured from.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub enum ExtremeCentre {
    /// A point: a spherical extremum.
    Point(Vec3),
    /// The line through `origin` along `direction`: a cylindrical extremum.
    Axis {
        /// A point of the line.
        origin: Vec3,
        /// Its direction, of any length but none.
        direction: Vec3,
    },
    /// The plane through `origin` square to `normal`: the distance is a height along the
    /// normal, on whichever side the body lies (a proximity point to a plane).
    Plane {
        /// A point of the plane.
        origin: Vec3,
        /// Its normal, of any length but none.
        normal: Vec3,
    },
}

/// What an extremum asks first.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub enum ExtremeMeasure {
    /// The top along a direction: a linear extremum.
    Along(Vec3),
    /// The greatest distance from a point, a line or a plane.
    Farthest(ExtremeCentre),
    /// The least distance from a point, a line or a plane.
    Nearest(ExtremeCentre),
}

/// A part of the body that reaches the extreme, by its index in the body's record, and where.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub enum ExtremeTouch {
    /// A vertex at its point.
    Vertex { vertex: usize, point: Vec3 },
    /// A point inside an edge.
    EdgePoint { edge: usize, point: Vec3 },
    /// A whole edge.
    Edge { edge: usize },
    /// A point inside a face.
    FacePoint { face: usize, point: Vec3 },
    /// A whole face.
    Face { face: usize },
    /// A circle about `centre` square to the unit `axis`, or the part of it in the face.
    Ring { face: usize, centre: Vec3, axis: Vec3, radius: f64 },
}

impl ExtremeTouch {
    /// The point, for a touch at one point.
    #[must_use]
    pub const fn point(&self) -> Option<Vec3> {
        match self {
            Self::Vertex { point, .. } | Self::EdgePoint { point, .. } | Self::FacePoint { point, .. } => Some(*point),
            Self::Edge { .. } | Self::Face { .. } | Self::Ring { .. } => None,
        }
    }
}

/// Where a body reaches an extreme.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Extreme {
    /// The best value of each measure in turn: the first measure's (a top or a distance, mm),
    /// then the top along each further direction among the parts that tied before it.
    pub levels: Vec<f64>,
    /// Every part that reaches the last, each point once.
    pub touches: Vec<ExtremeTouch>,
}

impl Extreme {
    /// The one point the extreme is reached at, or `None` where several points, an edge, a face
    /// or a circle tie.
    #[must_use]
    pub fn point(&self) -> Option<Vec3> {
        match self.touches.as_slice() {
            [one] => one.point(),
            _ => None,
        }
    }

    /// How many separate places tie: the points, and the whole edges, faces and circles.
    #[must_use]
    pub fn tied(&self) -> usize {
        self.touches.len()
    }
}
