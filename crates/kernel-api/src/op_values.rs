//! The values of the operations the router does not ask a kernel through one of kernel-api's
//! families yet (`docs/design/kernel-layer.md` §3): their options and what they report, defined
//! here so every build, the stub build included, names them. Each moved unchanged from solidcore's
//! adapter, which re-exports it where it was.

use crate::record::Vec3;
use crate::record::brep;
use crate::sweep::SpaceBezier;

/// Why a delete grown past the pick (`delete_faces_grown`) deleted faces beyond it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Growth {
    /// The other pieces of a picked curved face, which the body holds as several faces on one
    /// surface: a round opened by a later cut and parted along its surface's seam.
    Continued,
    /// Faces whose every edge borders the pick: a blind hole's floor when its wall is picked.
    Enclosed,
    /// Neighbours the heal shrinks to nothing: the rest of a wedge or tetra, the other wall of
    /// a notch.
    Emptied,
    /// Faces the pick leaves standing with at most one other face to meet: the last side of a
    /// wall whose top, ends and other side are picked, or the small end face that closed the
    /// picked strip of a chamfer when the strip past it was deleted.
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
    /// Whether it runs along an edge the first body already has (it ends on the second there), so
    /// only the second body's imprint shows it. These come after the others.
    pub on_own_edge: bool,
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
    /// From curves: the side of them that was asked for (before any flip), which
    /// [`OffsetToward::Side`] asks for again wherever the curves go. None from an edge, and where
    /// a point lies on the left of some of the curves and on the right of others.
    pub side: Option<CurveSide>,
}

/// A side of a curve lying on a face, seen along the curve's direction with the normal of the
/// face's surface (`S_u x S_v`) pointing up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CurveSide {
    Left,
    Right,
}

/// The side of curves lying on a face that their offset goes to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum OffsetToward {
    /// The side of each curve that this point of the face is on.
    Point(Vec3),
    /// This side of every curve, which stays the same side however the curves move.
    Side(CurveSide),
}

impl From<Vec3> for OffsetToward {
    fn from(point: Vec3) -> Self {
        Self::Point(point)
    }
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
    /// One chain edge and its prior traversal direction `(point, tangent)` saved when an edit
    /// changes `edges`: if the current chain runs the opposite way along that edge, the stitched
    /// sheet is turned over so downstream offsets and thickens stay on the same side (#43662).
    /// `None` keeps the natural chain direction (every unedited or older feature).
    pub chain_side: Option<(Vec3, Vec3)>,
}

/// How a surface continues past its edge.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ExtendMode {
    /// The surface itself, continued.
    #[default]
    Natural,
    /// Continued flat, tangent to the surface across the edge (G1): straight along the
    /// surface's tangent there, never bending.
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
/// The inner loops Untrim takes away: [`crate::modelling::UntrimHoles`], named here too.
pub use crate::modelling::UntrimHoles;

/// What Untrim does with a face's outer boundary.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UntrimOuter {
    /// Kept as it is.
    Kept,
    /// Back on the surface's natural bounds: a free-form surface's own, an analytic surface's the
    /// face's own span.
    Span,
    /// As [`UntrimOuter::Span`], and a surface of revolution (a cylinder, cone, sphere, torus)
    /// grown past the face's span to its full turn, and to its poles, wherever it closes; a
    /// direction that doesn't close (a cylinder's height) keeps the span (#34053).
    Full,
}

impl From<bool> for UntrimOuter {
    /// `true`: [`UntrimOuter::Span`] (what `outer` asked before [`UntrimOuter::Full`]); `false`:
    /// [`UntrimOuter::Kept`].
    fn from(outer: bool) -> Self {
        if outer { Self::Span } else { Self::Kept }
    }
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
    /// the faces it meets first, extended (as up to one face). Where it meets no face from in front
    /// but passes beside a surface body, the surfaces of the faces along that body's border stop
    /// it, extended. An extension that none of these stops, or that passes beside a solid, is
    /// refused.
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
    /// The law extension's reference face, by a point on it: the face beside the picked edges
    /// the angle is measured from and the strip leaves, away from it. It matters for an edge
    /// between two faces; `None` takes the face beside the most picked edges, as Surface › Ruled
    /// does. The other modes refuse it.
    pub face: Option<Vec3>,
}

/// What is said of [`ExtendNote::TangentFollowsSurface`]: a tangent extension that could not run
/// off flat and follows the surface instead, bending with it.
pub const TANGENT_FOLLOWS_THE_SURFACE: &str =
    "Tangent could not run off flat from these edges (flat strips off them would not meet), so the extension follows the surface and bends with it";

/// What a caller may want to say about a surface extension that built (`extend_surface_noted`).
/// A copy of solidcore's, which the adapter converts.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum ExtendNote {
    /// The distance is met at the middle of the side the edge runs along only, not all along the
    /// edge: the face is its surface's whole box, its rows across that side are not one row
    /// moved, and the edge's offset across the surface could not be built at that distance (it
    /// folds over itself, leaves the surface, or the surface cannot be continued under it), so the
    /// surface grew past the side by one step, as before.
    MiddleOnly {
        /// The picked point of the edge.
        at: Vec3,
        /// The longest distance the offset is built to, where the kernel names one.
        uniform_up_to: Option<f64>,
        /// Why the offset across the surface was not built, in the kernel's words.
        why: String,
    },
    /// The extension of a one-face sheet could not be checked for running back through the face
    /// it extends (#34464): the reads that look for that crossing failed, so the extension is
    /// built as it was before the check, unchecked rather than shown to pass.
    SelfCrossingUnchecked {
        /// Why the check could not be made, in the kernel's words.
        why: String,
    },
    /// A tangent extension of an edge trimmed within a curved surface could not run off flat
    /// (flat strips off the picked edges would not meet), so the trim grew along the surface
    /// instead and the extension bends with it.
    TangentFollowsSurface,
    /// A law extension off edges between two faces (a solid's edges, a sheet's seams): the result
    /// is the strip alone, a new surface body whose faces are made from those edges, and the body
    /// extended is left as it is (#35407).
    StandsAlone,
    /// Said beside [`ExtendNote::StandsAlone`]: no reference face was given ([`ExtendOptions::face`])
    /// and the picked edges don't settle it, two faces lying beside equally many of them (one
    /// picked edge's always do). The strip leaves the one, its angle measured from it; the other
    /// would turn it another way.
    ReferenceFaceTaken {
        /// A point on the face taken, clear of its edges, in the body's frame, and one on the
        /// other face: what `face` takes to use it instead. `None` where the kernel finds none.
        points: Option<(Vec3, Vec3)>,
    },
    /// An extension up to a whole body ends past that body, wholly or in part: there it stops on
    /// the surfaces of the body's faces, extended, and its end stays free.
    EndsPastBody {
        /// A point of the free end, off the body.
        at: Vec3,
        /// How far from the body the farthest of the places measured along the free end lies: the end
        /// runs at least this far from it, and may run farther between two of those places.
        farthest: f64,
        /// How many edges of the extension were seen to end off the body.
        edges: usize,
        /// Why the rest of the end could not be measured, in the kernel's words: more of it may end
        /// off the body, and farther. `None` where all of it was measured.
        unchecked: Option<String>,
    },
    /// The end of an extension up to a whole body, which stops on the surfaces of the body's faces,
    /// extended, could not be measured against the body everywhere, and nowhere it could be was it
    /// off it: it may end past the body ([`ExtendNote::EndsPastBody`]) unseen.
    EndUnchecked {
        /// Why the end could not be measured, in the kernel's words.
        why: String,
    },
    /// A face of a sheet of several went back to its surface's bounds but was not sewn back to
    /// the faces it shared edges with, so it is left apart from them, its edges there open
    /// (#34039).
    BoundsLeftApart {
        /// Why it was not sewn back.
        why: BoundsApart,
    },
}

/// Why faces of a sheet back on their surfaces' bounds are not sewn as they were
/// ([`ExtendNote::BoundsLeftApart`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BoundsApart {
    /// Their bounds no longer meet the faces beside them along the edges they shared.
    Parted,
    /// A face would lie along an edge of another face that is not where the two were sewn, nor
    /// runs on from there.
    LiesAlong,
    /// A face of the sheet is held to the others by a corner alone, and sewing the faces back
    /// along their edges would let it go.
    HeldByACorner,
    /// The kernel failed sewing them.
    NotSewn {
        /// Why, in the kernel's words.
        why: String,
    },
}

/// What a caller may want to say about a ruled surface that built (`ruled_surface_noted`): a strip
/// that can't be the asked width out from its edge all along, or a saved side reference that could
/// no longer be found on the chain.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum RuledNote {
    /// The edge bends tighter than the strip is wide, so the strip folds over itself.
    Folds {
        /// The point of the edge where it bends the tightest.
        at: Vec3,
        /// The widest strip that does not fold there.
        up_to: f64,
    },
    /// The strip is flat and runs into itself further along: across the neck of a horseshoe.
    CrossesItself {
        /// The middle of the edge.
        at: Vec3,
    },
    /// The edge saved to keep the strip's side after an edit could not be found on the chain, so
    /// the strip fell back to its natural side (#43662).
    SideNotFound {
        /// The saved point that was looked for on the chain.
        at: Vec3,
    },
}

/// Where an extended surface has come away from a sheet a side of it lay on (`side_parted`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SidePart {
    /// The point of the side's new stretch farthest from that sheet.
    pub at: Vec3,
    /// How far it is from it, the shortest way (mm).
    pub gap: f64,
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
/// An end above `g0` takes a strength alone: it scales how far the loft runs on along the
/// direction its continuity sets.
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
    /// Whether a section loop that is one full circle, after a full circle on a parallel section,
    /// starts at the angle the circle before starts at (`true`, the default: where a circle was
    /// drawn from does not twist the walls), or keeps the start it was drawn from (`false`: a
    /// ruled loft between circles drawn a quarter turn apart is a hyperboloid). Only the plain
    /// skin moves a circle's start; with connectors or an end angle every start is kept anyway.
    pub align_circle_seams: bool,
    /// The sections are spaced as before #33625, by the distances between their homogeneous
    /// control points, so a loft through arcs, ellipses or conics keeps the shape it was made with
    /// then. Off, they are spaced by points on them, and where the loft lies does not change it.
    pub homogeneous_spacing: bool,
    /// An end above `g0` between two circles leaves by the distances between their arcs' control
    /// points, as before #38055, so a loft made then keeps the shape it had, creased at the arcs'
    /// ends. Off, it leaves by the distances between the circles' points: round about one axis.
    pub control_point_ends: bool,
    /// Where an open section has fewer curves than another, its longest is cut in half, and of two
    /// equally long ones always the last. Off, the rounding of their lengths says which, as before
    /// #38790, so a loft made then keeps its shape, but one moved by a hair can come out as another.
    /// Closed sections are matched the old way whatever it says.
    pub steady_halves: bool,
}

