//! Where a flat (a sketch's plane) is laid on a face: the numbers a wrap round a cylinder or a cone is
//! asked for with. The kernel puts them on the surface.

/// A flat laid on a face, one of its points on a point of the face's surface.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FlatPlace {
    /// A point on the face, or near it: the flat's point lies on the surface's point nearest it.
    pub at: [f64; 3],
    /// A point of the face, and the face's outward direction there: the flat reads the right way
    /// round from that side.
    pub outward: ([f64; 3], [f64; 3]),
    /// The flat's point that lies there.
    pub from: [f64; 2],
    /// The turn of the flat's x axis from the surface's parallel through the point, in radians,
    /// counter-clockwise as the flat is read.
    pub angle: f64,
    /// Whether the flat is turned over, to read right from the other side.
    pub flip: bool,
}
