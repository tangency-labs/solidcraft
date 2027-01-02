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

/// One analytic segment of a planar face's outline in 3D model coordinates
/// ([`Regions::planar_face_outline`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum OutlineSegment {
    /// Straight segment from `a` to `b`.
    Line {
        /// Start point (mm).
        a: Vec3,
        /// End point (mm).
        b: Vec3,
    },
    /// Circular arc sweeping `sweep_rad` (right-handed about `axis`) from `start`.
    Arc {
        /// Circle centre (mm).
        center: Vec3,
        /// Circle radius (mm).
        radius: f64,
        /// Unit plane normal (axis of rotation).
        axis: Vec3,
        /// Start point on the circle (mm).
        start: Vec3,
        /// Signed sweep angle in radians, right-handed about `axis`.
        sweep_rad: f64,
    },
    /// Full circle sweeping `sweep_rad` (±2π, right-handed about `axis`) from `start`.
    Circle {
        /// Circle centre (mm).
        center: Vec3,
        /// Circle radius (mm).
        radius: f64,
        /// Unit plane normal (axis of rotation).
        axis: Vec3,
        /// Start point on the circle (mm).
        start: Vec3,
        /// Signed full-turn sweep angle in radians (±2π), right-handed about `axis`.
        sweep_rad: f64,
    },
}

/// One connected region of a planar face's outline ([`Regions::planar_face_outline`]).
#[derive(Clone, Debug, PartialEq)]
pub struct OutlineRegion {
    /// Outer loop, counter-clockwise when viewed against the face's outward normal.
    pub outer: Vec<OutlineSegment>,
    /// Inner hole loops, clockwise when viewed against the face's outward normal.
    pub holes: Vec<Vec<OutlineSegment>>,
}

/// One analytic planar face's exact outline in 3D model coordinates
/// ([`Regions::planar_face_outline`]).
#[derive(Clone, Debug, PartialEq)]
pub struct PlanarFaceOutline {
    /// A point on the face's plane (mm).
    pub origin: Vec3,
    /// The face's outward unit normal.
    pub normal: Vec3,
    /// The face's regions in canonical order.
    pub regions: Vec<OutlineRegion>,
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

    /// One analytic planar face of `body` (by record face index) as exact 3D outline regions
    /// (lines, arcs and full circles in model millimetres). An error for a mesh body, an
    /// out-of-range or non-planar face, a face over the edge limit, or a free-form boundary curve.
    fn planar_face_outline(&self, body: &Self::Form, face: usize) -> Result<PlanarFaceOutline, Self::Error>;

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
