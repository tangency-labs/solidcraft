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
    /// To where it first runs into a whole body, any face of it as it is, never extended (natural
    /// or law). An extension part of which never meets the body is refused.
    UpToBody(&'a B),
    /// Back to the surface's own bounds (natural only), undoing a trim: a free-form surface's
    /// parameter box, an analytic surface's the box of the face's own span.
    Bounds,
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

/// A point on a loft section as the app gives it: the section's piece (its segment index, as
/// the section is given) and the fraction of that piece's own parameter, 0 at its start and 1 at
/// its end.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LoftPoint {
    pub piece: usize,
    pub fraction: f64,
}

/// How a loft leaves its first section or arrives at its last, against the loft without it:
/// the direction it leaves in turned by `angle` (degrees, within 85 either way; positive from
/// the section plane's normal towards the section's outward normal) and its strength scaled by
/// `strength` (above 0, below 3). The default, angle 0 and strength 1, is the loft as without it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LoftLeave {
    pub angle: f64,
    pub strength: f64,
}

impl Default for LoftLeave {
    fn default() -> Self {
        Self { angle: 0.0, strength: 1.0 }
    }
}

impl LoftLeave {
    /// The most an end's angle turns, either way (degrees).
    pub const MOST_ANGLE: f64 = 85.0;
    /// An end's strength is below this (and above 0).
    pub const STRENGTH_BELOW: f64 = 3.0;

    /// Whether it leaves as the loft without it does: angle 0 and strength 1.
    pub fn is_default(&self) -> bool {
        self.angle == 0.0 && self.strength == 1.0
    }

    /// Whether its numbers are in range: a finite angle within [`Self::MOST_ANGLE`] either way,
    /// a strength above 0 and below [`Self::STRENGTH_BELOW`].
    pub fn in_range(&self) -> bool {
        self.angle.is_finite()
            && self.angle.abs() <= Self::MOST_ANGLE
            && self.strength.is_finite()
            && self.strength > 0.0
            && self.strength < Self::STRENGTH_BELOW
    }
}

/// A loft's shape control: its connectors, each one point on every section in the order the
/// sections are given, how it leaves its first and arrives at its last section given, and how
/// smoothly it meets each end section's extrusion (`continuity`, `g0` at both ends: as without
/// it). Moved unchanged from solidcore's adapter, whose free functions turn it into solidcore's
/// loft ends.
#[derive(Clone, Debug, PartialEq)]
pub struct LoftShape {
    pub connectors: Vec<Vec<LoftPoint>>,
    pub leave: [LoftLeave; 2],
    pub continuity: [crate::Continuity; 2],
    /// The draft (radians) each end above `g0` leaves along: 0 square to the section's plane,
    /// otherwise along the section's extrusion drafted by it, outward from its inside when
    /// positive (a body's drafted walls, where the section is its face).
    pub draft: [f64; 2],
}

impl Default for LoftShape {
    fn default() -> Self {
        Self { connectors: Vec::new(), leave: [LoftLeave::default(); 2], continuity: [crate::Continuity::G0; 2], draft: [0.0; 2] }
    }
}

impl LoftShape {
    /// Whether it changes nothing: no connector, both ends at their default and at `g0`.
    pub fn is_plain(&self) -> bool {
        self.connectors.is_empty() && self.leaves_default() && self.free_ends()
    }

    /// Whether both ends only pass through their sections (`g0`).
    pub fn free_ends(&self) -> bool {
        self.continuity == [crate::Continuity::G0; 2]
    }

    /// Whether both ends leave as the loft without them does.
    pub fn leaves_default(&self) -> bool {
        self.leave.iter().all(LoftLeave::is_default)
    }
}

/// What a loft with no end condition does at a point of its first or last section (#16528): what
/// an end's angle and strength act on there.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LoftEndFrame {
    /// The point, on the loft.
    pub foot: Vec3,
    /// The unit direction the loft leaves the section in, into the loft.
    pub leaving: Vec3,
    /// The length of the loft's derivative across the sections there, the parameter across them
    /// running from 0 to 1.
    pub speed: f64,
    /// The section's unit tangent there.
    pub tangent: Vec3,
    /// The section plane's unit normal towards the loft; `None` where the section does not lie
    /// in a plane.
    pub normal: Option<Vec3>,
    /// The section's unit outward normal in its plane there (the side a positive angle turns
    /// to); `None` with `normal`.
    pub outward: Option<Vec3>,
}

/// A connector the loft shows: one given (its place in the list), or a pair of vertices the
/// matching found by itself (`None`), with its point on every section in the order given.
#[derive(Clone, Debug, PartialEq)]
pub struct LoftShown {
    pub connector: Option<usize>,
    pub points: Vec<LoftPoint>,
}
