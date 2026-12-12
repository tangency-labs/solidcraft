//! Planar regions ([`Regions`]): booleans of regions of a plane and offsets of their loops,
//! general to any kernel. A region is its outer loop and its holes ([`Region2`]), each a chain
//! of lines, circular arcs and free-form segments in the plane's coordinates.

use crate::{Backend, BoolOp, Loop2, Plane, Region2, Seg2, Vec2, Vec3};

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

/// A direction in a region's plane ([`Regions::region_reach_lower`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PlaneDirection {
    /// A direction given in the plane's coordinates, taken exactly.
    Plane(Vec2),
    /// The 3D direction `onto` as seen in the plane whose axes are `x` and `y`:
    /// `(x·onto, y·onto)`, each dot product enclosed with outward rounding.
    Projected {
        /// The plane's first axis.
        x: [f64; 3],
        /// The plane's second axis.
        y: [f64; 3],
        /// The 3D direction.
        onto: [f64; 3],
    },
}

/// A planar face of a body lying in a plane ([`Regions::planar_faces_on`]).
#[derive(Clone, Debug, PartialEq)]
pub struct PlanarFaceOn {
    /// The face's index in the body's record.
    pub face: usize,
    /// The face's outward unit normal.
    pub outward: Vec3,
    /// The face as regions in the plane's coordinates, holes included.
    pub regions: Vec<Region2>,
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

    /// A certified lower bound of how far `region`'s outer loop reaches from `from` along
    /// `along` (its support along a direction): the least `(p - from)·d` over the loop, enclosed
    /// with outward rounding. A line counts its ends, an arc its supporting circle (`c·d - r|d|`,
    /// which holds for every angle of the arc), a cubic, conic or Bézier its control points.
    /// `None` for a coordinate, radius or angle that is not finite, a conic whose weight is not
    /// finite and positive, an enclosure that is not finite, or an empty loop.
    fn region_reach_lower(&self, region: &Region2, from: Vec2, along: PlaneDirection) -> Option<f64>;

    /// Every planar face of `body` lying in `plane` (every vertex within `tolerance` of it), with
    /// its outward unit normal and its regions in the plane's coordinates, in the record's face
    /// order. An error for a mesh body, a `tolerance` that is not positive and finite, and a face
    /// on the plane whose outward side is not decided or whose edges are not read exactly.
    fn planar_faces_on(&self, body: &Self::Form, plane: &Plane, tolerance: f64) -> Result<Vec<PlanarFaceOn>, Self::Error>;

    /// `body`'s section by `plane` as closed regions in the plane's coordinates, loops joined end
    /// to end within `tolerance` and holes placed. An error for a mesh body, a section that is not
    /// read exactly, does not close or whose loops' places are not decided.
    fn plane_section_regions(&self, body: &Self::Form, plane: &Plane, tolerance: f64) -> Result<Vec<Region2>, Self::Error>;

    /// The whole-turn cylinder wall that is face `face` (record order) of `body`, outside or bore,
    /// measured to the body's length tolerance. An error for a mesh body, a face index past the
    /// faces, and a face that is not such a wall (not a cylinder, a part of a turn, with openings
    /// or split), in the kernel's words.
    fn cylinder_wall(&self, body: &Self::Form, face: usize) -> Result<solidcore_record::cell_grid_wall::CylinderWall, Self::Error>;

    /// The point `p` on the unrolled `wall`: x the arc length from the wall's angle zero along its
    /// tangent, in `[0, 2 pi r)`, y the distance along the axis. An error, in the kernel's words,
    /// for a refused wall, a point that is not finite and a point on the axis.
    fn unroll_wall_point(&self, wall: &solidcore_record::cell_grid_wall::CylinderWall, p: [f64; 3]) -> Result<[f64; 2], Self::Error>;

    /// The integer steps `[a, b]` with `a v1 + b v2 = (circumference, 0)`: how a lattice with the
    /// steps `v1`, `v2` on an unrolled wall goes round it once; `None` when no whole steps do. An
    /// error, in the kernel's words, when the steps are parallel.
    fn wall_closing_steps(&self, v1: [f64; 2], v2: [f64; 2], circumference: f64) -> Result<Option<[i64; 2]>, Self::Error>;

    /// Whether cells can be cut into `wall` to `depth`, asked before any cell is known. An error,
    /// in the kernel's words, for a refused wall and a depth the wall cannot take.
    fn wall_takes_depth(
        &self,
        wall: &solidcore_record::cell_grid_wall::CylinderWall,
        depth: solidcore_record::cell_grid_wall::WallDepth,
    ) -> Result<(), Self::Error>;

    /// The annular sectors that cut `cells` (rectangles of the unrolled `wall`, whole cells squares
    /// of side `size`) into the wall to `depth`: masters and their placements. The plan's `round`
    /// and `warnings` are the caller's; with no cells only the wall is checked. An error, in the
    /// kernel's words, for a refused wall, a depth the wall cannot take, a cell that is not a
    /// rectangle along the wall and cells at an end of the wall that meets another face.
    fn wall_sectors(
        &self,
        wall: &solidcore_record::cell_grid_wall::CylinderWall,
        depth: solidcore_record::cell_grid_wall::WallDepth,
        size: f64,
        cells: &[solidcore_record::cell_grid_wall::WallCell],
    ) -> Result<solidcore_record::cell_grid_wall::WallCellPlan, Self::Error>;

    /// Whether `a` and `b` share area, by `eps`; `None` where that is not decided.
    fn regions_overlap(&self, a: &Region2, b: &Region2, eps: f64) -> Option<bool>;
}