impl Default for LoftShape {
    fn default() -> Self {
        Self {
            connectors: Vec::new(),
            leave: [LoftLeave::default(); 2],
            continuity: [crate::Continuity::G0; 2],
            draft: [0.0; 2],
            align_circle_seams: true,
            homogeneous_spacing: false,
            control_point_ends: false,
            steady_halves: false,
        }
    }
}

impl LoftShape {
    /// Whether it changes nothing: no connector, both ends at their default and at `g0`, the
    /// sections spaced as a new loft's.
    pub fn is_plain(&self) -> bool {
        self.connectors.is_empty() && self.leaves_default() && self.free_ends() && !self.homogeneous_spacing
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

/// One station of a bridge or patch boundary: where the bridge starts, the direction it leaves in, and what the
/// support surface does there along that direction.
#[derive(Clone, Copy, Debug)]
pub struct Frame {
    /// The point on the boundary.
    pub p: Vec3,
    /// Unit direction the bridge leaves *towards the other boundary*, in the tangent plane of
    /// the support surface at `p`.
    pub leave: Vec3,
    /// The support surface's curvature vector along `leave` (zero on a plane).
    pub bend: Vec3,
    /// The arclength derivative of `bend` along `leave` (zero on a plane).
    pub bend_change: Vec3,
}

/// What the face a match rebuilds does along its seam, the target's edges it is moved to.
#[derive(Clone, Copy, Debug)]
pub enum MatchSeam {
    /// It repeats the target's own face there, up to this order.
    Continue(crate::Continuity),
    /// The seam lies in a mirror plane, which the face leaves square, so that its mirror image
    /// carries on from it smoothly: the plane, `None` for the one the seam lies in.
    Mirror(Option<crate::record::Plane>),
}

impl From<crate::Continuity> for MatchSeam {
    fn from(order: crate::Continuity) -> MatchSeam {
        MatchSeam::Continue(order)
    }
}

/// One boundary of a patch: the stations along it, and how much of the surface it was taken from
/// the patch repeats there.
#[derive(Clone, Debug)]
pub struct Boundary {
    /// The stations along the boundary, in the order they run: the end of one boundary meets the
    /// start of the next, and the last meets the first.
    pub frames: Vec<Frame>,
    /// How much of the neighbouring surface the patch repeats at this boundary.
    pub order: crate::Continuity,
}

/// A fillet radius along an edge, or a chain of edges (`HeldKernel::fillet_variable`): a clamped
/// B-spline of the position along it (0 at the end the round starts from, 1 at the other), given
/// by its degree, knots and control radii. The radius is a smooth curve
/// shaped by its control radii, each pulling it toward itself near its Greville position.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct RadiusSpline {
    pub degree: usize,
    pub knots: Vec<f64>,
    pub radii: Vec<f64>,
}

impl RadiusSpline {
    /// Through (position, radius) points sorted by position from 0 to 1: straight between them,
    /// or `smooth` (cubic pieces with Catmull-Rom slopes, C¹ through every point).
    pub fn through(pts: &[(f64, f64)], smooth: bool) -> RadiusSpline {
        if !smooth || pts.len() < 3 {
            let mut knots = vec![0.0];
            knots.extend(pts.iter().map(|p| p.0));
            knots.push(1.0);
            return RadiusSpline { degree: 1, knots, radii: pts.iter().map(|p| p.1).collect() };
        }
        let n = pts.len();
        let at = |i: usize| pts.get(i).copied().unwrap_or((0.0, 0.0));
        let slope = |i: usize| {
            let (a, b) = (at(i.saturating_sub(1)), at((i + 1).min(n - 1)));
            if b.0 > a.0 { (b.1 - a.1) / (b.0 - a.0) } else { 0.0 }
        };
        RadiusSpline::hermite(pts, &(0..n).map(slope).collect::<Vec<_>>())
    }

    /// The C¹ cubic spline through (position, radius) points with those slopes at them.
    fn hermite(pts: &[(f64, f64)], slopes: &[f64]) -> RadiusSpline {
        let mut knots = vec![0.0; 4];
        let mut radii: Vec<f64> = pts.first().map(|p| p.1).into_iter().collect();
        for (i, (ends, along)) in pts.windows(2).zip(slopes.windows(2)).enumerate() {
            let ([(t0, r0), (t1, r1)], [s0, s1]) = (ends, along) else { continue };
            let h = t1 - t0;
            radii.extend([r0 + s0 * h / 3.0, r1 - s1 * h / 3.0, *r1]);
            knots.extend(if i + 2 == pts.len() { vec![1.0; 4] } else { vec![*t1; 3] });
        }
        RadiusSpline { degree: 3, knots, radii }
    }

    /// The slope at each of `pts` (three or more, in order of position) of the parabola through it
    /// and its two neighbours, an end's of the one through the three points at that end.
    fn parabola_slopes(pts: &[(f64, f64)]) -> Vec<f64> {
        let last = pts.len().saturating_sub(1);
        (0..=last)
            .map(|i| {
                let k = i.clamp(1, last.saturating_sub(1).max(1));
                let (Some(&(t0, r0)), Some(&(t1, r1)), Some(&(t2, r2))) = (pts.get(k - 1), pts.get(k), pts.get(k + 1)) else { return 0.0 };
                let (first, second) = ((r1 - r0) / (t1 - t0), (r2 - r1) / (t2 - t1));
                let bend = (second - first) / (t2 - t0);
                let t = pts.get(i).map_or(t1, |p| p.0);
                first + bend * (2.0 * t - t0 - t1)
            })
            .collect()
    }

    /// [`RadiusSpline::through`] (position, radius) points in any order, checked: 2 to 100 of
    /// them, positions from 0 to 1 with both ends given (points at one position are one).
    pub fn of_points(points: &[(f64, f64)], smooth: bool) -> crate::error::Result<RadiusSpline> {
        if points.len() < 2 || points.len() > 100 {
            return Err(crate::KernelError::Invalid("a variable radius needs 2…100 points".into()));
        }
        if points.iter().any(|(t, _)| !(t.is_finite() && (0.0..=1.0).contains(t))) {
            return Err(crate::KernelError::Invalid("radius positions run from 0 to 1 along the edge".into()));
        }
        let mut pts = points.to_vec();
        pts.sort_by(|a, b| a.0.total_cmp(&b.0));
        pts.dedup_by(|a, b| (a.0 - b.0).abs() < 1e-9);
        if pts.first().map(|p| p.0) != Some(0.0) || pts.last().map(|p| p.0) != Some(1.0) || pts.len() < 2 {
            return Err(crate::KernelError::Invalid("give the radius at both ends of the edge".into()));
        }
        Ok(RadiusSpline::through(&pts, smooth))
    }

    /// The law through some of the `points` (each `[position, radius, reach]`, in order of position
    /// from 0 to 1; `reach` how far the round's edge lies from the rounded edge there) that keeps
    /// the round's edge within `tolerance` of all of them, and half-way between neighbours: a C¹
    /// cubic with the points' own slopes where that can, else straight between points. `None` where
    /// the 100 control radii a law may have are too few for either. The round's edge moves with the
    /// radius in proportion to `reach` over it. Half-way, the radius is the neighbours' middle less
    /// what the points' bend there takes off it, by the lesser of their bends at the two: none
    /// beside a corner. (Against the middle alone, a smooth law of points further apart than the
    /// tolerance's chord missed however many it ran through, and came out as straight pieces.)
    pub fn following(points: &[[f64; 3]], tolerance: f64) -> crate::error::Result<Option<RadiusSpline>> {
        const MOST: usize = 100;
        let ordered = points.windows(2).all(|w| matches!(w, [a, b] if a[0] < b[0]));
        let ends = points.first().map(|p| p[0]) == Some(0.0) && points.last().map(|p| p[0]) == Some(1.0);
        if points.len() < 2 || !ordered || !ends || !points.iter().flatten().all(|x| x.is_finite()) || points.iter().any(|p| p[1] <= 0.0) {
            return Err(crate::KernelError::Invalid("a law's points run in order of position from 0 to 1, each with a radius".into()));
        }
        let point = |i: usize| points.get(i).copied().unwrap_or_default();
        let last = points.len() - 1;
        // The points' second divided difference at each inner one: half the law's second derivative.
        let bend = |i: usize| -> Option<f64> {
            let [a, b, c] = points.get(i.checked_sub(1)?..=i + 1)? else { return None };
            Some(((c[1] - b[1]) / (c[0] - b[0]) - (b[1] - a[1]) / (b[0] - a[0])) / (c[0] - a[0]))
        };
        let half_way = |i: usize| -> [f64; 3] {
            let (a, b) = (point(i), point(i + 1));
            let bend = match (bend(i), bend(i + 1)) {
                (Some(p), Some(q)) if p * q <= 0.0 => 0.0,
                (Some(p), Some(q)) => {
                    if p.abs() <= q.abs() {
                        p
                    } else {
                        q
                    }
                }
                (p, q) => p.or(q).unwrap_or(0.0),
            };
            let h = b[0] - a[0];
            [0.5 * (a[0] + b[0]), 0.5 * (a[1] + b[1]) - 0.25 * bend * h * h, 0.5 * (a[2] + b[2])]
        };
        for smooth in [true, false] {
            // A cubic span takes three control radii, a straight one one.
            let most = if smooth { (MOST - 1) / 3 + 1 } else { MOST };
            // Which points the law runs through: five evenly, then in each round the worst missed
            // between each two.
            let mut through: Vec<usize> = (0..=4).map(|k| k * last / 4).collect();
            through.dedup();
            if smooth && through.len() < 3 {
                continue;
            }
            loop {
                let pts: Vec<(f64, f64)> = through.iter().map(|&i| (point(i)[0], point(i)[1])).collect();
                let law = if smooth { RadiusSpline::hermite(&pts, &RadiusSpline::parabola_slopes(&pts)) } else { RadiusSpline::through(&pts, false) };
                let off = |[t, r, reach]: [f64; 3]| (law.eval(t) - r).abs() * reach / r;
                let mut missed = false;
                let mut add = Vec::new();
                for ends in through.windows(2) {
                    let [from, to] = ends else { continue };
                    let mut worst: Option<(f64, usize)> = None;
                    for i in *from..*to {
                        let (a, middle) = (point(i), half_way(i));
                        // A miss half-way is mended by the end of its own stretch the law does not run through.
                        for (e, at) in [(off(a), i), (off(middle), if i > *from { i } else { i + 1 })] {
                            if e.is_nan() || e > tolerance {
                                missed = true;
                                if at > *from && at < *to && worst.is_none_or(|(w, _)| e > w) {
                                    worst = Some((e, at));
                                }
                            }
                        }
                    }
                    add.extend(worst.map(|(_, i)| i));
                }
                if !missed && law.radii.iter().all(|r| *r > 0.0) {
                    return Ok(Some(law));
                }
                if add.is_empty() || through.len() + add.len() > most {
                    break;
                }
                through.extend(add);
                through.sort_unstable();
            }
        }
        Ok(None)
    }

    /// Greville abscissae: where each control radius sits along the edge.
    pub fn greville(&self) -> Vec<f64> {
        (0..self.radii.len()).map(|j| self.knots.iter().skip(j + 1).take(self.degree).sum::<f64>() / self.degree as f64).collect()
    }

