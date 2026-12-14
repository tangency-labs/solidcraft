//! The values of the operations the router does not ask a kernel through one of kernel-api's
//! families yet (`docs/design/kernel-layer.md` §3): their options and what they report, defined
//! here so every build, the stub build included, names them. Each moved unchanged from solidcore's
//! adapter, which re-exports it where it was.

use crate::record::Vec3;
use crate::record::brep;

/// Why a delete grown past the pick (`delete_faces_grown`) deleted faces beyond it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Growth {
    /// Faces whose every edge borders the pick: a blind hole's floor when its wall is picked.
    Enclosed,
    /// Neighbours the heal shrinks to nothing: the rest of a wedge or tetra, the other wall of
    /// a notch.
    Emptied,
    /// Faces the pick leaves standing with at most one other face to meet: the last side of a
    /// wall whose top, ends and other side are picked.
    Stranded,
    /// The rest of a boss or pocket that what is left of it cannot close round: a box boss
    /// short of a side or its top.
    Lump,
}

/// One piece of an isoparametric curve of a face, inside the face.
#[derive(Clone, Debug, PartialEq)]
pub struct IsoLine {
    /// The curve runs along the surface's first parameter (u runs, v is held), or its second.
    pub along_u: bool,
    /// The parameter held: v when `along_u`, else u.
    pub fixed: f64,
    /// The exact record curve on `interval` of its own parameter.
    pub curve: brep::Curve,
    pub interval: [f64; 2],
    /// The surface parameter that runs along the curve (u when `along_u`, else v), from the
    /// start of `interval` to its end.
    pub span: [f64; 2],
    /// Its points from the start of `interval` to its end, at the chord tolerance asked for.
    pub points: Vec<Vec3>,
}

/// One edge where two bodies meet.
#[derive(Clone, Debug, PartialEq)]
pub struct MeetingEdge {
    /// The edge's record curve, exactly as SMLib made it.
    pub curve: brep::Curve,
    /// Its interval on `curve`.
    pub interval: [f64; 2],
    /// Its points at the chord tolerance asked for, from its start to its end.
    pub points: Vec<Vec3>,
}

/// An offset of a curve along a face (`offset_on_face`).
#[derive(Clone, Debug, PartialEq)]
pub struct FaceOffset {
    /// The offset curve's pieces, each its record curve on its interval, in the source's order.
    pub curves: Vec<(brep::Curve, [f64; 2])>,
    /// The largest distance (mm) found between the curves and the ends of geodesics shot between
    /// the ones they were made through: measured, not proved.
    pub deviation: f64,
    /// The offset was cut where it left the face's boundary.
    pub clipped: bool,
    /// From an edge: the edge's point nearest the point asked, where the link finds the edge
    /// again next time (so it follows the edge as the model changes).
    pub edge_at: Option<Vec3>,
}

/// The direction a ruled strip leaves its edge.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RuledMode {
    /// Along the normal of the face beside the edge.
    Normal,
    /// Continuing the face beside the edge, square to the edge.
    Tangent,
    /// `angle` (radians) from `reference` (default: the face's normal), turned away from the
    /// face about the edge: 0 is the reference, 90° square to it.
    Angle { angle: f64, reference: Option<Vec3> },
    /// Along a fixed vector.
    Direction(Vec3),
}

/// How strips meet at a sharp corner of the chain.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RuledCorners {
    /// Extended (or cut back) until they meet.
    #[default]
    Mitre,
    /// Joined by a sector turning one ruling into the other (inside corners are cut back).
    Round,
}

/// A ruled surface's settings.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ruled {
    /// How far the strip reaches along its rulings (mm, positive).
    pub distance: f64,
    pub mode: RuledMode,
    /// The strip on the other side: every ruling reversed.
    pub flip: bool,
    pub corners: RuledCorners,
    /// A point on the face the directions are taken from, for the edges it borders; elsewhere
    /// the face beside the most picked edges (the first in face order on a tie).
    pub face: Option<Vec3>,
}

