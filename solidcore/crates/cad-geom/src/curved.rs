//! Contact between parts that are not flat, decided on their exact faces.
//!
//! A part whose faces are planes, cylinders, cones, spheres and tori, bounded by straight edges and
//! circular arcs, is made once ([`Curved::new`]); two such parts are then compared where they stand
//! ([`Curved::contact`]) with no call to the kernel: the least distance between their boundaries is
//! bracketed to within [`GAP_EPS`] and, when the boundaries are apart, one signed point test each
//! way tells whether one part holds the other.
//!
//! The least distance between two boundaries is reached between two faces' interiors (where the
//! line between the points is square to both surfaces), between an edge and a face's interior,
//! between two edges, or at a vertex. Every pair of features is bounded from below by spheres made
//! once per part, and the pairs that may come nearer than the best distance found so far are
//! searched, nearest first:
//!
//! - a face's interior against another face's: every pair of points where the two surfaces' distance
//!   is stationary is worked out (in closed form, or for a torus along its core circle); where it is
//!   a line or circle of them, a sample of it or the edges where it ends reach it. Where the surfaces
//!   may still meet, and are not told apart at once (one inside the other, or a plane between them),
//!   the face's parameters are halved with bounds on the distance's first and second derivatives,
//!   keeping only the cells that may hold a point where the surfaces meet. The few pairs of surfaces
//!   not worked out are searched the same way for the least distance too;
//! - an edge against a face's interior or another edge, the same way along the edge, with the
//!   distance written as polynomials or trigonometric sums of the edge's parameter;
//! - the ends of edges (the vertices), and the apexes of cone faces, directly.
//!
//! A seam is inside its face and is not searched as an edge. An edge the kernel traced between two
//! surfaces that turn about one axis is read as the circle it is.
//!
//! A point of a surface belongs to the face when a path from it to a point whose side is known
//! (infinity on a plane, a cylinder or a cone; a point the kernel placed once on a sphere or a
//! torus) crosses the face's edges an odd number of times. A cell is dropped only when it lies
//! wholly off its face or wholly over the other face's outside (its points' nearest points move by
//! no more than a bound on the nearest point's derivative).
//!
//! What is decided is provable: a gap reported is never more than the true one, and an overlap is
//! reported only with a point of one boundary whose exact signed distance from the other part is
//! deeper than the touch band. Anything else is undecided and left to the caller's check on the
//! solids.
//!
//! The bracket, to rounding: every distance offered as found is between two real points of the
//! faces (pairs worked out in closed form are put back on their surfaces first), so the upper end
//! is never below the true gap. Every tolerance that takes two surfaces as sharing an axis or a
//! direction, or an edge's distance from a surface as the same all along it, leaves out at most
//! 0.4 [`GAP_EPS`] of distance, in millimetres and whatever the part's size (what a skip cannot
//! bound that way is searched instead), so the lower end is never more than that above the true
//! gap. The gap reported is the lower end less half of [`GAP_EPS`]: never above the true gap; and
//! when exact, the two ends are within half of [`GAP_EPS`] of each other, so it is at most
//! [`GAP_EPS`] below it.
//!
//! The gap is the one between the parts as read: each face's surface exactly as the kernel gives it
//! (its plane, cylinder, cone, sphere or torus), bounded by its edges read as exact lines and
//! circles. Reading takes an edge as lying on its faces and ending at its vertices where the
//! kernel's points of it are within 1e-7 of the part's size of them, 1e-5 mm on a part of 100 mm,
//! and never more than 1e-4 mm; between those points it is not measured. Where the kernel's own edge
//! (a traced curve, chiefly) is off the read one, the faces' edges are off by as much, and so may
//! the gap be against the kernel's solids, beyond [`GAP_EPS`]. That deviation is not taken off the
//! gap: it is a limit on what reading accepts, not a measure of it, and taking it off every gap
//! would put parts 1e-5 mm apart inside a touch band of 2e-5.

mod apart;
mod build;
mod geom;
mod normals;
mod search;
mod special;
mod trim;
mod witness;

use cad_values::Vec3;

use crate::analytic::Analytic;
use crate::rigid::Rigid3;

use geom::{Curve, Surf};

/// How exactly a gap is bracketed (mm): an exact gap reported is never above the true one and at
/// most this below it.
pub const GAP_EPS: f64 = 1e-9;

/// What the gap reported is below the bracket's lower end, and how near the two ends must be for
/// the gap to be exact: half of [`GAP_EPS`] each.
const MARGIN: f64 = 0.5 * GAP_EPS;

/// Most cells, intervals and candidate pairs one check looks at before it gives up (undecided, or a
/// gap that is only a lower bound). Pairs of parts of some dozens of faces take a few hundred, and
/// those within the touch band of each other up to some two thousand.
const MAX_STEPS: usize = 10_000;

/// How near the images of the axes a placement has to be to a turn's (a mirror is none).
const TURN: f64 = 1e-9;