    /// The radius at position `t`.
    pub fn eval(&self, t: f64) -> f64 {
        use solidcore_nurbs::basis::{Side, local_basis};
        let t = t.clamp(0.0, 1.0);
        // At the end of the domain the closing span's left limit holds.
        let side = if t >= 1.0 { Side::Left } else { Side::Right };
        self.radii.iter().enumerate().filter_map(|(j, r)| Some(local_basis(self.knots.get(j..=j + self.degree + 1)?, t, side, 0).first()? * r)).sum()
    }

    /// The same radius with its positions taken from the other end.
    pub fn reversed(&self) -> RadiusSpline {
        RadiusSpline {
            degree: self.degree,
            knots: self.knots.iter().rev().map(|k| 1.0 - k).collect(),
            radii: self.radii.iter().rev().copied().collect(),
        }
    }

    /// The same radius with one more control radius: the knot `u` inserted (Boehm), which leaves
    /// the curve as it was. None for `u` at or beyond an end, on an existing knot, or a spline
    /// already at 100 control radii.
    pub fn insert(&self, u: f64) -> Option<RadiusSpline> {
        let (n, p) = (self.radii.len(), self.degree);
        if !(u > 1e-6 && u < 1.0 - 1e-6) || n >= 100 || self.knots.iter().any(|k| (k - u).abs() < 1e-6) {
            return None;
        }
        // The span holding u: knots[k] <= u < knots[k + 1], p <= k < n.
        let k = (p..n).rev().find(|i| self.knots.get(*i).is_some_and(|x| *x <= u))?;
        let mut radii = Vec::with_capacity(n + 1);
        radii.extend_from_slice(self.radii.get(..=k - p)?);
        for i in k - p + 1..=k {
            let (lo, hi) = (*self.knots.get(i)?, *self.knots.get(i + p)?);
            let a = (u - lo) / (hi - lo);
            radii.push((1.0 - a) * self.radii.get(i - 1)? + a * self.radii.get(i)?);
        }
        radii.extend_from_slice(self.radii.get(k..)?);
        let mut knots = self.knots.clone();
        knots.insert(k + 1, u);
        Some(RadiusSpline { degree: self.degree, knots, radii })
    }

    /// The same spline without control radius `j` and the inner knot nearest its position: the
    /// curve changes around it, the ends stay. None for an end radius or a spline with no inner
    /// knot to remove.
    pub fn remove(&self, j: usize) -> Option<RadiusSpline> {
        let (n, p) = (self.radii.len(), self.degree);
        if j == 0 || j + 1 >= n || n <= p + 1 {
            return None;
        }
        let at = *self.greville().get(j)?;
        let inner = p + 1..n;
        let drop = inner.min_by(|a, b| (self.knots[*a] - at).abs().total_cmp(&(self.knots[*b] - at).abs()))?;
        let mut knots = self.knots.clone();
        knots.remove(drop);
        let mut radii = self.radii.clone();
        radii.remove(j);
        Some(RadiusSpline { degree: self.degree, knots, radii })
    }

    /// Refused unless it is a clamped B-spline from 0 to 1 of degree 1 to 3 with 2 to 100 control
    /// radii, positive along the edge and zero at most at one end.
    pub fn check(&self) -> crate::error::Result<()> {
        let (n, deg) = (self.radii.len(), self.degree);
        if !(1..=3).contains(&deg) || !(2..=100).contains(&n) || n <= deg || self.knots.len() != n + deg + 1 {
            return Err(crate::KernelError::Invalid(
                "a radius spline has degree 1…3, 2…100 control radii and as many knots as both and one more".into(),
            ));
        }
        let clamped = self.knots.iter().take(deg + 1).all(|k| *k == 0.0) && self.knots.iter().skip(n).all(|k| *k == 1.0);
        if !clamped || !self.knots.iter().all(|k| k.is_finite()) || self.knots.windows(2).any(|w| w[1] < w[0]) {
            return Err(crate::KernelError::Invalid("radius spline knots rise from 0 to 1, repeated degree + 1 times at each end".into()));
        }
        if self.radii.iter().any(|r| !(r.is_finite() && (*r == 0.0 || *r > 1e-6) && *r < 1e6)) {
            return Err(crate::KernelError::Invalid("fillet radii must be positive (zero only at an end)".into()));
        }
        let zeros: Vec<usize> = (0..n).filter(|i| self.radii.get(*i) == Some(&0.0)).collect();
        if !matches!(zeros[..], [] | [0]) && zeros[..] != [n - 1] {
            return Err(crate::KernelError::Invalid("the radius may be zero at one end of the edge only".into()));
        }
        // Positive inside the edge (a zero end is given exactly, as a control radius).
        if (1..200).any(|k| self.eval(k as f64 / 200.0) <= 1e-6) {
            return Err(crate::KernelError::Invalid("the radius must stay positive along the edge".into()));
        }
        Ok(())
    }
}

/// The radius a fillet taper gives one edge: its positions from `start`. (Not
/// [`crate::modelling::Taper`], a tapered extrusion.)
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Taper {
    pub start: Vec3,
    pub spline: RadiusSpline,
}

/// A section of a surface loft in space: either a planar chain of sketch segments on its plane,
/// or a chain of 3D sketch curves ([`crate::PointPath`]).
#[derive(Clone, Debug)]
pub enum SpaceLoftSection {
    Planar { plane: crate::record::Plane, segs: Vec<crate::record::Seg2> },
    Space(crate::PointPath),
}

/// What pairs the sections of a surface loft in space ([`SpaceLoftSection`]) beside the order of
/// their curves.
#[derive(Clone, Copy, Debug)]
pub enum SpaceLoftGuides<'a> {
    /// Guide rails (polylines from the first section to the last), `fit` saying how they reshape
    /// the sections between; none: the plain loft.
    Rails { rails: &'a [Vec<Vec3>], fit: crate::RailFit },
    /// Connectors, each a point on every section, in the sections' order.
    Connectors(&'a [Vec<SpaceLoftPoint>]),
}

/// A section of a loft through closed sections, one of them at least a body's edges. `B` is the
/// kernel's body.
#[derive(Debug)]
pub enum ClosedLoftSection<'a, B: ?Sized> {
    /// A closed chain of `body`'s edges, each picked by a point on it.
    Edges { body: &'a B, edges: &'a [crate::record::Vec3] },
    /// A closed chain of sketch curves, and which segments of a planar one are the chord after the
    /// segment before on one drawn curve the sketch gives only as chords (none given: none). A
    /// path in space says so itself: a polyline is one drawn curve.
    Curves { section: &'a SpaceLoftSection, chords: &'a [bool] },
}

/// A point of a loft section drawn in a 3D sketch ([`SpaceLoftSection::Space`]) and where on it:
/// the piece of its path (one drawn curve) and the fraction (0 to 1) of that piece in the path's
/// direction, each span of the piece an equal share.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpaceLoftPoint {
    pub at: Vec3,
    pub piece: usize,
    pub fraction: f64,
}

/// What a search for the largest blend size that fits found: the largest size it built, with its
/// result, or (none built) the smallest size it tried and that candidate's own refusal, so a
/// caller can describe what was tried instead of repeating the first refusal's estimate. `B` is
/// the kernel's body and `E` its error. A copy of solidcore's `FitSearch`, which the adapter
/// converts.
pub struct FitSearch<B, E> {
    /// The largest size built, with its result.
    pub found: Option<(f64, B)>,
    /// When nothing built: the smallest size tried and how it failed.
    pub smallest_refused: Option<(f64, E)>,
    /// How many candidates were built or refused (the search's work).
    pub tried: usize,
}

/// What the nearest points of two faces held to a section plane are
/// (`Body::nearest_in_section`). A copy of solidcore's, which the adapter converts.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SectionNearest {
    /// Each face's point in the section, within `tol` of its plane, and their distance, settled
    /// to `tol` (what the points still have to go, at the rate they slow, is no more than `tol`).
    Found {
        /// The first face's point, then the second's.
        points: [[f64; 3]; 2],
        /// Their distance.
        gap: f64,
    },
    /// A face with no nearest point, or no normal at one (a point off the face).
    NoAnswer,
    /// A face that does not reach the section: parallel to it off it, or trimmed short of it.
    OffSection,
    /// The points not settled when the kernel's turns ran out: the distance is not established.
    Unsettled,
}

/// The arc a run turns along: from the run's first end round `axis` (right-hand rule) by `sweep`
/// to its second, on the circle about `centre` of `radius`. A copy of solidcore's, which the
/// adapter converts.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RunArc {
    /// The circle's centre.
    pub centre: [f64; 3],
    /// The unit axis it turns about.
    pub axis: [f64; 3],
    /// The circle's radius.
    pub radius: f64,
    /// The angle it turns through, radians, more than 0 and less than a whole turn.
    pub sweep: f64,
}

/// How two bodies meet along a [`Contact`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ContactKind {
    /// An edge of one body on a planar face of the other, in an open inside corner.
    InsideCorner,
    /// An edge of each body side by side, the faces beside them flush.
    Flush,
}

/// A place where two bodies meet along a straight run or an arc (`Body::contacts_with`), in
/// record indices. A copy of solidcore's, which the adapter converts.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Contact {
    /// Whether it is an inside corner or flush edges.
    pub kind: ContactKind,
    /// `(body, face)`, the body 0 or 1 as given. Inside corner: the face the edge lies on, then
    /// the face beside the edge rising from it. Flush: the two flush faces, body 0's first.
    pub faces: [(usize, usize); 2],
    /// `(body, edge)`: the edge lying on the other body (inside corner), body 0's edge (flush).
    pub edge: (usize, usize),
    /// The stretch where the bodies meet, its two ends.
    pub run: [[f64; 3]; 2],
    /// The arc the run turns along between its ends; None for a straight run.
    pub arc: Option<RunArc>,
    /// The gap across the contact at the run's ends; negative where the bodies overlap.
    pub gap: [f64; 2],
    /// The unit direction off the run into the open space beside it, for
    /// `Body::open_stretches` (straight runs only).
    pub air: [f64; 3],
}

/// A stretch of a run that a body leaves open (`Body::open_stretches`). A copy of solidcore's,
/// which the adapter converts.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OpenStretch {
    /// Where it starts and ends along the run, from 0 at its first end to 1 at its second.
    pub t: [f64; 2],
    /// Its two ends on the run.
    pub run: [[f64; 3]; 2],
    /// The gap at its two ends, taken along the run from the run's own.
    pub gap: [f64; 2],
}

/// Which face of a channel fill something is about. A copy of solidcore's, which the adapter
/// converts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FillSide {
    /// The face (across the toes, the side the walls start from).
    Face,
    /// The second face, closing the far side between the wall ends.
    Second,
}

