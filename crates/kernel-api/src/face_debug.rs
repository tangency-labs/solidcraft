//! How a kernel holds each face of a body, for the Surface Types view (`inspect.surface_types`): the
//! surface label the kernel stores ([`FaceKind`]) and what else it keeps about the face
//! ([`FaceDebug`]). Plain data read from what the kernel already holds; nothing is computed from
//! the face's shape, so a flat face held as a B-spline is a [`FaceKind::Spline`].

/// The surface a kernel stores a face on, as its own label says.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum FaceKind {
    /// A plane given by a frame.
    Plane,
    /// A plane given by three points, as its producer held it.
    PlaneThrough,
    Cylinder,
    Cone,
    Sphere,
    /// The rational patch on a sphere where three equal rounds meet.
    BallPatch,
    Torus,
    /// A non-rational B-spline surface.
    Spline,
    /// A rational B-spline (NURBS) surface.
    Nurbs,
    /// A profile revolved about an axis and placed.
    Revolution,
    /// A blend held by its definition.
    Blend,
    /// A screw-swept wall held by its definition.
    Sweep,
    /// The one face of a mesh body.
    Mesh,
    /// Anything the kernel does not name as one of the kinds above.
    Other,
}

impl FaceKind {
    /// Every kind, in the order a legend lists them.
    pub const ALL: &[FaceKind] = &[
        FaceKind::Plane,
        FaceKind::PlaneThrough,
        FaceKind::Cylinder,
        FaceKind::Cone,
        FaceKind::Sphere,
        FaceKind::BallPatch,
        FaceKind::Torus,
        FaceKind::Spline,
        FaceKind::Nurbs,
        FaceKind::Revolution,
        FaceKind::Blend,
        FaceKind::Sweep,
        FaceKind::Mesh,
        FaceKind::Other,
    ];

    /// Its id: lower-case, the same in every language (`plane`, `ball_patch`, ...).
    #[must_use]
    pub fn id(self) -> &'static str {
        match self {
            FaceKind::Plane => "plane",
            FaceKind::PlaneThrough => "plane_through",
            FaceKind::Cylinder => "cylinder",
            FaceKind::Cone => "cone",
            FaceKind::Sphere => "sphere",
            FaceKind::BallPatch => "ball_patch",
            FaceKind::Torus => "torus",
            FaceKind::Spline => "spline",
            FaceKind::Nurbs => "nurbs",
            FaceKind::Revolution => "revolution",
            FaceKind::Blend => "blend",
            FaceKind::Sweep => "sweep",
            FaceKind::Mesh => "mesh",
            FaceKind::Other => "other",
        }
    }
}

/// Which definition a [`FaceKind::Blend`] face is held by.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BlendKind {
    /// A procedural blend's definition.
    Procedural,
    /// A round of an exact class.
    ExactRound,
    /// An offset sheet.
    Offset,
    /// An offset of a blend held by its definition.
    BlendOffset,
}

impl BlendKind {
    /// Its id: lower-case, the same in every language.
    #[must_use]
    pub fn id(self) -> &'static str {
        match self {
            BlendKind::Procedural => "procedural",
            BlendKind::ExactRound => "exact_round",
            BlendKind::Offset => "offset",
            BlendKind::BlendOffset => "blend_offset",
        }
    }
}

/// The curve a kernel stores an edge (or a revolved profile) on, as its own label says.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum CurveKind {
    Line,
    Circle,
    Ellipse,
    Polyline,
    /// A non-rational B-spline curve.
    Spline,
    /// A rational B-spline (NURBS) curve.
    Nurbs,
    /// The intersection of two surfaces, traced.
    Intersection,
}

impl CurveKind {
    /// Its id: lower-case, the same in every language.
    #[must_use]
    pub fn id(self) -> &'static str {
        match self {
            CurveKind::Line => "line",
            CurveKind::Circle => "circle",
            CurveKind::Ellipse => "ellipse",
            CurveKind::Polyline => "polyline",
            CurveKind::Spline => "spline",
            CurveKind::Nurbs => "nurbs",
            CurveKind::Intersection => "intersection",
        }
    }
}