/// A body as its kernel gives it, in plain numbers, with the two questions asked of the kernel while
/// the part is made.
pub struct Given<'a> {
    /// The body's size (mm): what tolerances are relative to.
    pub size: f64,
    /// Its vertices.
    pub points: &'a [Vec3],
    /// Its edges.
    pub edges: &'a [GivenEdge],
    /// Its faces.
    pub faces: &'a [GivenFace],
    /// The normal of a face out of the material at a point of it.
    pub outward: &'a dyn Fn(usize, Vec3) -> Option<Vec3>,
    /// Whether a point of a face's surface is on the face, within a tolerance; `None` where that
    /// cannot be told.
    pub on_face: &'a dyn Fn(usize, Vec3, f64) -> Option<bool>,
}

/// A face of a [`Given`] body.
pub struct GivenFace {
    /// The surface it lies on.
    pub surface: Analytic,
    /// Its loops: each edge in turn, and whether the loop runs along it from its start.
    pub loops: Vec<Vec<(u32, bool)>>,
}

/// An edge of a [`Given`] body.
pub struct GivenEdge {
    /// Its curve.
    pub curve: GivenCurve,
    /// The faces on its two sides (one face twice: a seam).
    pub faces: [usize; 2],
    /// The vertices it starts and ends at.
    pub ends: [usize; 2],
}

/// An edge's curve, from its start vertex to its end vertex.
pub enum GivenCurve {
    /// Straight.
    Line,
    /// An arc of a circle.
    Circle {
        /// The circle's centre.
        center: Vec3,
        /// The way it turns about.
        axis: Vec3,
        /// Where it starts.
        start: Vec3,
        /// The circle's radius.
        radius: f64,
        /// How far it turns (radians).
        span: f64,
    },
    /// Any other curve, by points along it from start to end: read where it is a circle all the
    /// same, as an edge traced between two surfaces that turn about one axis is, and a seam of a
    /// sphere or a torus given as a spline.
    Traced(Vec<Vec3>),
}

/// A part whose faces are planes, cylinders, cones, spheres and tori, bounded by lines and arcs,
/// read once: its faces with their edges in each surface's parameters, the spheres that bound them,
/// and its vertices with the normals that tell their inside.
pub struct Curved {
    faces: Vec<Face>,
    edges: Vec<Edge>,
    vertices: Vec<Vertex>,
    /// The faces of each connected piece of the boundary.
    shells: Vec<Vec<usize>>,
    /// A sphere holding the part.
    center: Vec3,
    radius: f64,
    /// The part's size (at least 1 mm): what tolerances are relative to.
    scale: f64,
}

/// One face: its surface (outward sense included), its edges in the surface's parameters, the
/// parameter box holding it, and cells of that box (each with a sphere holding its points) that
/// are not wholly off the face.
struct Face {
    surf: Surf,
    trim: trim::Trim,
    /// Its edges that are not seams.
    bounds: Vec<usize>,
    cells: Vec<Cell>,
    center: Vec3,
    radius: f64,
    /// A cone face that holds its apex.
    apex: bool,
}

impl Face {
    /// The least and the most of the second parameter over the face.
    fn levels(&self) -> [f64; 2] {
        self.cells
            .iter()
            .fold([f64::INFINITY, f64::NEG_INFINITY], |[lo, hi], c| {
                [lo.min(c.lo[1]), hi.max(c.hi[1])]
            })
    }
}

/// A cell of a face's parameter box: its corners, the point at its middle, a radius that holds
/// every point of the surface over it, and whether all of them are on the face.
#[derive(Clone, Copy, Debug)]
struct Cell {
    lo: [f64; 2],
    hi: [f64; 2],
    c: Vec3,
    r: f64,
    inside: bool,
}

/// One edge: its curve, the two faces it bounds, and pieces with spheres.
struct Edge {
    curve: Curve,
    faces: [usize; 2],
    pieces: Vec<Piece>,
    center: Vec3,
    radius: f64,
}

impl Edge {
    /// Whether the edge is a seam: both its sides are one face.
    fn is_seam(&self) -> bool {
        self.faces[0] == self.faces[1]
    }
}

#[derive(Clone, Copy, Debug)]
struct Piece {
    s0: f64,
    s1: f64,
    c: Vec3,
    r: f64,
}

/// A vertex and its normal weighted by the angle each face has there (`None` where a face has no
/// normal there): a point whose nearest point of the boundary is the vertex is outside exactly
/// where it lies along it.
struct Vertex {
    p: Vec3,
    normal: Option<Vec3>,
}