/// How one side of a channel fill is closed between its toes. A copy of solidcore's, which the
/// adapter converts.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Contour {
    /// A straight chord between the toes.
    Flat,
    /// An arc through the toes, its crest `height` off the chord, the toes sharp.
    Convex {
        /// The crest's height above the chord (> 0).
        height: f64,
    },
    /// The convex arc with its toes blended: run out tangentially `overlap` past each toe.
    ConvexBlended {
        /// The crest's height above the chord (> 0).
        height: f64,
        /// How far the blend runs past each toe (>= 0; 0 is the plain convex face).
        overlap: f64,
    },
    /// An arc through the toes dipping `depth` below the chord.
    Concave {
        /// How deep the arc dips below the chord (> 0).
        depth: f64,
    },
}

/// How a channel is filled: every option set (the caller gives the defaults). A copy of
/// solidcore's, which the adapter converts.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FillOptions {
    /// The face's contour.
    pub face: Contour,
    /// The second face's contour, closing the far side between the wall ends; `None` for a
    /// flat one. Used where the channel is open on the far side and filled whole.
    pub second_face: Option<Contour>,
    /// The depth (measured from the deeper toe along the depth normal, or from the chord);
    /// `None` fills the whole channel.
    pub depth: Option<f64>,
    /// The face's toes run out this far past each toe along its side, a circle tangent to the
    /// side and to the face; `None` keeps them sharp. Not with [`Contour::ConvexBlended`].
    pub run_out: Option<f64>,
}

/// What a caller may want to report about a channel fill that built. A copy of solidcore's,
/// which the adapter converts.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub enum FillNote {
    /// The depth asked for is deeper than the channel, which is closed where its walls meet:
    /// the whole channel is filled, no deeper.
    DeeperThanChannel {
        /// The depth asked for.
        asked: f64,
        /// The channel's depth.
        channel: f64,
    },
    /// The depth asked for is past where the channel opens on the far side: it is filled
    /// whole.
    DeeperThanOpening {
        /// The depth asked for.
        asked: f64,
        /// The depth where the channel opens on the far side (the shallower wall end's depth).
        opening: f64,
    },
    /// A face asked for no higher or deeper than the kernel's zone tolerance: built flat (no
    /// arc builds that shallow).
    BuiltFlat {
        /// Which side.
        side: FillSide,
        /// The height or depth asked for.
        asked: f64,
    },
    /// Blended toes asked with an overlap no longer than the kernel's zone tolerance: built with
    /// sharp toes (the blend's end is one point with the toe), the crest at most half the chord.
    SharpToes {
        /// Which side.
        side: FillSide,
        /// The overlap asked for.
        overlap: f64,
        /// The height asked for.
        asked: f64,
        /// The sharp face's height: the one asked, at most half the chord where the blended face
        /// allows more (a height at or below the zone tolerance is then built flat, with
        /// [`FillNote::BuiltFlat`] too).
        height: f64,
    },
    /// A concave contour dips below the chord between its toes.
    BelowToes {
        /// Which side.
        side: FillSide,
        /// How deep below the chord.
        depth: f64,
        /// How deep the face's lowest point lies below each toe's level, left then right:
        /// along `depth_normal` where it is given, else below the chord (both `depth`).
        below: [f64; 2],
        /// `depth` over the channel's depth.
        ratio: f64,
    },
}

/// Why a channel fill cannot be built as asked. A copy of solidcore's, which the adapter
/// converts; its words are solidcore's.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub enum FillFailure {
    /// A concave face `depth` deep reaches the section's other sides (a wall, the other face or
    /// the bottom).
    ConcaveFaceCrossesWall {
        /// Which face.
        side: FillSide,
        /// The depth asked for.
        depth: f64,
    },
    /// A concave face `depth` deep dips past half a circle, touching nothing.
    ConcaveFaceTooDeep {
        /// Which face.
        side: FillSide,
        /// The depth asked for.
        depth: f64,
    },
    /// A face (convex or concave) `size` high or deep: past the kernel's zone tolerance, so not
    /// built flat, but shallower than the smallest arc the profile builds on its chord.
    FaceTooShallow {
        /// Which face.
        side: FillSide,
        /// The height or depth asked for.
        size: f64,
    },
    /// A convex face `height` high is past half a circle.
    ConvexFaceTooHigh {
        /// Which face.
        side: FillSide,
        /// The height asked for.
        height: f64,
    },
    /// Blended toes the sides beyond the toes cannot take: no depth normal given, or sides at
    /// two levels so far apart for the overlap and the height that a blend has no circle
    /// tangent to its side and to the crest's arc.
    BlendedToesOffChord {
        /// Which face.
        side: FillSide,
    },
    /// No line touches both walls from the side asked.
    NoTouchingLine,
    /// A face `below` under the line touching both walls reaches a wall's root or past it.
    FaceBelowRoot {
        /// How far below the line the face was asked for.
        below: f64,
    },
}

impl std::fmt::Display for FillFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let name = |side: FillSide| match side {
            FillSide::Face => "face",
            FillSide::Second => "second face",
        };
        match *self {
            Self::ConcaveFaceCrossesWall { side, depth } => write!(f, "a concave {} {depth} deep reaches the section's other sides", name(side)),
            Self::ConcaveFaceTooDeep { side, depth } => write!(f, "a concave {} {depth} deep is past half a circle", name(side)),
            Self::FaceTooShallow { side, size } => {
                write!(f, "a {} {size} high or deep is too shallow for an arc and past being built flat", name(side))
            }
            Self::ConvexFaceTooHigh { side, height } => write!(f, "a convex {} {height} high is past half a circle", name(side)),
            Self::BlendedToesOffChord { side } => write!(
                f,
                "blended toes on a {} with no direction for the sides beyond its toes (no depth normal), or with sides at levels too far apart for a blend circle tangent to a side and the crest's arc",
                name(side)
            ),
            Self::NoTouchingLine => write!(f, "no line touches both walls from the side asked"),
            Self::FaceBelowRoot { below } => write!(f, "a face {below} below the line touching both walls reaches their root"),
        }
    }
}

/// A channel filled (`fill_channel`). A copy of solidcore's, which the adapter converts.
#[derive(Clone, Debug, PartialEq)]
pub struct ChannelFill {
    /// The filled section: one counter-clockwise loop, no holes.
    pub region: crate::record::Region2,
    /// How deep the channel reaches, measured as the depth is.
    pub channel_depth: f64,
    /// How deep it is filled.
    pub filled_depth: f64,
    /// Whether the channel is open on the far side.
    pub through: bool,
    /// What a caller may report.
    pub notes: Vec<FillNote>,
}

/// Why `fill_channel` or `bridge_walls` refuses, and the size that builds where there is one.
/// A copy of solidcore's, which the adapter converts.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FillRefusal {
    /// Why.
    pub why: FillFailure,
    /// The nearest size that builds (a face's height or depth), where there is one.
    pub fit: Option<f64>,
}

/// Two walls cut back to the line touching both from one side (`bridge_walls`). A copy of
/// solidcore's, which the adapter converts.
#[derive(Clone, Debug, PartialEq)]
pub struct BridgedWalls {
    /// The left wall from its toe down to the root.
    pub left: Vec<crate::record::Seg2>,
    /// The right wall from its toe down to the root.
    pub right: Vec<crate::record::Seg2>,
    /// The toes, left then right.
    pub toes: [crate::record::Vec2; 2],
    /// The touching line's unit normal, on the asked side.
    pub normal: crate::record::Vec2,
    /// How far below the touching line the root lies.
    pub depth: f64,
}

/// Why a rule cannot close a corner.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CornerRefusal {
    /// The continued curves do not meet (two parallel lines, two circles that part).
    Apart,
    /// A curve of the profile is neither a line nor an arc: its wall has no exact continuation.
    NotExact,
    /// A wall at the corner closes before the far end (its arc shrinks to its centre).
    WallCloses,
}

/// What one rule gives at a corner, at the far end of the extrusion.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct CornerFill {
    /// How far the offset curve before the corner and the one after it run on past their ends
    /// to close it (negative: trimmed back where they overlap). For [`crate::DraftCorner::Round`] the
    /// arc's length is split between the two.
    pub extension: [f64; 2],
    /// Whether the corner cuts inside the exact offset of the corner itself (its far point is
    /// nearer the profile's corner than the offset distance): the notch preserving curvature
    /// makes where a curve bends back toward the solid.
    pub inward: bool,
}

/// What one rule gives at a corner, or why it cannot close it.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct CornerOption {
    pub rule: crate::DraftCorner,
    pub fill: std::result::Result<CornerFill, CornerRefusal>,
}

/// One sharp corner of a profile and what each rule gives there.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct CornerReport {
    /// The corner on the profile, in the sketch's coordinates.
    pub at: crate::record::Vec2,
    /// Whether the offset opens a gap there (the rules differ) or the offset curves overlap
    /// (every rule trims them where they cross).
    pub gap: bool,
    /// [`crate::DraftCorner::ALL`] in order.
    pub options: [CornerOption; 3],
}

/// Most steps one fairing run takes (see [`FairOptions::iterations`]).
pub const MAX_FAIR_ITERATIONS: usize = 1000;

/// How a fairing run is asked to behave.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FairOptions {
    /// The fraction of each energy step to apply, `0 < strength ≤ 1`: `1` is the full least
    /// squares solution (the exact minimiser of the energy at the held boundary), a smaller
    /// value takes that fraction of the way there. The energy falls at every step either way.
    pub strength: f64,
    /// How many steps at most, one to [`MAX_FAIR_ITERATIONS`].
    pub iterations: usize,
    /// Hold the layer of control points next to the boundary as well as the boundary itself (two
    /// layers held at each end). For a clamped knot vector the boundary row fixes the position
    /// along the edge and the row next to it fixes the derivative across the edge, so with this
    /// set the boundary keeps the position and the tangent the design gave it.
    pub keep_edges: bool,
    /// The farthest a control point may move from where the design put it, in mm. The geometry
    /// then stays within this distance of the input at the same parameters (see the module
    /// docs), so a fairing run can never make a design jump.
    pub tolerance: f64,
}

impl FairOptions {
    /// Checked options for one fairing run: an error, never a panic, for a strength outside
    /// `(0, 1]`, zero iterations, more than [`MAX_FAIR_ITERATIONS`] of them, or a tolerance that
    /// is not a positive finite number.
    pub fn new(strength: f64, iterations: usize, keep_edges: bool, tolerance: f64) -> crate::error::Result<FairOptions> {
        FairOptions { strength, iterations, keep_edges, tolerance }.checked()
    }

    /// The same checks as [`FairOptions::new`], for options built field by field.
    pub fn checked(self) -> crate::error::Result<FairOptions> {
        if !(self.strength.is_finite() && self.strength > 0.0 && self.strength <= 1.0) {
            return Err(crate::KernelError::Invalid(format!("the fairing strength {} must be greater than 0 and at most 1", self.strength)));
        }
        if self.iterations == 0 || self.iterations > MAX_FAIR_ITERATIONS {
            return Err(crate::KernelError::Invalid(format!("{} fairing iterations (1 to {MAX_FAIR_ITERATIONS})", self.iterations)));
        }
        if !(self.tolerance.is_finite() && self.tolerance > 0.0) {
            return Err(crate::KernelError::Invalid(format!("the fairing tolerance {} must be a positive number of mm", self.tolerance)));
        }
        Ok(self)
    }
}

