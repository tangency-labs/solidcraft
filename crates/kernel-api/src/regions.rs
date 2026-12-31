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

/// One planar face of a body parallel to a plane ([`Regions::parallel_faces`]).
#[derive(Clone, Debug, PartialEq)]
pub struct ParallelFace {
    /// The face as regions in the plane's coordinates, holes included.
    pub regions: Vec<Region2>,
    /// The face's level along the plane's normal (0 in the plane).
    pub level: f64,
    /// Whether the face's outward normal is the plane's normal.
    pub up: bool,
}

/// A body's faces seen along a plane's normal ([`Regions::parallel_faces`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ParallelFaces {
    /// The planar faces parallel to the plane, in the body's face order.
    pub faces: Vec<ParallelFace>,
    /// Faces along the normal (walls).
    pub walls: usize,
    /// Faces neither parallel to the plane nor along its normal: counted, not read.
    pub other: usize,
    /// The tolerance the faces were read to (mm), the body's own.
    pub tolerance: f64,
}

/// One region of a body's section, measured ([`Regions::section_measure`]): each value with the
/// bound the kernel proves on its measuring of the region as [`Regions::plane_section_regions`]
/// reads it. A section curve within the tolerance of a line is read as that line, and what that
/// moves is in no bound.
#[derive(Clone, Debug, PartialEq)]
pub struct SectionRegion {
    /// The region itself, in the plane's coordinates.
    pub region: Region2,
    /// Its area, its holes taken away (mm²).
    pub area: f64,
    /// The bound on [`SectionRegion::area`].
    pub area_bound: f64,
    /// The length of its loops, the outer one and every hole's (mm).
    pub perimeter: f64,
    /// The bound on [`SectionRegion::perimeter`].
    pub perimeter_bound: f64,
    /// Its centroid, in the world.
    pub centroid: Vec3,
    /// How far from [`SectionRegion::centroid`] the exact centroid may lie in the plane (mm), before
    /// the rounding of placing it in the world, which grows with the plane's distance from the origin.
    pub centroid_bound: f64,
    /// How many holes it has.
    pub holes: usize,
}

/// A kernel's planar region operations.
pub trait Regions: Backend {
    /// `a` combined with `b` by `op`, exactly: every boundary of the result is a piece of a
    /// boundary of `a` or `b`, cut where it crosses the other, never refitted. Pieces apart and
    /// islands kept come back as separate regions, in a canonical order. `tolerance` (mm, 1e-9
    /// to 1) is how far apart a loop's segments may end and still close it.
    fn region_boolean(&self, a: &[Region2], b: &[Region2], op: BoolOp, tolerance: f64) -> Result<Vec<Region2>, Self::Error>;

    /// The segments of `lp` moved `distance` to their right (outward for a region's outer loop and
    /// its holes alike), in order. A line, an arc or a free curve comes back as one segment of the
    /// same kind, and a weighted spline piece ([`Seg2::Rational`]) as the moved lines of its
    /// chords, so there can be more of them than `lp` has and they do not pair up by index. `None`
    /// is a line the offset swallows, one of those chords included, whose neighbours then meet at
    /// one point.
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

    /// [`Regions::plane_section_regions`], kept to what every one of `half_spaces` keeps: each is a
    /// point of its own plane and that plane's normal, which points away from what is kept. A
    /// half-space whose plane is `plane` keeps the whole section. Errors as there, and for a
    /// half-space whose point is not finite or whose normal has no direction.
    fn plane_section_regions_within(
        &self,
        body: &Self::Form,
        plane: &Plane,
        half_spaces: &[(Vec3, Vec3)],
        tolerance: f64,
    ) -> Result<Vec<Region2>, Self::Error>;

    /// `body`'s faces seen along `plane`'s normal: every planar face parallel to the plane read
    /// exactly as regions in the plane's coordinates, with its level along the normal and whether
    /// it faces along it, and the counts of the walls along the normal and of the other faces,
    /// read to the body's own tolerance. An error for a mesh body, a body without edges and a
    /// parallel face that is not read exactly or whose outward side is not decided.
    fn parallel_faces(&self, body: &Self::Form, plane: &Plane) -> Result<ParallelFaces, Self::Error>;

    /// `body`'s section by `plane`, each region's area, perimeter and centroid measured on its
    /// exact boundary, in [`Regions::plane_section_regions`]'s order: none where the plane does
    /// not cut the body. Errors as there, and for a region that is not measured.
    fn section_measure(&self, body: &Self::Form, plane: &Plane, tolerance: f64) -> Result<Vec<SectionRegion>, Self::Error>;

    /// Whether `a` and `b` share area, by `eps`; `None` where that is not decided.
    fn regions_overlap(&self, a: &Region2, b: &Region2, eps: f64) -> Option<bool>;
}