/// The net of a spline surface: per direction (u, v), its degree, control points and knots (each
/// knot counted as often as it is repeated).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SplineNet {
    pub degree: [usize; 2],
    pub points: [usize; 2],
    pub knots: [usize; 2],
    pub rational: bool,
}

/// What an offset face is an offset of: its definition `S + d n`, the base S's net and the
/// signed distance d along S's normal.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OffsetOf {
    /// The signed distance along the base's normal (mm).
    pub distance: f64,
    /// The base's net.
    pub base: SplineNet,
}

/// What a kernel keeps about one face. Counts are of the face's own loops: an edge used twice
/// by the face (a seam) counts once in `edges` and once in `seam_edges`.
#[derive(Clone, Debug, PartialEq)]
pub struct FaceDebug {
    pub kind: FaceKind,
    /// For a [`FaceKind::Blend`] face, or a round about a circle stored as its [`FaceKind::Torus`]:
    /// the definition it is held by.
    pub blend: Option<BlendKind>,
    /// For a [`FaceKind::Revolution`] face: the curve of its profile.
    pub profile: Option<CurveKind>,
    /// Whether the face is parameterised on a NURBS form kept beside its label (an analytic
    /// surface as SMLib holds it, or a blend's or ball patch's net).
    pub nurbs_form: bool,
    /// The net the face's (u, v) are on, when that is a spline (its NURBS form or its own).
    pub net: Option<SplineNet>,
    /// The face's normal in its shell runs with its surface's natural normal; `None` when no
    /// shell uses the face.
    pub forward: Option<bool>,
    /// Its loops: one outer, the rest inner.
    pub loops: usize,
    /// Distinct edges of its loops.
    pub edges: usize,
    /// Edges its loops run along twice (seams).
    pub seam_edges: usize,
    /// Distinct vertices of its loops (a vertex loop's too).
    pub vertices: usize,
    /// How many of its distinct edges lie on each kind of curve, in [`CurveKind`] order.
    pub edge_curves: Vec<(CurveKind, usize)>,
    /// The modelled rectangle in its (u, v): `[[u0, u1], [v0, v1]]`.
    pub domain: Option<[[f64; 2]; 2]>,
    /// The largest tolerance of its edges and vertices (mm).
    pub tolerance: Option<f64>,
    /// For a face kept as an offset ([`BlendKind::Offset`]): what it is the offset of. `None`
    /// for any other face, a fitted one included.
    pub offset: Option<OffsetOf>,
    /// How far the face's net may be from the surface it stands for (mm): an offset face's
    /// bound off its definition, or a fitted face's fit tolerance (an offset with no certified
    /// sheet it can keep: a crease inside its base, or a knot where it is only C0; or one not asked
    /// to keep its definition, [`crate::OffsetRecord::Net`]). `None` where the net is the face's
    /// own surface.
    pub bound: Option<f64>,
    /// Whether `bound` is proved at every parameter (`Some(true)`), or only checked at samples
    /// (`Some(false)`: built with "Certify geometry" off and not proved yet, or fitted).
    pub proved: Option<bool>,
}

impl FaceDebug {
    /// A face whose kernel says only its kind.
    #[must_use]
    pub fn of_kind(kind: FaceKind) -> FaceDebug {
        FaceDebug {
            kind,
            blend: None,
            profile: None,
            nurbs_form: false,
            net: None,
            forward: None,
            loops: 0,
            edges: 0,
            seam_edges: 0,
            vertices: 0,
            edge_curves: Vec::new(),
            domain: None,
            tolerance: None,
            offset: None,
            bound: None,
            proved: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_kind_is_listed_once_with_its_own_id() {
        let ids: std::collections::BTreeSet<&str> = FaceKind::ALL.iter().map(|k| k.id()).collect();
        assert_eq!(ids.len(), FaceKind::ALL.len());
    }
}
