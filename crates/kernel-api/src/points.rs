//! Points and picks ([`Points`]): distances, displacements and the centroid of points, a point's
//! nearest place on a polyline, whether a stored pick still lies on its face or edge, and where a
//! tool's flat faces sit back to back on a target. The values are plain numbers and the record's
//! bodies, so the application holds no kernel type.

use crate::Vec3;

/// What a search for the deepest penetration of two bodies found (main's `body_values::Penetration`,
/// here with the port's other plain answers since kernel-api's `body_values` moved to the kernel).
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum Penetration {
    /// The witnessed lower bound and the certified upper bound, in millimetres.
    Bracket([f64; 2]),
    /// An exact surface definition has no depth enclosure.
    Undecided,
    /// The search spent its work allowance before it reached an answer.
    WorkLimit,
}

/// A bounded minimum distance between two solid bodies in their placements.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum BodyGap {
    /// The gap is beyond the requested cutoff.
    Apart,
    /// Distance, its absolute error bound, and witness points on or in the two solids.
    Within { distance: f64, error: f64, at: [Vec3; 2] },
    /// The search did not decide the gap within its work allowance.
    WorkLimit,
}

/// A distance between two points, with the proved bound on its rounding.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Distance {
    /// The distance.
    pub value: f64,
    /// The proved bound on its rounding.
    pub bound: f64,
}

/// A planar point set's centroid and mean distance from it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PointSetSummary {
    /// The arithmetic mean of the points.
    pub centroid: [f64; 2],
    /// The arithmetic mean of each point's distance from `centroid`.
    pub mean_distance: f64,
}

/// What a pick for the end of an extrusion stands for, made on or near an edge between faces
/// ([`Points::edge_end`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EdgeEnd {
    /// Not an edge pick: the face the pick lies on stands.
    NotEdge,
    /// The one face at the edge that can end the extrusion, by its index in the record.
    Face(usize),
    /// An edge between faces that can all end it but do not meet smoothly there (a ridge, a
    /// valley or two cones of different slope): no face to choose, so the pick's own level
    /// stands.
    Both,
}

/// A point query the kernel refuses, in its words: a coordinate not finite, an empty set, a
/// distance that overflows, a record it cannot read.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct PointsRefused(pub String);

/// A unit normal with its proved bound: the exact unit normal is within `bound` of `value`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct UnitNormal {
    /// The unit normal.
    pub value: [f64; 3],
    /// The proved bound on its distance from the exact one.
    pub bound: f64,
}

/// The face a point classification reads the normal of, when one is picked.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PointNormalFace {
    /// A record face index.
    Index(usize),
    /// A point on the face; the first containing face in record order is chosen.
    Point([f64; 3]),
}

/// A point's material class and, on the boundary, its face (by record index) and normal.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ClassifiedPoint {
    /// Inside a material region.
    Inside,
    /// Outside material, including holes and cavities.
    Outside,
    /// On a trimmed face within the body's modelling tolerance.
    On {
        /// Face index in the record's order.
        face: usize,
        /// Unit normal facing out of material; `None` where no face at the point has one: a
        /// singular point (a cone's apex, a pole) or a face with material on both sides.
        normal: Option<UnitNormal>,
    },
}