impl Default for FairOptions {
    /// One full step with the boundary held, at most 1 mm of movement: the defaults a command can
    /// start from before a user picks their own.
    fn default() -> Self {
        FairOptions { strength: 1.0, iterations: 1, keep_edges: false, tolerance: 1.0 }
    }
}

/// What a fairing run did: the energy before and after, how many steps were applied, how far the
/// control points moved and the energy after every applied step. The energy is a sum of squares,
/// so where rounding leaves it a hair below zero the true value is zero: it is reported as zero.
#[derive(Clone, Debug, PartialEq)]
pub struct FairReport {
    /// Faces left unchanged because their boundary constraints hold every control point.
    pub held_faces: usize,
    /// The fairness energy of the input, in the parameter units of the net's own knots.
    pub energy_before: f64,
    /// The fairness energy of the result: never more than `energy_before`, and equal to it only
    /// when no step could lower it.
    pub energy_after: f64,
    /// How many steps were applied (at most the requested `iterations`).
    pub steps: usize,
    /// The farthest any control point moved from where the design put it, in mm. It bounds how
    /// far the geometry moved from the input (see the module docs) and never exceeds the
    /// requested tolerance.
    pub movement: f64,
    /// The energy after each applied step, the last equal to `energy_after`: it never rises, and
    /// falls strictly at every step until the run reaches the rounding of its own arithmetic.
    pub energy_trace: Vec<f64>,
}

/// What a patch on a loop of edges must do besides filling it.
#[derive(Clone, Debug, PartialEq)]
pub struct PatchSpec {
    /// How every edge's neighbour is met (G0 … G4).
    pub continuity: crate::Continuity,
    /// Edges met otherwise: a point on the edge and its continuity.
    pub edges: Vec<(Vec3, crate::Continuity)>,
    /// Edges in a mirror plane, which the patch leaves square to it, whatever continuity they
    /// have otherwise: a point on the edge and the plane, `None` for the one the edge lies in.
    pub mirrors: Vec<(Vec3, Option<crate::record::Plane>)>,
    /// Points the patch passes through.
    pub points: Vec<Vec3>,
    /// How full the patch's middle is, `crown` times the loop's size (−0.9…3): the bump of
    /// `patch_edges_crowned`, laid along the general fill's own normal there (to the side its
    /// G1/G2 neighbours' normals face) on control points clear of the loop, so the loop and the
    /// conditions across it do not move. A general fill needs a G1 or G2 edge to crown.
    pub crown: f64,
}

impl Default for PatchSpec {
    fn default() -> PatchSpec {
        PatchSpec { continuity: crate::Continuity::G0, edges: Vec::new(), mirrors: Vec::new(), points: Vec::new(), crown: 0.0 }
    }
}

impl PatchSpec {
    /// Whether this is the plain patch of `patch_edges_crowned`: G0 everywhere, no points.
    pub fn is_plain(&self) -> bool {
        self.mirrors.is_empty()
            && self.continuity == crate::Continuity::G0
            && self.edges.iter().all(|(_, g)| *g == crate::Continuity::G0)
            && self.points.is_empty()
    }
}

pub use solidcore_nurbs::loop_bulge::PastLoop;

/// How far a patch leaves the heights of its loop.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum PastHeights {
    /// The kernel didn't look: no number, and no word that it stays within them.
    #[default]
    NotMeasured,
    /// By nothing worth telling, or by no more than its crown asks for.
    Within,
    /// By this much.
    Past(PastLoop),
}

/// What a general fill achieved (all zero for a planar or height-field patch, which meet their
/// edges within `face_tolerance` and ask nothing else, but for `past`). The default knows nothing:
/// `gap` and `point_gap` are `None` and `past` is not measured.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PatchReport {
    /// Whether the general fill made the face.
    pub general: bool,
    /// The farthest loop station from the surface. `None`: the kernel doesn't know, which is not
    /// the same as 0. Solidcore gives 0 for an edge met within its face tolerance.
    pub gap: Option<f64>,
    /// The largest angle (degrees) between the patch's normal and a G1/G2 neighbour's, away from
    /// corners where the neighbours themselves disagree, and anywhere.
    pub normal_deviation_deg: f64,
    pub normal_deviation_all_deg: f64,
    /// The largest angle (degrees) by which the patch's normal misses a neighbour's beyond the
    /// loop edge's own lean out of that neighbour's tangent plane (what the tolerance holds).
    pub normal_excess_deg: f64,
    /// `jumps[k]`, k = 2 … 4: the largest jump across the edges asked for order k or more, clear
    /// of the loop's corners, of the k-th derivative of the linkage curves' height above the
    /// neighbour (1/mmᵏ⁻¹): the normal curvature (k = 2), its rate of change
    /// (3) and that rate's (4) (the general fill's `Achieved::jumps`).
    pub jumps: [f64; solidcore_nurbs::form_fill::linkage::MAX_CONTINUITY + 1],
    /// The farthest point from the surface, 0 with no points asked. `None`: the kernel doesn't know.
    pub point_gap: Option<f64>,
    /// The corners near which the patch is only tangent (G1) where curvature (G2) or more was
    /// asked: an edge asked only for position (G0) curves differently there from the face beside
    /// the other edge, and no surface meets both.
    pub tangent_corners: usize,
    /// How far a patch that only has to meet its edges (G0, no points) leaves the heights of its
    /// loop.
    pub past: PastHeights,
}

impl PatchReport {
    /// The farthest the patch is from its loop and from the points it passes through: `None` where
    /// the kernel doesn't know one of the two.
    pub fn farthest(&self) -> Option<f64> {
        Some(self.gap?.max(self.point_gap?))
    }
}

/// Where a curve of a boundary surface comes from, `B` the kernel's body.
pub enum CurveSource<'a, B> {
    /// Sketch segments on a plane, each starting where the one before it ends.
    Sketch { plane: crate::record::Plane, segs: Vec<crate::record::Seg2> },
    /// A curve held only as points: followed smoothly through them (a cubic spline). Where it is
    /// a side of the face, the curve the side is proved against is the lines between the points.
    Points(Vec<Vec3>),
    /// A 3D sketch curve as its path: followed smoothly through the path's points
    /// (`point_path_points`), as [`CurveSource::Points`] is. Where it is a side of the face, the
    /// side is proved against the path's own curves (each span of a drawn spline, each arc, each
    /// line), one proof a curve, not against each line between two of those points.
    Path(&'a crate::PointPath),
    /// A chain of a body's edges, each picked by a point on it. A pick takes the whole edge the
    /// user sees, every piece a seam cuts it into (`edge_chain`).
    Edges { body: &'a B, at: Vec<Vec3> },
    /// A side collapsed to a point: the apex of a three-sided patch, where the sides beside it
    /// meet.
    Point(Vec3),
    /// A curve (any but a point) in a mirror plane: the surface leaves the plane square along it,
    /// so that its mirror image carries on from it smoothly. With no `plane`, the one the curve
    /// lies in itself; a straight curve lies in many, so it needs one.
    Mirrored { curve: Box<CurveSource<'a, B>>, plane: Option<crate::record::Plane> },
}

impl<B> CurveSource<'_, B> {
    /// The curve itself, whether or not it lies in a mirror plane.
    pub fn curve(&self) -> &Self {
        let mut source = self;
        while let CurveSource::Mirrored { curve, .. } = source {
            source = curve;
        }
        source
    }

    /// Whether the surface leaves this curve square to a mirror plane.
    pub fn is_mirrored(&self) -> bool {
        matches!(self, CurveSource::Mirrored { .. })
    }
}

/// A curve of a boundary surface: a name for messages, where it comes from, and (for edges of a
/// surface) its continuity with the face beside it and, with G1 or G2 or in a mirror plane, its
/// tangent strength: a factor on the length of the surface's tangent across the curve (1 for the
/// kernel's own, `MIN_TANGENT_STRENGTH` to `MAX_TANGENT_STRENGTH`).
pub struct BoundaryCurve<'a, B> {
    pub label: String,
    pub source: CurveSource<'a, B>,
    pub continuity: crate::Continuity,
    pub strength: f64,
}

/// What a caller may want to say about a boundary surface that built (`boundary_surface_noted`),
/// of a curve with G1 or G2, by its label.
#[derive(Clone, Debug, PartialEq)]
pub enum BoundaryNote {
    /// At its full length the tangent across this curve turns the surface back over itself beside
    /// it, so that Stitch would refuse it: the surface was built with this tangent strength there.
    Eased { label: String, strength: f64 },
    /// The surface turns back over itself beside this curve, and Stitch refuses it: no shorter
    /// tangent tried cured it, or the tangent strength was the user's own.
    TurnsBack { label: String },
}

/// The kind of surface a face lies on, as a person modelling would name it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SurfaceKind {
    Plane,
    Cylinder,
    Cone,
    Sphere,
    Torus,
    /// A B-spline or NURBS surface, or a revolution of a spline.
    Freeform,
}

/// What `heal_tolerance_defects` did.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ToleranceHeal {
    /// Edges whose tolerance tightened around their original curves.
    pub tightened_edges: usize,
    /// Vertices whose tolerance tightened around their original points.
    pub tightened_vertices: usize,
    /// Edges squeezed into one of their vertices.
    pub squeezed_edges: usize,
    /// Edges re-ended at a vertex a squeeze kept.
    pub re_ended_edges: usize,
    /// Sliver faces between two coincident edges removed.
    pub collapsed_faces: usize,
    /// Consecutive coincident edge hairpins folded.
    pub folded_hairpins: usize,
    /// Valid-length edges whose degenerate UV trims were rebuilt.
    pub rebuilt_trims: usize,
    /// Pieces of no length cut out of edge curves.
    pub cut_pieces: usize,
    /// The largest certified distance any of those edits moved the part's boundary, mm.
    pub largest_bound: f64,
    /// Failed tests of the check before (the one that decided the heal) and after (SMLib's
    /// check of the healed body as kept).
    pub failed: [usize; 2],
    /// For each face of the healed part, the face of the part it was.
    pub face_source: Vec<usize>,
    /// SMLib's check of the healed body as kept (`failing_check`): what
    /// it fails, `None` when it passes. A caller that checks the same body reads it here
    /// rather than checking again.
    pub check: Option<crate::CheckFailure>,
}

impl ToleranceHeal {
    /// The heal in a line, for an import note or a repair report.
    pub fn summary(&self) -> String {
        let mut done = Vec::new();
        if self.tightened_edges > 0 {
            done.push(format!("tolerances tightened on {} edges and {} vertices", self.tightened_edges, self.tightened_vertices));
        }
        if self.squeezed_edges > 0 {
            done.push(format!("{} edges shorter than their tolerance collapsed into their vertices", self.squeezed_edges));
        }
        if self.collapsed_faces > 0 {
            done.push(format!("{} sliver faces between coincident edges removed", self.collapsed_faces));
        }
        if self.folded_hairpins > 0 {
            done.push(format!("{} coincident edge hairpins folded", self.folded_hairpins));
        }
        if self.rebuilt_trims > 0 {
            done.push(format!("{} degenerate UV trims rebuilt", self.rebuilt_trims));
        }
        if self.cut_pieces > 0 {
            done.push(format!("{} curve pieces of no length cut out", self.cut_pieces));
        }
        format!(
            "{} (nothing moved more than {:.2e} mm; no tolerance raised); SMLib's check fails {} tests, was {}",
            done.join(", "),
            self.largest_bound,
            self.failed[1],
            self.failed[0]
        )
    }
}

