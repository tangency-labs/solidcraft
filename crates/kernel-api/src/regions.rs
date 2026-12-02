//! Planar regions ([`Regions`]): booleans of regions of a plane and offsets of their loops,
//! general to any kernel. A region is its outer loop and its holes ([`Region2`]), each a chain
//! of lines, circular arcs and free-form segments in the plane's coordinates.

use crate::{Backend, BoolOp, Loop2, Region2, Seg2, Vec2};

/// Where a point lies against a planar region ([`Regions::region_place`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RegionPlace {
    /// In the material: inside the outer loop and outside every hole.
    Inside,
    /// Outside the outer loop, or inside a hole.
    Outside,
    /// On a loop of the region, or within rounding of it.
    Boundary,
}

/// A kernel's planar region operations.
pub trait Regions: Backend {
    /// `a` combined with `b` by `op`, exactly: every boundary of the result is a piece of a
    /// boundary of `a` or `b`, cut where it crosses the other, never refitted. Pieces apart and
    /// islands kept come back as separate regions, in a canonical order. `tolerance` (mm, 1e-9
    /// to 1) is how far apart a loop's segments may end and still close it.
    fn region_boolean(&self, a: &[Region2], b: &[Region2], op: BoolOp, tolerance: f64) -> Result<Vec<Region2>, Self::Error>;

    /// Each segment of `lp` moved `distance` to its right (outward for a region's outer loop and
    /// its holes alike), each as a segment of the same kind; `None` for a line the offset
    /// swallows, whose neighbours then meet at one point.
    fn offset_loop(&self, lp: &Loop2, distance: f64) -> Result<Vec<Option<Seg2>>, Self::Error>;

    /// Where `p` lies against `region`, decided exactly: [`RegionPlace::Boundary`] only on a
    /// loop or within rounding of it. An error for a point that is not finite or a malformed
    /// segment.
    fn region_place(&self, region: &Region2, p: Vec2) -> Result<RegionPlace, Self::Error>;
}
