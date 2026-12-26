//! Facts about each face of a body against a pull direction and the plane square to it that the
//! pull starts from (a parting plane), as a kernel finds them ([`crate::Measures::pull_side_facts`]):
//! how each face's surface lies against the pull, the proved range of its outward normals'
//! angles to the pull, what keeps it from pulling free, and the faces it is tangent to. They
//! are the interface's, so a build without a kernel has the same types; what to do with a face,
//! and every threshold of draft, is the application's.

use crate::Vec3;

/// The pull and the plane it starts from: along `direction`, from the plane through `origin`
/// square to it. A round's axis within `on_plane` (mm) of the plane lies in it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pull {
    /// A point on the plane.
    pub origin: Vec3,
    /// The pull's direction, the plane's normal; it need not be unit.
    pub direction: Vec3,
    /// How close (mm) a round's axis must come to the plane to lie in it.
    pub on_plane: f64,
}

/// How a face's surface lies against the pull.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Lie {
    /// A plane along the pull, or a cylinder or cone about an axis along it: a wall the pull
    /// runs along (a cone's section grows or shrinks with height; a plane's and a cylinder's
    /// stay the same).
    Along,
    /// A plane square to the pull.
    Across,
    /// A cylinder, cone or torus whose axis lies in the plane, a torus about an axis along the
    /// pull centred on the plane (cut along its tube's core circle) with its material inside its
    /// tube, or a sphere centred on it: the plane cuts it through its axis or centre, so its two
    /// halves pull apart freely. A hole or an inside round among them ([`Catch::Hole`]) has no
    /// draft of its own: it is left as drawn, and may need a core.
    CutThroughAxis,
    /// A cylinder whose axis is square to the pull, off the plane.
    RoundAcross,
    /// Any other: a plane or a round at a slant, or a surface with no analytic form.
    Other,
}

/// A face's kind of surface.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Shape {
    Plane,
    Cylinder,
    Cone,
    Sphere,
    Torus,
    /// Any other surface (a spline, a blend).
    Other,
}

/// What keeps a face from pulling free along the pull, where the kernel looks: a plane square
/// to the pull, and a cylinder whose axis is square to it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Catch {
    /// Nothing found.
    Free,
    /// A plane square to the pull that faces back at the plane with material between them (the
    /// top of a window through a wall), under any part of it.
    Overhang,
    /// A cylinder square to the pull or at a slant to it, with the material outside it: a hole
    /// or an inside round; or a cone, torus or sphere the plane cuts through its axis or centre
    /// with the material outside it (a torus about an axis in the plane: one about the pull with
    /// its material outside its tube, a groove round a post, is [`Lie::Other`] and caught by
    /// nothing).
    Hole,
    /// An outside cylinder across the pull (a boss, a lug) with part of it facing straight back
    /// at the plane.
    FacesBack,
    /// Not settled within the search's bound: a plane that may hang over material, or an
    /// outside cylinder that may face back at the plane. Not [`Catch::Free`].
    Undecided,
}

/// A face that another face is tangent to.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Tangent {
    /// The face, by its index in the body's face order.
    pub face: usize,
    /// Whether the two share an edge (else they are tangent only as surfaces, elsewhere on the
    /// body).
    pub shares_edge: bool,
}

/// The faces of a body in the plane a pull starts from ([`crate::Measures::faces_on_pull_plane`]),
/// by the way each faces: its outward normal along the pull, against it, or not read.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PlaneFaces {
    /// Every face in the plane.
    pub count: usize,
    /// Faces whose outward normal looks along the pull.
    pub along: usize,
    /// Faces whose outward normal looks against it.
    pub against: usize,
}

/// What a kernel finds about one face of a body against a pull.
#[derive(Clone, Debug, PartialEq)]
pub struct FaceFacts {
    /// How its surface lies against the pull.
    pub lie: Lie,
    /// Its kind of surface.
    pub shape: Shape,
    /// The proved range `[lo, hi]` (radians, within `0..=pi`) of the angle between its outward
    /// normals and the pull; `None` where none is proved.
    pub normals: Option<[f64; 2]>,
    /// What keeps it from pulling free.
    pub catch: Catch,
    /// The faces it is tangent to: a cylinder and a plane along its side, a torus and the
    /// cylinder or the plane it rounds into.
    pub tangent: Vec<Tangent>,
    /// The faces it shares an edge with where it was asked whether the two are tangent along it
    /// and neither yes nor no was proved. Empty until it is asked (the kernel's
    /// `settle_tangent`): a face not in [`FaceFacts::tangent`] is not thereby proved to meet at an
    /// angle.
    pub unresolved: Vec<usize>,
    /// For a plane, the index of the first face on the same plane (its own when none comes
    /// before it), so faces on one plane share it; `None` for any other surface, and when the
    /// kernel gives no box for the body.
    pub plane: Option<usize>,
    /// A cylinder tangent to two parallel planes on opposite sides of it that it meets along
    /// edges, itself or with the other pieces of its surface (a round split at its seam): a
    /// full-round end, not a corner round.
    pub full_round: bool,
}

/// Whether a face's outward normal turns more than an angle from a pull's direction anywhere
/// on it, as a kernel proves it ([`crate::Measures::normals_past`]): for telling a face that
/// truly leans back past a threshold from one whose proved range of normals
/// ([`FaceFacts::normals`]) only reaches past it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum NormalsPast {
    /// It does at `point`, a point of the face, and on a piece of the face about it.
    Somewhere {
        /// The point.
        point: Vec3,
    },
    /// Nowhere on the face.
    Nowhere,
    /// Neither is proved: normals that reach the angle exactly, a range of normals that
    /// straddles it on a surface read only by that range, a surface it can't bound, its work
    /// bound.
    Unknown,
}