/// What `heal_curve_cusps` did.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CurveCuspHeal {
    /// 3D edge curves trimmed to their edge intervals.
    pub trimmed_edges: usize,
    /// Edges split at interior cusps or sharp ends.
    pub split_edges: usize,
    /// Edges whose 3D curves were smoothly refitted within tolerance.
    pub refit_edges: usize,
    /// 2D UV trim curves rebuilt smoothly within tolerance.
    pub healed_trims: usize,
    /// Largest certified gap between a rebuilt UV trim and its 3D edge curve, mm.
    pub largest_gap: f64,
    /// Failed tests before (the deciding check) and after (SMLib's check of the healed body).
    pub failed: [usize; 2],
    /// For each face of the healed part, the face of the part it was.
    pub face_source: Vec<usize>,
    /// SMLib's check of the healed body as kept (`None` when it passes).
    pub check: Option<crate::CheckFailure>,
}

impl CurveCuspHeal {
    /// The curve-cusp heal in a line, for an import note or a repair report.
    pub fn summary(&self) -> String {
        let mut done = Vec::new();
        if self.trimmed_edges > 0 {
            done.push(format!("{} edge curves trimmed", self.trimmed_edges));
        }
        if self.split_edges > 0 {
            done.push(format!("{} cusp edges split", self.split_edges));
        }
        if self.refit_edges > 0 {
            done.push(format!("{} cusp edges refitted within tolerance", self.refit_edges));
        }
        if self.healed_trims > 0 {
            done.push(format!("{} UV trims rebuilt", self.healed_trims));
        }
        format!(
            "{} (max trim gap {:.2e} mm; no tolerance raised); SMLib's check fails {} tests, was {}",
            done.join(", "),
            self.largest_gap,
            self.failed[1],
            self.failed[0]
        )
    }
}

/// What `repair_bad_gaps` did.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GapRepair {
    /// Vertices moved onto the center of their incident curve ends.
    pub moved_vertices: usize,
    /// Edges whose tolerances were grown to a certified edge-to-face gap bound.
    pub grown_edges: usize,
    /// Vertices whose tolerances were grown to cover certified vertex gaps or incident edge
    /// tolerances.
    pub grown_vertices: usize,
    /// Edges whose 3D curve endpoints were snapped onto their vertices (with rebuilt UV trims).
    pub snapped_edges: usize,
    /// Edgeuses whose stale UV trim curves were rebuilt on failing loops.
    pub rebuilt_trims: usize,
    /// The largest certified gap covered, mm.
    pub largest_gap: f64,
    /// The largest entity record tolerance set, mm.
    pub largest_tolerance: f64,
    /// Failed tests of the check before (the one that decided the repair) and after (SMLib's
    /// check of the repaired body as kept).
    pub failed: [usize; 2],
    /// SMLib's check of the repaired body as kept (`failing_check`): what
    /// it fails, `None` when it passes.
    pub check: Option<crate::CheckFailure>,
}

impl GapRepair {
    /// The bad-gap repair in a line, for a repair report.
    pub fn summary(&self) -> String {
        let mut done = Vec::new();
        if self.moved_vertices > 0 {
            done.push(format!("{} vertices re-centered", self.moved_vertices));
        }
        if self.grown_edges > 0 {
            done.push(format!("{} edges covered", self.grown_edges));
        }
        if self.grown_vertices > 0 {
            done.push(format!("{} vertices covered", self.grown_vertices));
        }
        if self.snapped_edges > 0 {
            done.push(format!("{} edges snapped", self.snapped_edges));
        }
        if self.rebuilt_trims > 0 {
            done.push(format!("{} trims rebuilt", self.rebuilt_trims));
        }
        format!(
            "{} (largest certified gap {:.2e} mm, largest tolerance {:.2e} mm); SMLib's check fails {} tests, was {}",
            done.join(", "),
            self.largest_gap,
            self.largest_tolerance,
            self.failed[1],
            self.failed[0]
        )
    }
}

/// What `heal_periodic_seams` did.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SeamHeal {
    /// Periodic faces whose seam was rotated or reseamed clear of non-seam boundaries.
    pub moved_seams: usize,
    /// Partial analytic faces rebuilt on an open NURBS form with no seam.
    pub opened_analytics: usize,
    /// Periodic faces split cleanly at a new or relocated seam edge.
    pub split_seams: usize,
    /// Failed tests of SMLib's check before and after the heal.
    pub failed: [usize; 2],
    /// For each face of the healed body, the face index of the input body it came from.
    pub face_source: Vec<usize>,
    /// SMLib's check of the healed body as kept (`failing_check`): what
    /// it fails, `None` when it passes.
    pub check: Option<crate::CheckFailure>,
}

impl SeamHeal {
    /// The periodic-seam heal in a line, for a repair report or import note.
    pub fn summary(&self) -> String {
        let mut done = Vec::new();
        if self.moved_seams > 0 {
            done.push(format!("{} seams moved", self.moved_seams));
        }
        if self.opened_analytics > 0 {
            done.push(format!("{} partial faces opened", self.opened_analytics));
        }
        if self.split_seams > 0 {
            done.push(format!("{} faces split at seam", self.split_seams));
        }
        format!(
            "{} (check fails {} tests now, was {})",
            if done.is_empty() { "repaired".into() } else { done.join(", ") },
            self.failed[1],
            self.failed[0],
        )
    }
}

/// What `heal_face_loops` did: face loops SMLib's check refuses as running the wrong way or
/// enclosing no area, fixed without moving any geometry.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LoopHeal {
    /// Loops of no area removed: each ran along its edges there and back, edges no other face
    /// uses.
    pub dropped_loops: usize,
    /// Faces whose outer loop was not listed first, and now is.
    pub reordered_faces: usize,
    /// Failed tests of SMLib's check before and after the heal.
    pub failed: [usize; 2],
    /// For each face of the healed body, the face index of the input body it came from.
    pub face_source: Vec<usize>,
    /// SMLib's check of the healed body as kept (`failing_check`): what
    /// it fails, `None` when it passes.
    pub check: Option<crate::CheckFailure>,
}

impl LoopHeal {
    /// The face-loop heal in a line, for a repair report.
    pub fn summary(&self) -> String {
        let mut done = Vec::new();
        if self.dropped_loops > 0 {
            done.push(format!("{} face loops of no area removed", self.dropped_loops));
        }
        if self.reordered_faces > 0 {
            done.push(format!("{} faces with their outer loop put first", self.reordered_faces));
        }
        format!(
            "{} (check fails {} tests now, was {})",
            if done.is_empty() { "repaired".into() } else { done.join(", ") },
            self.failed[1],
            self.failed[0],
        )
    }
}

/// What `heal_closed_slits` did: edges doubled on each other, or lying partly on each other,
/// made one, and the walls and slivers of no width between them removed.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SlitHeal {
    /// Edges that lay on another and are now one with it.
    pub joined_edges: usize,
    /// Faces removed: walls facing each other on the same place, and slivers of no area.
    pub dropped_faces: usize,
    /// The farthest apart two corners now one were (mm): within the kernel's finest tolerance.
    pub widest: f64,
    /// Failed tests of SMLib's check before and after the heal.
    pub failed: [usize; 2],
    /// For each face of the healed body, the face index of the input body it came from.
    pub face_source: Vec<usize>,
    /// SMLib's check of the healed body as kept (`failing_check`): what
    /// it fails, `None` when it passes.
    pub check: Option<crate::CheckFailure>,
}

impl SlitHeal {
    /// The heal in a line, for a repair report.
    pub fn summary(&self) -> String {
        format!(
            "{} edge{} lying on another joined with it, {} face{} of no width removed, corners up to {:.2e} mm apart (check fails {} tests now, was {})",
            self.joined_edges,
            if self.joined_edges == 1 { "" } else { "s" },
            self.dropped_faces,
            if self.dropped_faces == 1 { "" } else { "s" },
            self.widest,
            self.failed[1],
            self.failed[0],
        )
    }
}

/// What `rebuild_edges` did: edges whose own curve stopped, turned back or lay off a face, given
/// the curve their two faces meet in.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct EdgeRebuild {
    /// Edges given a new curve.
    pub edges: usize,
    /// The farthest an old curve was from the new one (mm).
    pub farthest: f64,
    /// Failed tests of SMLib's check before and after.
    pub failed: [usize; 2],
    /// SMLib's check of the body as kept (`failing_check`): what it fails, `None` when it passes.
    pub check: Option<crate::CheckFailure>,
}

impl EdgeRebuild {
    /// The heal in a line, for a repair report.
    pub fn summary(&self) -> String {
        format!(
            "{} edge{} put back where {} faces meet, {:.2e} mm away at most (check fails {} tests now, was {})",
            self.edges,
            if self.edges == 1 { "" } else { "s" },
            if self.edges == 1 { "its" } else { "their" },
            self.farthest,
            self.failed[1],
            self.failed[0],
        )
    }
}

/// A face rebuilt so SMLib takes it.
#[derive(Clone, Debug, PartialEq)]
pub struct RebuiltFace {
    /// Its index in the body before the repair.
    pub face: usize,
    pub surface: SurfaceKind,
    /// Why SMLib refused it before.
    pub why: String,
}

/// A face SMLib refuses that the repair could not rebuild.
#[derive(Clone, Debug, PartialEq)]
pub struct RefusedFace {
    pub face: usize,
    pub surface: SurfaceKind,
    pub why: String,
}

/// Two free edges sewn into one.
#[derive(Clone, Debug, PartialEq)]
pub struct SewnGap {
    /// The faces on either side, by index before the repair.
    pub faces: [usize; 2],
    /// The widest distance between the two edges, mm.
    pub gap: f64,
    /// A point halfway along the first edge.
    pub at: Vec3,
}

/// A loop of free edges no pair explains: a face is missing there.
#[derive(Clone, Debug, PartialEq)]
pub struct Hole {
    /// The faces around it, by index before the repair.
    pub faces: Vec<usize>,
    /// A point halfway along each of its edges: Patch's `edges`.
    pub edges: Vec<Vec3>,
    /// How a patch meets the faces around it: G0 (the plane they lie in) or G1 (curved neighbours).
    pub continuity: crate::continuity::Continuity,
    /// The patch was made and sewn in.
    pub patched: bool,
    /// Why it was not, when it was asked for.
    pub why: Option<String>,
}