/// How a surface continues past its edge.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ExtendMode {
    /// The surface itself, continued.
    #[default]
    Natural,
    /// Continued tangent to the surface across the edge (G1).
    Tangent,
    /// Continued keeping the surface's curvature across the edge (G2).
    Curvature,
    /// A strip built from the picked edges themselves, ruled by straight lines leaving each edge
    /// at the extend options' angle to the surface (0: tangent to it, square to the edge), so a
    /// trimmed edge extends too.
    Law,
}

/// What a repair may do.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RepairOptions {
    /// The widest gap between two free edges that is sewn, mm (> 0).
    pub gap: f64,
    /// Patch the loops of free edges no pair explains (missing faces), and sew the patches in.
    pub patch_holes: bool,
    /// Heal the part's tolerance-scale defects first, when SMLib takes it and its check fails
    /// (`heal_tolerance_defects`); the app passes its preference
    /// (`heals_tolerance_defects`). Off: the repair starts from the part as it is, as
    /// before the heal.
    pub heal_first: bool,
}
/// The inner loops Untrim takes away.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum UntrimHoles<'a> {
    /// Every inner loop of the face.
    All,
    /// The inner loops nearest these points (on or near their edges); none keeps every hole.
    At(&'a [Vec3]),
}

/// What the offset is taken from.
#[derive(Clone, Copy, Debug)]
pub enum OffsetFrom<'a> {
    /// The face's edge nearest the point.
    Edge(Vec3),
    /// Curves lying on the face, each its exact record curve on its interval.
    Curves(&'a [(brep::Curve, [f64; 2])]),
}

/// What a loft end's arrows are drawn from: their foot, the other end's foot, the kernel's frame
/// there (`LoftEndFrame`; each part `None` where it gives none), and the section's outline with
/// its `loft_outline_lengths`.
#[derive(Clone, Copy, Debug)]
pub struct LoftArrowsGiven<'a> {
    pub foot: Vec3,
    pub other: Option<Vec3>,
    pub leaving: Option<Vec3>,
    pub normal: Option<Vec3>,
    pub tangent: Option<Vec3>,
    pub outward: Option<Vec3>,
    pub outline: &'a [Vec3],
    pub lengths: &'a [f64],
}

/// How far an extension goes, over a build's body `B`.
#[derive(Debug)]
pub enum ExtendLimit<'a, B> {
    /// This far from the edge, measured across the surface.
    Distance(f64),
    /// To where it meets a plane, or the surface of a face (extended).
    UpTo(&'a crate::SplitTool<'a, B>),
    /// To where it first runs into a whole body (natural or law): its faces as they are where they
    /// stop all of the extension; where the body is smaller than the extension, the surfaces of
    /// the faces it meets first, extended (as up to one face). An extension that meets no face of
    /// the body from in front, or runs on past those surfaces too, is refused.
    UpToBody(&'a B),
    /// Back to the surface's own bounds (natural only), undoing a trim: a free-form surface's
    /// parameter box, an analytic surface's the box of the face's own span.
    Bounds,
    /// Two faces at each other: two edges picked, the end edge of each of two faces at a corner
    /// they share; each face continued past its edge until it reaches the other's surface, both
    /// cut where they meet and sewn there (natural, tangent or curvature; not law, which builds
    /// a new strip).
    EachOther,
}

/// What an extension of a surface (`extend_surface`) does, over a build's body `B`.
#[derive(Debug)]
pub struct ExtendOptions<'a, B> {
    pub mode: ExtendMode,
    pub limit: ExtendLimit<'a, B>,
    /// Lengthen the edges next to an extended edge to meet the extension. On a face that is its
    /// surface's whole box those edges are parameter lines, which the extension continues.
    pub neighbours: bool,
    /// The law extension's angle to the surface at the edge (radians, between −90° and 90°
    /// exclusive): 0 continues the surface tangent to it; positive turns the strip toward the
    /// side the face's normal points to, negative away. The other modes ignore it.
    pub angle: f64,
}

// Copied as references are, whatever `B` is (a derive would ask `B: Copy`).
impl<B> Clone for ExtendLimit<'_, B> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<B> Copy for ExtendLimit<'_, B> {}
impl<B> Clone for ExtendOptions<'_, B> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<B> Copy for ExtendOptions<'_, B> {}