/// What [`Curved::contact`] finds two parts to be.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CurvedContact {
    /// The boundaries are further apart than the touch band and neither part holds the other.
    /// `gap` is the least distance between the boundaries, at most [`GAP_EPS`] below the true
    /// one when `exact`; when not (the search ran out of steps, or a point could not be told on or
    /// off a face), only a lower bound of it.
    Clear {
        /// The least distance between the boundaries (mm).
        gap: f64,
        /// Whether `gap` is within [`GAP_EPS`] of the true one.
        exact: bool,
    },
    /// A point of one boundary lies inside the other part, `depth` (more than the touch band) from
    /// its boundary.
    Overlap {
        /// How deep the point is (mm).
        depth: f64,
    },
    /// Not decided here: the boundaries come within the touch band of each other and no point of
    /// one was found deeper in the other, or a feature could not be treated exactly.
    Undecided,
}

impl Curved {
    /// The part made from what a kernel gives of its body: `None` where a face is not a plane,
    /// cylinder, cone, sphere or torus, an edge is not a line or a circular arc, an edge does not lie
    /// on its faces the way the face's parameters can bound exactly, or anything else is not read
    /// (the caller keeps its check on the solids).
    #[must_use]
    pub fn new(given: &Given<'_>) -> Option<Curved> {
        build::build(given)
    }

    /// The two parts placed by `at_self` and `at_other` (column-major: the images of the axes,
    /// then the shift): clear with their gap, overlapping, or undecided. `touch` is the touch band
    /// (mm): boundaries nearer than it count as touching, an overlap has to be deeper than it.
    /// Undecided also for a placement that is not a rigid motion.
    #[must_use]
    pub fn contact(
        &self,
        at_self: &[[f64; 4]; 4],
        other: &Curved,
        at_other: &[[f64; 4]; 4],
        touch: f64,
    ) -> CurvedContact {
        self.contact_searched(at_self, other, at_other, touch).0
    }

    /// [`Curved::contact`] and whether its search was through. Where it ran out of steps the answer is
    /// as true, but asking again near there costs all the steps again.
    #[must_use]
    pub fn contact_searched(
        &self,
        at_self: &[[f64; 4]; 4],
        other: &Curved,
        at_other: &[[f64; 4]; 4],
        touch: f64,
    ) -> (CurvedContact, bool) {
        let (Some(a), Some(b)) = (
            Rigid3::from_columns(at_self, TURN),
            Rigid3::from_columns(at_other, TURN),
        ) else {
            return (CurvedContact::Undecided, true);
        };
        // `other` in this part's frame.
        let b_to_a = b.then(&a.inverse());
        self.contact_placed(other, &b_to_a, touch)
    }

    fn contact_placed(&self, other: &Curved, b_to_a: &Rigid3, touch: f64) -> (CurvedContact, bool) {
        let pair = search::Pair::new(self, other, b_to_a);
        // Bodies whose spheres are apart by more than the band: the boundaries are, by at least
        // that; whether one holds the other is still asked.
        let found = pair.distance(touch);
        let contact = if found.lower > touch {
            match pair.holds_other() {
                Some(true) => CurvedContact::Overlap { depth: found.lower },
                Some(false) => CurvedContact::Clear {
                    gap: (found.lower - MARGIN).max(0.0),
                    exact: found.exact,
                },
                None => CurvedContact::Undecided,
            }
        } else {
            match pair.witness(&found, touch) {
                Some(depth) => CurvedContact::Overlap { depth },
                None => CurvedContact::Undecided,
            }
        };
        (contact, found.finished)
    }

    /// A lower bound on the least distance between the two parts' boundaries where `at_self` and
    /// `at_other` place them, also where they are within `touch` of each other (then it may be
    /// anything from 0 up). Whether one holds the other is not asked: for parts known to be clear of
    /// each other, it is never more than their gap, and where they are further apart than `touch` it
    /// is the gap [`Curved::contact`] gives. With it, whether the search was through: when it ran out
    /// of steps the bound may be far below the gap, and asking again near there costs as much again.
    /// `None` for a placement that is not a rigid motion.
    #[must_use]
    pub fn gap_at_least(
        &self,
        at_self: &[[f64; 4]; 4],
        other: &Curved,
        at_other: &[[f64; 4]; 4],
        touch: f64,
    ) -> Option<(f64, bool)> {
        let (a, b) = (
            Rigid3::from_columns(at_self, TURN)?,
            Rigid3::from_columns(at_other, TURN)?,
        );
        let pair = search::Pair::new(self, other, &b.then(&a.inverse()));
        let found = pair.distance(touch);
        Some(((found.lower - MARGIN).max(0.0), found.finished))
    }

    /// How many faces and edges the part was read with.
    #[must_use]
    pub fn counts(&self) -> (usize, usize) {
        (self.faces.len(), self.edges.len())
    }

    /// The exact signed distance from `p` (in the part's own frame) to its boundary: negative
    /// inside the material. `None` where the sign cannot be told exactly (a point on an axis or
    /// centre of a face that may be its nearest, or as near two features that disagree).
    #[must_use]
    pub fn signed_distance(&self, p: Vec3) -> Option<f64> {
        witness::signed_distance(self, p)
    }
}

#[cfg(test)]
mod tests;