/// Faces that belong to no shell of the part: a sheet of them, joined to nothing else, that no patch
/// closes round a volume. The repair left them out.
#[derive(Clone, Debug, PartialEq)]
pub struct LooseFaces {
    /// The faces by index in the part given, ascending; those the repair can tell.
    pub faces: Vec<usize>,
    /// A point on the first of them, by its middle.
    pub at: Vec3,
    /// How far they are from the rest of the part, mm.
    pub nearest_gap: f64,
}

/// What a repair did.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RepairReport {
    pub rebuilt: Vec<RebuiltFace>,
    pub refused: Vec<RefusedFace>,
    pub sewn: Vec<SewnGap>,
    pub holes: Vec<Hole>,
    /// Loose faces left out of the part when its holes were patched, one for each sheet of them.
    pub loose_faces: Vec<LooseFaces>,
    /// Closed shells inside the part for which it could not be told whether they are voids, each by
    /// its faces in the repaired part, ascending. They are solids of their own in it, so its volume
    /// is too large where one is a void.
    pub maybe_voids: Vec<Vec<usize>>,
    /// Closed shells of the part given that faced outward, as a solid's do, and are voids of the
    /// repaired part, each by its faces in that, ascending.
    pub solids_made_voids: Vec<Vec<usize>>,
    /// Faces before and after.
    pub faces: [usize; 2],
    /// The largest edge tolerance before and after, mm.
    pub largest_edge_tolerance: [f64; 2],
    /// The result is a closed solid.
    pub closed: bool,
    /// Whether SMLib takes the result as it is.
    pub modelling: bool,
    /// Edges doubled on each other, or lying partly on each other (`SmFace::Test #33`, `#34`,
    /// `SmLoop::Test #2`), made one, and the walls and slivers of no width between them removed.
    pub slits_closed: Option<SlitHeal>,
    /// Edges at fault given the curve their faces meet in.
    pub edges_rebuilt: Option<EdgeRebuild>,
    /// Edges at fault and slits of no width left as they were, by where they are, and why, where
    /// the part still fails its check.
    pub edges_left: Vec<String>,
    /// The tolerance-scale defects SMLib's check fails that were healed first
    /// (`heal_tolerance_defects`); face indices after it are the healed part's.
    pub healed: Option<ToleranceHeal>,
    /// Bad edge/surface, vertex/edge, and vertex/face gaps (`SmBrep::Test #0–#4`) certified and
    /// repaired within `gap`.
    pub gap_repaired: Option<GapRepair>,
    /// B-spline curve cusps and spurious UV trim curvature failures (`SmBSplineCurve::Test #13`
    /// and `#14`) healed without raising tolerances.
    pub cusp_healed: Option<CurveCuspHeal>,
    /// Periodic-surface seam defects (`SmFace::Test #36`, `#29`, `#31`, `SmVertexuse::Test #5`)
    /// healed without growing tolerances.
    pub seam_healed: Option<SeamHeal>,
    /// Face loops running the wrong way or enclosing no area (`SmTrimmingTools::Test #3`, `#4`)
    /// healed without moving geometry.
    pub loop_healed: Option<LoopHeal>,
    /// The heal of those defects failed inside the kernel (a panic it caught), and this is
    /// why: the repair went on without it, from the part as it was.
    pub heal_failed: Option<String>,
    /// The part was a closed solid inside out (its volume proved negative): its faces were
    /// turned over, so that it faces outward (#21738).
    pub reoriented: bool,
    /// SMLib's check of the repaired body as kept (`failing_check`): what
    /// it fails, `None` when it passes or when SMLib refuses the body outright ([`Self::modelling`]
    /// is `false`).
    pub check: Option<crate::CheckFailure>,
}

impl RepairReport {
    /// Whether the repair changed anything.
    pub fn changed(&self) -> bool {
        self.reoriented
            || self.slits_closed.is_some()
            || self.edges_rebuilt.is_some()
            || self.healed.is_some()
            || self.gap_repaired.is_some()
            || self.cusp_healed.is_some()
            || self.seam_healed.is_some()
            || self.loop_healed.is_some()
            || !self.rebuilt.is_empty()
            || !self.sewn.is_empty()
            || !self.loose_faces.is_empty()
            || self.holes.iter().any(|h| h.patched)
    }
}

/// Most control points of one Bézier chain edge.
pub const MAX_CHAIN_POINTS: usize = 3 * 1024 + 1;
/// Highest degree of a Bézier chain's pieces.
pub const MAX_CHAIN_DEGREE: usize = 9;

/// A boundary edge.
#[derive(Clone, Debug, PartialEq)]
pub enum EdgeSpec {
    Line {
        a: Vec3,
        b: Vec3,
    },
    /// A circular arc from `a` to `b` through `mid`.
    Arc {
        a: Vec3,
        b: Vec3,
        mid: Vec3,
    },
    /// A chain of Bézier pieces of degree `degree` (1…[`MAX_CHAIN_DEGREE`]): `degree`·n + 1
    /// control points (n ≥ 1); the curve passes through `ctrl[0]`, `ctrl[degree]`, …
    /// `ctrl[degree·n]`. For curves with no exact line, arc or conic form, such as a font's
    /// outline (cubic) or a cut-out edge traced across a sheet metal bend.
    Chain {
        degree: usize,
        ctrl: std::sync::Arc<[Vec3]>,
    },
    /// One rational Bézier piece: of degree 2, any conic (an ellipse's arc, exactly).
    Rational(Box<SpaceBezier>),
}

impl EdgeSpec {
    /// The same edge, run the other way.
    pub fn reversed(&self) -> EdgeSpec {
        match self {
            EdgeSpec::Line { a, b } => EdgeSpec::Line { a: *b, b: *a },
            EdgeSpec::Arc { a, b, mid } => EdgeSpec::Arc { a: *b, b: *a, mid: *mid },
            EdgeSpec::Chain { degree, ctrl } => EdgeSpec::Chain { degree: *degree, ctrl: ctrl.iter().rev().copied().collect() },
            EdgeSpec::Rational(s) => EdgeSpec::Rational(Box::new(s.reversed())),
        }
    }
}

/// A face's surface.
#[derive(Clone, Debug, PartialEq)]
pub enum SurfSpec {
    /// The plane of the boundary.
    Plane,
    /// The surface the line `a`→`b` sweeps turning `angle` about the axis.
    Revolved { a: Vec3, b: Vec3, axis_origin: Vec3, axis: Vec3, angle: f64 },
    /// The surface an arc sweeps moving along `dir`.
    Extruded { a: Vec3, b: Vec3, mid: Vec3, dir: Vec3 },
    /// The straight lines joining equal parameters of two Bézier chains of one degree with the
    /// same number of pieces, `a` and `b` running the same way; both chains lie on it as
    /// boundary edges.
    Ruled { a: EdgeSpec, b: EdgeSpec },
    /// The rational Bézier patch of these control rows (2 to 10, all of one degree), which may bend
    /// both ways. The face is the whole of it: its one loop is the patch's own sides (the first and
    /// the last row, and the curves of the rows' first and of their last control points), each an
    /// [`EdgeSpec::Rational`] of the side's control points and weights (the weights to a common
    /// factor), or an [`EdgeSpec::Line`] where a side is two points of one weight. One side may be
    /// a single point; the loop then leaves it out. The way the loop runs tells the outward side:
    /// no probe is needed.
    Patch { rows: Vec<SpaceBezier> },
}

/// A face: boundary loops, surface, and a point on it with its outward normal (curved faces other
/// than a [`SurfSpec::Patch`]).
#[derive(Clone, Debug, PartialEq)]
pub struct FaceSpec {
    pub loops: Vec<Vec<EdgeSpec>>,
    pub surface: SurfSpec,
    pub probe: Option<(Vec3, Vec3)>,
}

/// A Delete Face that may delete more than the pick: the healed body (history over `[body]`) and
/// the faces of the input deleted beyond the pick, with why. `added` is empty when the pick
/// healed on its own. Generic over the build's body.
#[derive(Clone, Debug)]
pub struct Grown<B> {
    pub body: B,
    pub added: Vec<usize>,
    pub growth: Option<Growth>,
}

/// A uniform prism along a plane's normal, read off a body's record: its levels above the plane
/// and its section in the plane's coordinates.
#[derive(Clone, Debug, PartialEq)]
pub struct PrismSection {
    /// The levels of its bottom and its top cap above the plane (`lo < hi`).
    pub lo: f64,
    pub hi: f64,
    /// Its section, exact: lines and arcs, the outer loop counter-clockwise, the holes clockwise.
    pub region: crate::record::Region2,
    /// How far the levels and section may be off the body's caps, including frame conversion.
    pub tolerance: f64,
}

/// How points of the target body are projected onto the base surface.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MorphProjection {
    /// Closest-point (normal) projection onto the base surface.
    Normal,
    /// Parallel projection along a fixed direction vector.
    Direction([f64; 3]),
}

/// How offsets from the base surface are carried onto the target surface.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MorphMapMode {
    /// Preserve signed normal distance along the target surface's unit normal.
    NormalToNormal,
    /// Preserve the 3D offset vector directly (`P + (S_target - S_base)`).
    Translate,
}

/// Options for a morph (the adapter's `morph_surface`, solidcore's `morph_by_surface`).
#[derive(Clone, Debug, PartialEq)]
pub struct MorphOptions {
    /// Projection onto the base surface.
    pub projection: MorphProjection,
    /// Mapping from the base surface to the target surface.
    pub map_mode: MorphMapMode,
    /// Deformation scale factor (`1.0` = full target, `0.0` = identity).
    pub scale: f64,
    /// Reverse the normalized `u` parameter between base and target surfaces.
    pub flip_u: bool,
    /// Reverse the normalized `v` parameter between base and target surfaces.
    pub flip_v: bool,
    /// Swap normalized `(u, v)` between base and target surfaces.
    pub swap_uv: bool,
    /// Refitting tolerance in millimetres.
    pub tolerance: f64,
    /// Optional subset of target face record indices to deform. `None` or empty deforms the whole body.
    pub faces: Option<Vec<usize>>,
}

impl Default for MorphOptions {
    fn default() -> Self {
        Self {
            projection: MorphProjection::Normal,
            map_mode: MorphMapMode::NormalToNormal,
            scale: 1.0,
            flip_u: false,
            flip_v: false,
            swap_uv: false,
            tolerance: 1e-2,
            faces: None,
        }
    }
}

/// Most guide rails a loft takes. solidcore states the same limit (`solidcore::sweep::loft_rails`);
/// kernel-api does not depend on solidcore, so the number is repeated here.
pub const MAX_LOFT_RAILS: usize = 16;

/// Most triangles in one mesh body.
pub const MAX_TRIANGLES: usize = 20_000_000;

/// Most curves in one direction of a boundary network: solidcore's
/// (`solidcore::nurbs::network::MAX_NETWORK_CURVES`), repeated here since kernel-api does not depend
/// on solidcore; solidcore's adapter checks the two agree when it builds.
pub const MAX_NETWORK_CURVES: usize = 64;

/// A corner's default setback: this times its round's radius along each edge. It must reach
/// past where the rounds meet without one (the radius, at a square corner), and the kernel's own
/// patch bulges past the faces beyond about twice the radius; one and a half leaves the patch a
/// side as long as the round's section is wide, with room either way.
pub const DEFAULT_SETBACK_FACTOR: f64 = 1.5;
/// What a refusal of a setback too short for its corner says before the least that builds (mm).
pub const SETBACK_AT_LEAST: &str = "the smallest setback that builds is ";
/// The most turns a helical sweep takes: solidcore's, repeated here; solidcore's adapter checks
/// the two agree when it builds.
pub const MAX_HELIX_TURNS: f64 = 1500.0;

/// Most iso curves each way an iso grid draws across one face.
pub const MAX_ISO_COUNT: usize = 100;

/// Most points picking the edges of one curve of a boundary surface.
pub const MAX_EDGE_PICKS: usize = 10_000;
/// Most edges one fillet or chamfer blends in one step (#35335): SMLib's blend takes this many
/// (`MAX_POINTS`, as for Shell's faces, #28161), and solidcore's adapter checks the two agree when
/// it builds. A pattern of studs has thousands of edges to round; it stays a limit because input
/// is hostile.
pub const MAX_BLEND_EDGES: usize = 4096;
/// Most sketch curves one curve of a boundary surface chains.
pub const MAX_CHAIN_CURVES: usize = 1000;
/// The smallest tangent strength of a G1 or G2 curve of a boundary network: solidcore's,
/// repeated here; solidcore's adapter checks the two agree when it builds.
pub const MIN_TANGENT_STRENGTH: f64 = 0.1;
/// The largest tangent strength of a G1 or G2 curve of a boundary network: solidcore's,
/// repeated here; solidcore's adapter checks the two agree when it builds.
pub const MAX_TANGENT_STRENGTH: f64 = 3.0;

/// The direction a set of faces runs straight along, as `straight_direction` finds it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Straight {
    /// Every face runs straight along the unit `direction` within the zone tolerance.
    /// `direction` is in a canonical sense (its largest component positive); `by` says which
    /// faces gave it (indices into the faces passed).
    Along {
        /// The unit direction, in its canonical sense.
        direction: [f64; 3],
        /// Which faces gave it.
        by: StraightBy,
    },
    /// The faces give no direction: no two planes among them are proved apart, and none is a
    /// cylinder.
    Undetermined,
    /// Face `face` (an index into the faces passed) strays across the first direction tried by
    /// more than the zone tolerance, and no other candidate proves every face straight. A face
    /// with no band (a ruled spline net) that strays while some candidate is inside every band
    /// proves nothing, and gives [`Straight::Undecided`] instead.
    NotStraight {
        /// The face, as an index into the faces passed.
        face: usize,
    },
    /// No bound is proved for face `face` (an index into the faces passed) along the first
    /// direction tried, and no other candidate proves every face straight.
    Unproved {
        /// The face, as an index into the faces passed.
        face: usize,
    },
    /// No candidate proves every face straight, and the search for a direction inside every
    /// plane's and cylinder's band was not decided: there may be a direction that does. Not a
    /// refusal of the faces; the caller reports it as its own.
    Undecided,
}

/// Where a [`Straight::Along`] direction comes from: indices into the faces passed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StraightBy {
    /// The cross product of two plane normals.
    Planes(usize, usize),
    /// A cylinder's axis.
    Axis(usize),
    /// A direction inside every plane's and cylinder's band, found near the first candidate when
    /// that one is outside a band.
    Bands,
}

/// How far a free-form boundary may be replaced by lines and arcs where a caller needs lines and
/// arcs only (sheet metal's flat patterns, mm).
pub const PLANAR_FIT_TOL: f64 = 1e-3;

/// What an extrude To Next found (the kernel's `extrude_to_next`), over its body `B`. Bodies are
/// named by their position in the bodies given.
#[derive(Clone, Debug)]
pub enum ToNextEnd<B> {
    /// Every part of the profile ends at the first face it meets: the kept solid, the bodies its
    /// ends lie on, and whether it started inside their material (and ends where it leaves it).
    Stopped {
        /// The kept solid; its history is over `[prism, bodies…]`.
        body: Box<B>,
        /// The bodies the ends lie on, least first.
        hit: Vec<usize>,
        /// The profile started inside the bodies' material.
        inside: bool,
    },
    /// Part of the profile meets no body: `near` lies on the far end of that part.
    Missed {
        /// A point on the far end of the part that meets nothing.
        near: Vec3,
    },
    /// Part of the profile runs on past the side of body `body`, beyond its face `face`, which
    /// faces away from the start somewhere.
    RunsOnPast {
        /// The body.
        body: usize,
        /// Its face.
        face: usize,
    },
    /// Whether face `face` of body `body` faces the start all over is not proved.
    Unproved {
        /// The body.
        body: usize,
        /// Its face.
        face: usize,
    },
    /// Part of the profile starts inside a body and part outside.
    Mixed,
    /// No solid body lies in the prism's way.
    NoBody,
}

/// The largest length or distance a build takes (mm, exclusive): a revolve-to-plane tool or a
/// half-space box past it is refused, and the refusal names it in the design's unit.
pub const BUILD_PARAMETER_LIMIT: f64 = 1e7;

/// Where primitives start their circles (radians from the frame's x axis).
pub const SEAM_ANGLE: f64 = 0.6131;

/// A revolve to the extremum of signed distance from the target plane
/// (`revolve_plane::sweep_to_plane`), and which side of the plane the profile starts on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Extremum {
    /// Radians, in `(0, 2π)`.
    pub radians: f64,
    /// The profile starts on the positive side of the plane.
    pub start_positive: bool,
}

/// What a revolve to a plane builds when neither half-turn through the axis lands its end cap on
/// the plane.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Fallback {
    /// Sweep to this extremum and trim.
    Extremum(Extremum),
    /// The plane is nearer the profile than a revolve can build.
    TooClose,
    /// The profile already lies in the plane.
    ProfileInPlane,
    /// The orbit never meets the plane.
    OutOfReach,
}

/// How to revolve one outer loop onto a target plane (`revolve_plane::sweep_to_plane`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SweepToPlane {
    /// The plane contains the axis. `attempts` are `(radians, end cap faces the positive
    /// normal)`. `fallback` is used when neither end cap lands on the plane.
    ThroughAxis {
        /// The two candidate sweeps.
        attempts: [(f64, bool); 2],
        /// Used when neither attempt's end cap is on the plane.
        fallback: Fallback,
    },
    /// Sweep to this extremum of signed distance.
    Extremum(Extremum),
    /// Every point of the profile is on the axis.
    OnAxis,
    /// The profile already lies in the plane.
    ProfileInPlane,
    /// The plane is nearer the profile than a revolve can build.
    TooClose,
    /// The orbit never meets the plane.
    OutOfReach,
    /// The axis direction is zero or not finite.
    Invalid,
}

/// Result of `mutual_trim_extending_first`: either both surfaces met (with `extended_second`
/// recording the gap closed in mm when the second surface was extended within its gap cap, and
/// `further` what came of the first one's further sides), or the second surface stopped short of
/// the first by `gap` mm.
#[derive(Clone, Debug)]
pub enum SecondTrim<B> {
    Trimmed { a: B, b: B, further: Vec<crate::FurtherSide>, extended_second: Option<f64> },
    Short { gap: f64 },
}

#[cfg(test)]
mod tests {
    use super::RadiusSpline;

    fn law(n: u32, radius: impl Fn(f64) -> f64) -> Vec<[f64; 3]> {
        (0..=n).map(|i| f64::from(i) / f64::from(n)).map(|s| [s, radius(s), radius(s)]).collect()
    }

    /// A law followed through some of its points keeps within the tolerance of all of them: a
    /// straight one by its ends, a parabola, a corner and an arc (radius 26 over a chord of 20)
    /// through more, in no more control radii than a round's law may have.
    #[test]
    fn a_law_followed_keeps_within_the_tolerance_of_its_points() {
        let parabola = |s: f64| 2.0 + 8.0 * (s - 0.5) * (s - 0.5);
        let corner = |s: f64| 2.0 + (s - 0.37).abs();
        for (name, pts) in [
            ("straight", law(128, |s| 2.0 + 2.0 * s)),
            ("parabola", law(128, parabola)),
            ("corner", law(100, corner)),
            ("arc", law(128, |s: f64| 28.0 - (676.0 - (20.0 * s - 10.0) * (20.0 * s - 10.0)).sqrt())),
        ] {
            let spline = RadiusSpline::following(&pts, 1e-3).unwrap().unwrap();
            assert!(spline.radii.len() <= 100, "{name}: {} control radii", spline.radii.len());
            for [s, r, _] in pts {
                let got = spline.eval(s);
                assert!((got - r).abs() <= 1e-3 + 1e-12, "{name} at {s}: {got} vs {r}");
            }
        }
    }

    /// A smooth law read at points so far apart that it bends off the straight line between two by
    /// more than the tolerance is still a smooth one, near the law between the points too: the
    /// arch 5 - 10.4 (s - 1/2)² at 57 points bends 10.4 / 56² / 4 = 8e-4 off, times the 2 its edge
    /// lies out per radius. A corner stays one of straight pieces, or cubics that keep to it.
    #[test]
    fn a_smooth_law_of_points_far_apart_stays_smooth() {
        let arch = |s: f64| 5.0 - 10.4 * (s - 0.5) * (s - 0.5);
        let pts: Vec<[f64; 3]> = law(56, arch).into_iter().map(|[s, r, _]| [s, r, 2.0 * r]).collect();
        let spline = RadiusSpline::following(&pts, 1e-3).unwrap().unwrap();
        assert_eq!(spline.degree, 3, "{} control radii", spline.radii.len());
        for s in (0..=1000).map(|i| f64::from(i) / 1000.0) {
            assert!((spline.eval(s) - arch(s)).abs() <= 5e-4 + 1e-12, "at {s}: {} vs {}", spline.eval(s), arch(s));
        }
        let corner = |s: f64| 2.0 + (s - 0.4).abs();
        let spline = RadiusSpline::following(&law(50, corner), 1e-3).unwrap().unwrap();
        for s in (0..=1000).map(|i| f64::from(i) / 1000.0) {
            assert!((spline.eval(s) - corner(s)).abs() <= 2e-3, "at {s}: {} vs {}", spline.eval(s), corner(s));
        }
    }

    /// A law that turns more often than 100 points can follow gives none; points out of order,
    /// and radii that are not positive, are refused.
    #[test]
    fn a_law_that_bends_too_often_is_not_followed() {
        let saw = law(1000, |s| 2.0 + f64::from((s * 1000.0).round() as u32 % 2));
        assert!(RadiusSpline::following(&saw, 1e-3).unwrap().is_none());
        assert!(RadiusSpline::following(&[[0.5, 1.0, 1.0], [0.0, 1.0, 1.0]], 1e-3).is_err());
        assert!(RadiusSpline::following(&[[0.0, 1.0, 1.0], [1.0, 0.0, 0.0]], 1e-3).is_err());
        assert!(RadiusSpline::following(&[[0.0, 1.0, 1.0], [0.9, 1.0, 1.0]], 1e-3).is_err());
    }
}
